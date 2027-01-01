//! Outgoing mail: templates, a sealed queue, and the Postmark and SMTP transports.
//!
//! Messages never hold titles, case names or content. The audit log records kind, recipient id,
//! provider message id and outcome; codes and links appear nowhere but in the sealed queue row,
//! which is emptied as soon as the message is sent or given up.

use crate::config::{MailConfig, MailTransport, POSTMARK};
use crate::crypto::place;
use crate::db::Tx;
use crate::error::Result;
use crate::netguard::{self, Reach};
use crate::state::AppState;
use anyhow::anyhow;
use base64::Engine;
use lettre::message::header::{ContentType, MessageId};
use lettre::message::{Attachment, Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::time::Duration;
use uuid::Uuid;

pub enum Mail<'a> {
    Code { code: &'a str },
    Invite { url: &'a str, hours: i64 },
    Reset { url: &'a str },
    ResetIssued,
    NewDevice,
    PasswordChanged,
    MfaChanged,
    KeyCreated,
    Alert { kind: &'a str },
    Emergency,
    Heads { day: &'a str, file: &'a str, chains: usize },
    Test,
}

struct Text {
    subject: String,
    lines: Vec<String>,
    link: Option<String>,
    code: Option<String>,
}

impl Mail<'_> {
    fn kind(&self) -> &'static str {
        match self {
            Mail::Code { .. } => "sign_in_code",
            Mail::Invite { .. } => "invitation",
            Mail::Reset { .. } => "password_reset",
            Mail::ResetIssued => "reset_issued",
            Mail::NewDevice => "new_device",
            Mail::PasswordChanged => "password_changed",
            Mail::MfaChanged => "mfa_changed",
            Mail::KeyCreated => "key_created",
            Mail::Alert { .. } | Mail::Emergency => "alert",
            Mail::Heads { .. } => HEADS,
            Mail::Test => "test",
        }
    }
    fn lifetime_minutes(&self) -> i32 {
        match self {
            Mail::Code { .. } | Mail::Test => 10,
            Mail::Reset { .. } => 60,
            _ => 24 * 60,
        }
    }
    fn text(&self, ms: bool) -> Text {
        let t = |en: &str, my: &str| if ms { my.to_owned() } else { en.to_owned() };
        let not_you = t("If this was not you, tell your administrator now.", "Jika ini bukan anda, maklumkan pentadbir anda sekarang.");
        let plain = |subject: String, lines: Vec<String>| Text { subject, lines, link: None, code: None };
        match self {
            Mail::Code { code } => Text {
                subject: t("Your Echoes sign-in code", "Kod log masuk Echoes anda"),
                lines: vec![
                    t(
                        "Enter this code to continue. It works once and for 10 minutes.",
                        "Masukkan kod ini untuk meneruskan. Kod ini sah sekali sahaja dan selama 10 minit.",
                    ),
                    t(
                        "Nobody from Echoes will ever ask you for it. If you did not try to sign in, change your password.",
                        "Tiada sesiapa daripada Echoes akan memintanya. Jika anda tidak cuba log masuk, tukar kata laluan anda.",
                    ),
                ],
                link: None,
                code: Some(code.to_string()),
            },
            Mail::Invite { url, hours } => Text {
                subject: t("You are invited to Echoes", "Anda dijemput ke Echoes"),
                lines: vec![if ms {
                    format!("Buka pautan ini untuk menetapkan kata laluan anda. Pautan ini sah sekali sahaja dan selama {hours} jam.")
                } else {
                    format!("Open this link to choose your password. It works once and for {hours} hours.")
                }],
                link: Some(url.to_string()),
                code: None,
            },
            Mail::Reset { url } => Text {
                subject: t("Reset your Echoes password", "Tetapkan semula kata laluan Echoes anda"),
                lines: vec![
                    t(
                        "Open this link to choose a new password. It works once and for 1 hour. You will still need your authenticator app.",
                        "Buka pautan ini untuk memilih kata laluan baharu. Pautan ini sah sekali sahaja dan selama 1 jam. Anda masih memerlukan aplikasi pengesah anda.",
                    ),
                    not_you,
                ],
                link: Some(url.to_string()),
                code: None,
            },
            Mail::ResetIssued => plain(
                t("A password reset was issued for you", "Tetapan semula kata laluan telah dikeluarkan untuk anda"),
                vec![
                    t(
                        "An administrator made a reset link for your Echoes account and will give it to you.",
                        "Pentadbir telah membuat pautan tetapan semula untuk akaun Echoes anda dan akan memberikannya kepada anda.",
                    ),
                    not_you,
                ],
            ),
            Mail::NewDevice => plain(
                t("New sign-in to Echoes", "Log masuk baharu ke Echoes"),
                vec![
                    t(
                        "Your account was used from a browser we have not seen before.",
                        "Akaun anda telah digunakan daripada pelayar yang belum pernah kami lihat.",
                    ),
                    not_you,
                ],
            ),
            Mail::PasswordChanged => plain(
                t("Your Echoes password was changed", "Kata laluan Echoes anda telah ditukar"),
                vec![t("The password of your account was changed.", "Kata laluan akaun anda telah ditukar."), not_you],
            ),
            Mail::MfaChanged => plain(
                t("Your Echoes second step was changed", "Langkah kedua Echoes anda telah ditukar"),
                vec![
                    t(
                        "The way you confirm your sign-in was changed or reset.",
                        "Cara anda mengesahkan log masuk telah ditukar atau ditetapkan semula.",
                    ),
                    not_you,
                ],
            ),
            Mail::KeyCreated => plain(
                t("An API key was created in Echoes", "Kunci API telah dibuat dalam Echoes"),
                vec![t("An API key was created from your account.", "Kunci API telah dibuat daripada akaun anda."), not_you],
            ),
            Mail::Alert { kind } => plain(
                t("Echoes needs your attention", "Echoes memerlukan perhatian anda"),
                vec![if ms {
                    format!("Amaran baharu: {kind}. Log masuk ke Echoes untuk melihatnya.")
                } else {
                    format!("New alert: {kind}. Sign in to Echoes to see it.")
                }],
            ),
            Mail::Emergency => plain(
                t("Emergency access to your department in Echoes", "Akses kecemasan kepada jabatan anda dalam Echoes"),
                vec![t(
                    "A platform administrator has opened emergency access to your department. Sign in to Echoes to see who, why, for how long and what was opened, and to confirm that you have seen it.",
                    "Pentadbir sistem telah membuka akses kecemasan kepada jabatan anda. Log masuk ke Echoes untuk melihat siapa, sebabnya, berapa lama dan apa yang dibuka, dan untuk mengesahkan bahawa anda telah melihatnya.",
                )],
            ),
            Mail::Heads { day, chains, .. } => plain(
                if ms { format!("Hujung log audit Echoes, {day}") } else { format!("Echoes audit log heads, {day}") },
                vec![
                    if ms {
                        format!(
                            "Fail yang dilampirkan memegang hujung {chains} log audit yang ditandatangani: cincangan dan bilangan sahaja."
                        )
                    } else {
                        format!("The attached file holds the signed ends of {chains} audit logs: hashes and counts only.")
                    },
                    t(
                        "Keep it. If entries are ever cut off or rewritten, \"echoes-api verify-audit --against\" with this file shows it.",
                        "Simpan fail ini. Jika catatan dipotong atau ditulis semula, \"echoes-api verify-audit --against\" dengan fail ini akan menunjukkannya.",
                    ),
                ],
            ),
            Mail::Test => plain(
                t("Echoes test message", "Mesej ujian Echoes"),
                vec![t("E-mail from Echoes works.", "E-mel daripada Echoes berfungsi.")],
            ),
        }
    }
}

/// Kind of the daily message with the audit heads.
pub const HEADS: &str = "audit_heads";

#[derive(Serialize, Deserialize)]
struct Attached {
    name: String,
    data: String,
}
#[derive(Serialize, Deserialize)]
struct Rendered {
    to: String,
    subject: String,
    text: String,
    html: String,
    #[serde(default)]
    attached: Option<Attached>,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn render(mail: &Mail, to: &str, ms: bool) -> Rendered {
    let t = mail.text(ms);
    let mut parts: Vec<String> = t.code.iter().cloned().collect();
    let mut html: String =
        t.code.iter().map(|c| format!("<p style=\"font-size:28px;letter-spacing:6px;font-weight:bold\">{}</p>", escape(c))).collect();
    for line in &t.lines {
        parts.push(line.clone());
        html.push_str(&format!("<p>{}</p>", escape(line)));
    }
    if let Some(link) = &t.link {
        parts.push(link.clone());
        html.push_str(&format!("<p><a href=\"{0}\">{0}</a></p>", escape(link)));
    }
    parts.push("Echoes".into());
    Rendered {
        to: to.to_owned(),
        subject: t.subject,
        text: parts.join("\n\n"),
        html: format!("<!doctype html><html><body style=\"font-family:sans-serif;font-size:16px\">{html}<p>Echoes</p></body></html>"),
        attached: match mail {
            Mail::Heads { day, file, .. } => Some(Attached { name: format!("heads-{day}.json"), data: file.to_string() }),
            _ => None,
        },
    }
}

pub struct Recipient<'a> {
    pub user_id: Option<Uuid>,
    pub email: &'a str,
    pub locale: &'a str,
}

/// Puts a message in the queue of the caller's transaction.
pub async fn enqueue(tx: &mut Tx, state: &AppState, to: Recipient<'_>, mail: Mail<'_>) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let rendered = render(&mail, to.email, to.locale == "ms");
    let sealed = state.master.platform.seal_json(place("mail_outbox", "sealed", &id.to_string(), None), &rendered)?;
    sqlx::query(
        "INSERT INTO mail_outbox (id, user_id, kind, sealed, expires_at) VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(id)
    .bind(to.user_id)
    .bind(mail.kind())
    .bind(sealed)
    .bind(mail.lifetime_minutes())
    .execute(&mut **tx)
    .await?;
    tx.wake_mail();
    Ok(id)
}

/// A security notice. Silently skipped when no mail is configured.
pub async fn notice(tx: &mut Tx, state: &AppState, user_id: Uuid, mail: Mail<'_>) -> Result<()> {
    if configured(tx, state).await?.is_none() {
        return Ok(());
    }
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT email, locale FROM users WHERE id = $1 AND kind = 'person'").bind(user_id).fetch_optional(&mut **tx).await?;
    if let Some((email, locale)) = row {
        enqueue(tx, state, Recipient { user_id: Some(user_id), email: &email, locale: &locale }, mail).await?;
    }
    Ok(())
}

/// Mail settings entered in the app. Secrets are sealed next to them.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Stored {
    pub provider: String,
    pub from: String,
    pub reply_to: Option<String>,
    pub stream: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub security: Option<String>,
    #[serde(default)]
    pub alert_notices: bool,
}
#[derive(Serialize, Deserialize, Default)]
pub struct StoredSecrets {
    pub token: Option<String>,
    pub password: Option<String>,
}

pub async fn stored(conn: &mut PgConnection, state: &AppState) -> Result<(Stored, StoredSecrets)> {
    let row: Option<(Option<Value>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT value, sealed FROM settings WHERE key = 'mail'").fetch_optional(conn).await?;
    let Some((value, sealed)) = row else {
        return Ok(Default::default());
    };
    let secrets = match sealed {
        Some(s) => state.master.platform.open_json(place("settings", "sealed", "mail", None), &s)?,
        None => StoredSecrets::default(),
    };
    Ok((value.map(serde_json::from_value).transpose()?.unwrap_or_default(), secrets))
}

/// The transport in use. The settings page wins over the environment.
pub async fn configured(conn: &mut PgConnection, state: &AppState) -> Result<Option<MailConfig>> {
    let (s, secrets) = stored(conn, state).await?;
    if s.provider.is_empty() {
        return Ok(state.cfg.mail.clone());
    }
    let transport = match (s.provider.as_str(), secrets.token, s.host) {
        ("postmark", Some(token), _) => {
            MailTransport::Postmark { token, stream: s.stream.unwrap_or_else(|| "outbound".into()), base: POSTMARK.into() }
        }
        ("smtp", _, Some(host)) => MailTransport::smtp(host, s.port, s.username, secrets.password, s.security)?,
        _ => return Ok(None),
    };
    Ok(Some(MailConfig { transport, from: s.from, reply_to: s.reply_to, entered: true }))
}

/// True for two minutes after a failed attempt. People are then told at once that no code can reach
/// them; after that the next sign-in tries the transport again.
pub async fn down(conn: &mut PgConnection) -> Result<bool> {
    let value: Option<Value> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'mail_status' AND updated_at > now() - interval '2 minutes'")
            .fetch_optional(conn)
            .await?
            .flatten();
    Ok(value.is_some_and(|v| v["ok"] == false))
}

/// Outcome of the last attempts: (works, last success, last error).
pub async fn status(conn: &mut PgConnection) -> Result<(bool, Option<String>, Option<String>)> {
    let value: Option<Value> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'mail_status'").fetch_optional(conn).await?.flatten();
    let v = value.unwrap_or_default();
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    Ok((v["ok"].as_bool().unwrap_or(true), text("last_ok_at"), text("last_error")))
}

/// Why a message was not sent. `permanent` means that trying again cannot help.
pub struct SendError {
    pub reason: String,
    pub permanent: bool,
}
fn failed(reason: impl Into<String>, permanent: bool) -> SendError {
    SendError { reason: reason.into(), permanent }
}

/// Ports on which mail is handed over. Any other one would make this a way to knock on doors.
pub const PORTS: [u16; 4] = [25, 465, 587, 2525];
/// The address of a mail server that was entered in the app. The connection goes to what was checked, not to the name.
async fn checked(state: &AppState, host: &str, port: u16) -> Result<String, SendError> {
    if !PORTS.contains(&port) {
        return Err(failed("Mail goes out on port 25, 465, 587 or 2525 only.", false));
    }
    let addresses = netguard::resolve(&state.cfg, host, port, Reach::Mail).await.map_err(|e| failed(e.message, false))?;
    for a in &addresses {
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(a)).await {
            return Ok(a.ip().to_string());
        }
    }
    Err(failed("The mail server could not be reached.", false))
}

async fn send(state: &AppState, config: &MailConfig, id: Uuid, m: &Rendered) -> Result<String, SendError> {
    match &config.transport {
        MailTransport::Postmark { token, stream, base } => {
            let mut body = json!({
                "From": config.from, "To": m.to, "Subject": m.subject, "TextBody": m.text, "HtmlBody": m.html,
                "MessageStream": stream, "TrackOpens": false, "TrackLinks": "None"
            });
            if let Some(reply) = &config.reply_to {
                body["ReplyTo"] = reply.as_str().into();
            }
            if let Some(a) = &m.attached {
                let content = base64::engine::general_purpose::STANDARD.encode(&a.data);
                body["Attachments"] = json!([{"Name": a.name, "Content": content, "ContentType": "application/json"}]);
            }
            let response = state
                .http
                .post(format!("{base}/email"))
                .timeout(Duration::from_secs(20))
                .header("X-Postmark-Server-Token", token)
                .header("Accept", "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|_| failed("The mail service could not be reached.", false))?;
            let status = response.status();
            let answer: Value = response.json().await.unwrap_or_default();
            let code = answer["ErrorCode"].as_i64().unwrap_or(-1);
            if status.is_success() && code == 0 {
                return Ok(answer["MessageID"].as_str().unwrap_or("").to_owned());
            }
            // Postmark's own text can repeat the address, so only its number is kept.
            // 300 is a bad address, 406 an address that bounced before.
            Err(failed(format!("Postmark answered {} (error {code}).", status.as_u16()), matches!(code, 300 | 406)))
        }
        MailTransport::Smtp { host, port, username, password, security } => {
            let bad = |_| failed("The sender or recipient address is not valid.", true);
            let from: Mailbox = config.from.parse().map_err(bad)?;
            let domain = from.email.domain().to_owned();
            let message_id = format!("<{id}@{domain}>");
            let mut builder = Message::builder()
                .from(from)
                .to(m.to.parse().map_err(bad)?)
                .subject(&m.subject)
                .header(MessageId::from(message_id.clone()));
            if let Some(reply) = &config.reply_to {
                builder = builder.reply_to(reply.parse().map_err(bad)?);
            }
            let unbuilt = |_| failed("The message could not be built.", true);
            let text = MultiPart::alternative_plain_html(m.text.clone(), m.html.clone());
            let message = match &m.attached {
                None => builder.multipart(text).map_err(unbuilt)?,
                Some(a) => {
                    let kind = ContentType::parse("application/json").map_err(|_| failed("The message could not be built.", true))?;
                    let file = Attachment::new(a.name.clone()).body(a.data.clone(), kind);
                    builder.multipart(MultiPart::mixed().multipart(text).singlepart(file)).map_err(unbuilt)?
                }
            };
            let server =
                if config.entered && !state.cfg.test_allow_local_import { checked(state, host, *port).await? } else { host.clone() };
            let tls = || TlsParameters::new(host.clone()).map_err(|_| failed("The mail server name is not valid.", false));
            let mut transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(server)
                .port(*port)
                .timeout(Some(Duration::from_secs(20)))
                .tls(match security.as_str() {
                    "tls" => Tls::Wrapper(tls()?),
                    "none" => Tls::None,
                    _ => Tls::Required(tls()?),
                });
            if let (Some(user), Some(password)) = (username, password) {
                transport = transport.credentials(Credentials::new(user.clone(), password.clone()));
            }
            transport.build().send(message).await.map_err(|e| {
                let code = e.status().map(|c| format!(" ({c})")).unwrap_or_default();
                failed(format!("The mail server refused or could not be reached{code}."), e.is_permanent() && !e.is_client())
            })?;
            Ok(message_id)
        }
    }
}

/// Sends a test message at once.
pub async fn send_test(state: &AppState, config: &MailConfig, to: &str, ms: bool) -> Result<String, SendError> {
    send(state, config, Uuid::new_v4(), &render(&Mail::Test, to, ms)).await
}

pub async fn record_status(conn: &mut PgConnection, error: Option<&str>) -> Result<()> {
    let at = crate::util::text(crate::util::now());
    let (_, last_ok, _) = status(conn).await?;
    let value = match error {
        None => json!({"ok": true, "last_ok_at": at, "last_error": null}),
        Some(e) => json!({"ok": false, "last_ok_at": last_ok, "last_error": e}),
    };
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES ('mail_status', $1) ON CONFLICT (key) DO UPDATE SET value = $1, updated_at = now()",
    )
    .bind(value)
    .execute(conn)
    .await?;
    Ok(())
}

const RETRY_SECONDS: [i32; 6] = [5, 20, 60, 300, 1800, 7200];

/// Sends what is due. Returns how many messages were handled.
pub async fn send_due(state: &AppState) -> Result<usize> {
    let mut handled = 0;
    loop {
        // The row lock is held while sending, so a message goes out once even with two senders.
        let mut tx = Tx::system(state).await?;
        let row: Option<(Uuid, Option<Uuid>, String, Option<Vec<u8>>, i32, bool)> = sqlx::query_as(
            "SELECT id, user_id, kind, sealed, attempts, expires_at <= now() FROM mail_outbox
             WHERE status = 'pending' AND next_attempt_at <= now() ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, user, kind, sealed, attempts, expired)) = row else {
            return Ok(handled);
        };
        handled += 1;
        let config = configured(&mut tx, state).await?;
        let outcome = match (expired, &config) {
            (true, _) => Err(failed("It was too old to send.", true)),
            (_, None) => Err(failed("No mail transport is configured.", false)),
            (_, Some(config)) => {
                let sealed = sealed.ok_or_else(|| anyhow!("mail row has no message"))?;
                let message: Rendered = state.master.platform.open_json(place("mail_outbox", "sealed", &id.to_string(), None), &sealed)?;
                let sent = send(state, config, id, &message).await;
                record_status(&mut tx, sent.as_ref().err().filter(|e| !e.permanent).map(|e| e.reason.as_str())).await?;
                sent
            }
        };
        let (status, message_id, error, wait) = match outcome {
            Ok(message_id) => ("sent", Some(message_id), None, 0),
            Err(e) if expired => ("expired", None, Some(e.reason), 0),
            Err(e) if e.permanent || attempts as usize >= RETRY_SECONDS.len() => ("failed", None, Some(e.reason), 0),
            Err(e) => ("pending", None, Some(e.reason), RETRY_SECONDS[attempts as usize]),
        };
        let done = status != "pending";
        sqlx::query(
            "UPDATE mail_outbox SET status = $2, provider_message_id = $3, error = $4, attempts = attempts + 1,
               next_attempt_at = now() + make_interval(secs => $5), finished_at = CASE WHEN $6 THEN now() END,
               sealed = CASE WHEN $6 THEN NULL ELSE sealed END WHERE id = $1",
        )
        .bind(id)
        .bind(status)
        .bind(&message_id)
        .bind(&error)
        .bind(wait as f64)
        .bind(done)
        .execute(&mut *tx)
        .await?;
        if done {
            let detail = json!({"kind": kind, "outcome": status, "provider_message_id": message_id, "attempts": attempts + 1});
            let who = user.map(|u| u.to_string()).unwrap_or_default();
            tx.audit(None, "mail.send", ("user", who), detail);
        }
        if let Some(reason) = error {
            state.system_event("warn", "mail", "send_failed", json!({"mail_id": id, "kind": kind}), reason);
        }
        tx.commit().await?;
    }
}

pub async fn run(state: AppState) {
    loop {
        if let Err(e) = send_due(&state).await {
            tracing::error!(cause = ?e.source, "mail queue failed");
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), state.mail_wake.notified()).await;
    }
}

/// "s***@example.com": enough to recognise, not enough to learn an address.
pub fn mask(email: &str) -> String {
    match email.split_once('@') {
        Some((name, domain)) => format!("{}***@{domain}", name.chars().next().unwrap_or('*')),
        None => "***".into(),
    }
}
