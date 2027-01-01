//! The two programs that check an evidence pack, at an address that anybody can open: /verify/. A pack brings them along too,
//! but whoever forges a pack can forge those as well. The page names their SHA-256 and the fingerprint of the key that signs
//! here. It says nothing else about this installation, and nobody has to sign in.

use crate::crypto::{sha256, sha256_hex};
use crate::state::AppState;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderName, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use base64::Engine;
use std::sync::LazyLock;

const HTML: &str = include_str!("../assets/VERIFY.html");
const PY: &str = include_str!("../assets/verify.py");
const PAGE: &str = include_str!("../assets/verify-page.html");

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/verify", get(|| async { Redirect::permanent("/verify/") }))
        .route("/verify/", get(page))
        .route("/verify/VERIFY.html", get(|| async { served(&HTML_POLICY, "text/html; charset=utf-8", None, HTML.into()) }))
        .route("/verify/verify.py", get(|| async { served(&PLAIN, "text/plain; charset=utf-8", Some("verify.py"), PY.into()) }))
}

/// Only the very styles and scripts of this document run, and only when it has them. The sandbox gives it an origin of its
/// own: whatever a pack may do to the page that reads it, it does not reach Echoes, its cookies or its storage.
fn policy(document: &str, scripts: bool) -> String {
    let hashes = |tag: &str| -> String {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let parts = document.split(open.as_str()).skip(1).filter_map(|p| p.split(close.as_str()).next());
        let list: Vec<String> =
            parts.map(|p| format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(sha256(p.as_bytes())))).collect();
        if list.is_empty() { "'none'".into() } else { list.join(" ") }
    };
    let (script, sandbox) =
        if scripts { (hashes("script"), "sandbox allow-scripts") } else { ("'none'".into(), "sandbox allow-downloads allow-same-origin") };
    format!(
        "default-src 'none'; script-src {script}; style-src {}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; {sandbox}",
        hashes("style")
    )
}
static HTML_POLICY: LazyLock<String> = LazyLock::new(|| policy(HTML, true));
static PAGE_POLICY: LazyLock<String> = LazyLock::new(|| policy(PAGE, false));
static PLAIN: LazyLock<String> = LazyLock::new(|| policy("", false));
static SUMS: LazyLock<(String, String)> = LazyLock::new(|| (sha256_hex(HTML.as_bytes()), sha256_hex(PY.as_bytes())));

/// no-transform: a proxy on the way that rewrites pages would change the SHA-256.
fn served(policy: &str, kind: &'static str, name: Option<&str>, body: String) -> Response {
    let mut response = (
        [
            (header::CONTENT_TYPE, kind.to_owned()),
            (header::CACHE_CONTROL, "no-cache, no-transform".into()),
            (header::CONTENT_SECURITY_POLICY, policy.to_owned()),
        ],
        body,
    )
        .into_response();
    if let Some(value) = name.and_then(|n| format!("attachment; filename=\"{n}\"").parse().ok()) {
        response.headers_mut().insert(HeaderName::from_static("content-disposition"), value);
    }
    response
}

async fn page(State(state): State<AppState>) -> Response {
    let body =
        PAGE.replace("{HTML_SHA256}", &SUMS.0).replace("{PY_SHA256}", &SUMS.1).replace("{FINGERPRINT}", &state.signing.fingerprint());
    served(&PAGE_POLICY, "text/html; charset=utf-8", None, body)
}
