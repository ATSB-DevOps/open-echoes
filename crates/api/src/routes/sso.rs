//! Single sign-on: the way to the identity provider and back, and the provider ending a session.

use crate::api::{Api, doc};
use crate::auth::{self, Device, device, logout, oidc};
use crate::ctx::{ClientIp, cookie};
use crate::db::Tx;
use crate::error::Result;
use crate::handover;
use crate::state::AppState;
use crate::util::Q;
use axum::Extension;
use axum::extract::rejection::FormRejection;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use schemars::JsonSchema;
use serde::Deserialize;

pub fn routes(api: &mut Api) {
    const T: &str = "Session";
    api.get("/auth/oidc/start", start, doc(T, "Go to single sign-on").public().query::<Start>().status(303));
    api.get("/auth/oidc/callback", callback, doc(T, "Return from single sign-on").public().query::<Callback>().status(303));
    api.post(
        "/auth/oidc/backchannel-logout",
        backchannel_logout,
        doc(T, "The identity provider ends a session").public().form::<LogoutForm>().status(200).note(
            "OpenID Connect Back-Channel Logout 1.0. Answers 200 also when no session matches, and 400 for a token that is not valid or was used before.",
        ),
    );
}

/// The browser that has it is asked by the provider at its next sign-in, even if the provider still knows who it is.
const ASK_AGAIN: &str = "echoes_sso_again";
fn ask_again(state: &AppState, seconds: u32) -> String {
    let secure = if state.cfg.secure_cookies() { "; Secure" } else { "" };
    format!("{ASK_AGAIN}=1; Path=/api/v1/auth/oidc; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}")
}

#[derive(Deserialize, JsonSchema)]
struct Start {
    /// Has the provider ask who it is, even if it still knows.
    #[serde(default)]
    fresh: bool,
}
async fn start(State(state): State<AppState>, Extension(ip): Extension<ClientIp>, headers: HeaderMap, Q(q): Q<Start>) -> Result<Response> {
    state.limits.take_for("sso", ip.0, 20.0, 30.0)?;
    // The provider may still know the officer, and would let in whoever holds the device.
    let fresh = q.fresh || cookie(&headers, ASK_AGAIN).is_some() || handover::of_browser(&state, &headers).await?;
    let (url, cookie) = oidc::begin(&state, fresh).await?;
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&url)).into_response())
}
#[derive(Deserialize, JsonSchema)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    /// Why the provider let nobody in.
    error: Option<String>,
    error_description: Option<String>,
}
/// The browser arrives here by a plain navigation, so every outcome is a redirect to the app.
async fn callback(State(state): State<AppState>, Extension(ip): Extension<ClientIp>, headers: HeaderMap, Q(q): Q<Callback>) -> Response {
    let fail = |code: &str| Redirect::to(&format!("/?signin_error={code}")).into_response();
    let binding = cookie(&headers, oidc::FLOW_COOKIE).unwrap_or("");
    if let Some(error) = &q.error {
        let (description, flow) = (q.error_description.as_deref().unwrap_or(""), q.state.as_deref().unwrap_or(""));
        if let Err(e) = oidc::turned_back(&state, ip.0, error, description, flow, binding).await {
            tracing::error!(code = e.code, cause = ?e.source, "the refusal of the identity provider was not written down");
        }
        return fail("sso_refused");
    }
    let (Some(code), Some(flow)) = (q.code, q.state) else {
        return fail("sso_refused");
    };
    let result: Result<Response> = async {
        let handed_over = handover::of_browser(&state, &headers).await?;
        Ok(match oidc::finish(&state, &code, &flow, binding, handed_over).await? {
            oidc::Outcome::Again => Redirect::to("/api/v1/auth/oidc/start?fresh=true").into_response(),
            oidc::Outcome::Ready(user, origin) => {
                let mut tx = Tx::begin(&state, crate::db::Scope::System, format!("user:{}", user.id)).await?;
                let agent = auth::user_agent(&headers);
                let device = Device { ip: ip.0, user_agent: &agent, token: cookie(&headers, device::COOKIE) };
                let (_, [session, known]) = auth::open_session(&mut tx, &state, &user, Some(&origin), "provider", device).await?;
                handover::replaced(&mut tx, &headers).await?;
                tx.commit().await?;
                let forget = ask_again(&state, 0);
                (AppendHeaders([session, known, forget].map(|c| (header::SET_COOKIE, c))), Redirect::to("/")).into_response()
            }
            oidc::Outcome::Step(step) => {
                // After the # it stays in the browser.
                let mut url = reqwest::Url::parse("http://x/").map_err(|e| anyhow::anyhow!(e))?;
                for key in ["next", "ticket", "sent_to", "totp_uri", "totp_secret"] {
                    if let Some(v) = step[key].as_str() {
                        url.query_pairs_mut().append_pair(key, v);
                    }
                }
                Redirect::to(&format!("/#{}", url.query().unwrap_or(""))).into_response()
            }
        })
    }
    .await;
    result.unwrap_or_else(|e| {
        if e.code == "sso_again" {
            return ([(header::SET_COOKIE, ask_again(&state, 900))], fail(e.code)).into_response();
        }
        oidc::failed(&state, ip.0, &e);
        fail(if e.code == "internal" { "sso_failed" } else { e.code })
    })
}

#[derive(Deserialize, JsonSchema)]
struct LogoutForm {
    /// The signed logout token.
    logout_token: String,
}
async fn backchannel_logout(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    form: std::result::Result<Form<LogoutForm>, FormRejection>,
) -> Response {
    let result = match form {
        Ok(Form(f)) => logout::receive(&state, &f.logout_token, ip.0).await,
        Err(_) => Err(logout::refused(&state, ip.0, "no form with a logout_token")),
    };
    let mut response = result.map_or_else(IntoResponse::into_response, |()| StatusCode::OK.into_response());
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
