//! How e-mail is sent: Postmark or SMTP, from the environment or entered here.

use super::items::present;
use super::platform::save;
use crate::api::{Api, doc};
use crate::auth::{self, StepUp, require_step_up};
use crate::authz::Role;
use crate::config::{MailConfig, MailTransport};
use crate::crypto::place;
use crate::ctx::Ctx;
use crate::custody;
use crate::db::Scope;
use crate::error::{AppError, Result};
use crate::mail::{self, Stored, StoredSecrets};
use crate::mail_trust;
use crate::netguard::{self, Reach};
use crate::util::{Body, People, text};
use axum::Json;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub fn routes(api: &mut Api) {
    const T: &str = "Settings";
    api.get("/settings/mail", get, doc(T, "E-mail settings. Secrets are never shown.").ok("MailSettings"));
    api.patch("/settings/mail", patch, doc(T, "Change the e-mail settings").body::<PatchMail>().ok("MailSettings")
        .note("provider is none, postmark, smtp, or environment to go back to the values of the environment. A secret that is left out is kept. A change of provider, server, sender or secret stays unconfirmed until a second platform administrator confirms it."));
    api.post("/settings/mail/confirm", confirm, doc(T, "Confirm the e-mail settings that another administrator entered").body::<Confirm>().ok("MailSettings")
        .note("Until then a password reset or a new second step that was proved by e-mail suspends the account's access. \"echoes-api confirm-mail-settings\" on the server does the same."));
    api.post("/settings/mail/test", test, doc(T, "Send a test message").body::<TestMail>().ok("{ok: bool, message: string}"));
}

async fn value(conn: &mut PgConnection, ctx: &Ctx) -> Result<Value> {
    let (stored, secrets) = mail::stored(conn, &ctx.state).await?;
    let own = !stored.provider.is_empty();
    let config = mail::configured(conn, &ctx.state).await?;
    let source = if own { Some("settings") } else { config.as_ref().map(|_| "environment") };
    let (_, last_ok, last_error) = mail::status(conn).await?;
    // The settings of the server are trusted, so nobody is named for them.
    let change = if own { mail_trust::last(conn).await? } else { None };
    let people = People::load(&mut *conn, [change.map(|c| c.0)]).await?;
    let may_confirm = match change {
        Some((_, _, false)) if ctx.access.platform_role() == Some(Role::Admin) => may_confirm(conn, ctx).await?,
        _ => false,
    };
    let mut v = json!({
        "provider": if own { stored.provider.as_str() } else { "none" }, "source": source, "from": stored.from, "reply_to": stored.reply_to,
        "postmark": {"token_set": secrets.token.is_some(), "stream": stored.stream.as_deref().unwrap_or("outbound")},
        "smtp": {"host": stored.host.as_deref().unwrap_or(""), "port": stored.port.unwrap_or(587), "username": stored.username.as_deref().unwrap_or(""),
            "password_set": secrets.password.is_some(), "security": stored.security.as_deref().unwrap_or("starttls")},
        "alert_notices": stored.alert_notices, "last_ok_at": last_ok, "last_error": last_error,
        "confirmed": change.is_none_or(|c| c.2), "changed_by": people.get(change.map(|c| c.0)), "changed_at": change.map(|c| text(c.1)), "may_confirm": may_confirm,
    });
    if let (false, Some(MailConfig { transport, from, reply_to, .. })) = (own, config) {
        v["from"] = from.into();
        v["reply_to"] = json!(reply_to);
        match transport {
            MailTransport::Postmark { stream, .. } => {
                v["provider"] = "postmark".into();
                v["postmark"] = json!({"token_set": true, "stream": stream});
            }
            MailTransport::Smtp { host, port, username, password, security } => {
                v["provider"] = "smtp".into();
                v["smtp"] = json!({"host": host, "port": port, "username": username.unwrap_or_default(), "password_set": password.is_some(), "security": security});
            }
        }
    }
    Ok(v)
}
async fn get(ctx: Ctx) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Viewer)?;
    let mut tx = ctx.tx().await?;
    Ok(Json(value(&mut tx, &ctx).await?))
}

#[derive(Deserialize, JsonSchema)]
struct PatchMail {
    provider: String,
    from: Option<String>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    reply_to: Option<Option<String>>,
    postmark_token: Option<String>,
    postmark_stream: Option<String>,
    smtp_host: Option<String>,
    smtp_port: Option<u16>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<String>")]
    smtp_username: Option<Option<String>>,
    smtp_password: Option<String>,
    /// "starttls" or "tls"
    smtp_security: Option<String>,
    /// Also mail administrators when an alert is raised.
    alert_notices: Option<bool>,
    step_up: Option<StepUp>,
}
fn filled(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}
/// "name@host" or "Name <name@host>".
fn check_sender(text: &str) -> Result<()> {
    let ok = text.len() <= 200 && !text.contains(['\r', '\n']) && text.parse::<lettre::message::Mailbox>().is_ok();
    if ok { Ok(()) } else { Err(AppError::invalid("The sender must be an e-mail address, such as Echoes <no-reply@example.gov.my>.")) }
}
async fn patch(ctx: Ctx, Body(b): Body<PatchMail>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let mut conn = ctx.state.db.acquire().await?;
    let (old, old_secrets) = mail::stored(&mut conn, &ctx.state).await?;
    drop(conn);
    let mut new =
        Stored { provider: b.provider.clone(), alert_notices: b.alert_notices.unwrap_or(old.alert_notices), ..Default::default() };
    let mut secrets = StoredSecrets::default();
    match b.provider.as_str() {
        "none" => {}
        "environment" => new.provider.clear(),
        "postmark" => {
            secrets.token = filled(b.postmark_token).or(old_secrets.token);
            if secrets.token.is_none() {
                return Err(AppError::invalid("Enter the Postmark server token."));
            }
            new.stream = filled(b.postmark_stream).or(old.stream);
        }
        "smtp" => {
            let host = filled(b.smtp_host).or(old.host.clone()).ok_or_else(|| AppError::invalid("Enter the mail server."))?.to_lowercase();
            new.username = b.smtp_username.map(|u| u.unwrap_or_default().trim().to_owned()).or(old.username).filter(|u| !u.is_empty());
            // A stored password goes only to the server it was entered for.
            let same_host = old.host.as_deref() == Some(host.as_str());
            secrets.password = filled(b.smtp_password).or(old_secrets.password.filter(|_| same_host)).filter(|_| new.username.is_some());
            if new.username.is_some() && secrets.password.is_none() {
                return Err(AppError::invalid("Enter the password for the mail server."));
            }
            new.port = b.smtp_port.or(old.port.filter(|_| same_host));
            new.security = filled(b.smtp_security).or(old.security);
            if new.port.is_some_and(|p| !mail::PORTS.contains(&p)) && !ctx.state.cfg.test_allow_local_import {
                return Err(AppError::invalid("The port must be 25, 465, 587 or 2525."));
            }
            MailTransport::smtp(host.clone(), new.port, None, None, new.security.clone())
                .map_err(|_| AppError::invalid("SMTP security must be starttls or tls."))?;
            new.host = Some(host);
        }
        _ => {
            return Err(AppError::invalid("provider must be none, postmark or smtp."));
        }
    }
    if matches!(b.provider.as_str(), "postmark" | "smtp") {
        new.from =
            filled(b.from).or(Some(old.from).filter(|f| !f.is_empty())).ok_or_else(|| AppError::invalid("Enter the sender address."))?;
        check_sender(&new.from)?;
        new.reply_to = b.reply_to.map(|r| r.unwrap_or_default().trim().to_owned()).or(old.reply_to).filter(|r| !r.is_empty());
        if let Some(r) = &new.reply_to {
            check_sender(r)?;
        }
    }
    require_step_up(&ctx, b.step_up.as_ref()).await?;
    // After the step-up, so that this is no way to look around in the network.
    if let Some(host) = new.host.as_deref().filter(|_| !ctx.state.cfg.test_allow_local_import) {
        netguard::resolve(&ctx.state.cfg, host, new.port.unwrap_or(587), Reach::Mail).await?;
    }
    let mut tx = ctx.tx_scope(Scope::System).await?;
    mail_trust::hold(&mut tx).await?;
    // Another request may have changed them since they were read above.
    let (old, old_secrets) = mail::stored(&mut tx, &ctx.state).await?;
    let sealed = ctx.state.master.platform.seal_json(place("settings", "sealed", "mail", None), &secrets)?;
    save(&mut tx, "mail", &serde_json::to_value(&new)?, Some(sealed)).await?;
    // The result of the old transport says nothing about the new one.
    sqlx::query("DELETE FROM settings WHERE key = 'mail_status'").execute(&mut *tx).await?;
    tx.audit(
        None,
        "settings.mail",
        ("settings", "mail"),
        json!({"provider": b.provider, "host": new.host, "alert_notices": new.alert_notices}),
    );
    if !matches!(b.provider.as_str(), "postmark" | "smtp") {
        mail_trust::ended(&mut tx).await?;
    } else if mail_trust::differs((&old, &old_secrets), (&new, &secrets)) {
        mail_trust::changed(&mut tx, &ctx.state, ctx.user_id(), json!({"provider": b.provider, "host": new.host})).await?;
    }
    let v = value(&mut tx, &ctx).await?;
    tx.commit().await?;
    Ok(Json(v))
}

/// A platform administrator of some standing who had no part in the changes.
async fn may_confirm(conn: &mut PgConnection, ctx: &Ctx) -> Result<bool> {
    let changers = mail_trust::open_changers(conn).await?;
    Ok(custody::seconds(conn, &changers).await?.contains(&ctx.user_id()))
}
#[derive(Deserialize, JsonSchema)]
struct Confirm {
    /// changed_at of the settings that were looked at, so that a later change is not confirmed unseen.
    changed_at: String,
    step_up: Option<StepUp>,
}
async fn confirm(ctx: Ctx, Body(b): Body<Confirm>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    let seen = OffsetDateTime::parse(&b.changed_at, &Rfc3339)
        .map_err(|_| AppError::invalid("changed_at must be the time that GET /settings/mail gave."))?;
    if !may_confirm(&mut *ctx.tx().await?, &ctx).await? {
        return Err(not_second());
    }
    require_step_up(&ctx, b.step_up.as_ref()).await?;
    let mut tx = ctx.tx().await?;
    mail_trust::hold(&mut tx).await?;
    if !may_confirm(&mut tx, &ctx).await? {
        return Err(not_second());
    }
    match mail_trust::last(&mut tx).await? {
        Some((_, at, false)) if text(at) == text(seen) => {}
        Some((_, _, false)) => return Err(AppError::conflict("mail_changed", "The settings were changed again. Look at them once more.")),
        _ => return Err(AppError::conflict("nothing_to_confirm", "The e-mail settings are already confirmed.")),
    }
    mail_trust::confirm(&mut tx, Some(ctx.user_id())).await?;
    let v = value(&mut tx, &ctx).await?;
    tx.commit().await?;
    Ok(Json(v))
}
fn not_second() -> AppError {
    AppError::forbidden(format!(
        "A second platform administrator has to confirm this: not someone who changed the settings, and one of at least {} hours' standing.",
        custody::WAIT_HOURS
    ))
}

#[derive(Deserialize, JsonSchema)]
struct TestMail {
    to: String,
}
async fn test(ctx: Ctx, Body(b): Body<TestMail>) -> Result<Json<Value>> {
    ctx.access.require_platform(Role::Admin)?;
    ctx.state.limits.take(&format!("mail-test:{}", ctx.user_id()), 5.0, 5.0)?;
    let to = auth::clean_email(&b.to)?;
    let mut tx = ctx.tx().await?;
    let config = mail::configured(&mut tx, &ctx.state)
        .await?
        .ok_or_else(|| AppError::conflict("mail_not_configured", "No e-mail transport is set up."))?;
    let locale: String = sqlx::query_scalar("SELECT locale FROM users WHERE id = $1").bind(ctx.user_id()).fetch_one(&mut *tx).await?;
    drop(tx);
    let sent = mail::send_test(&ctx.state, &config, &to, locale == "ms").await;
    let error = sent.as_ref().err().map(|e| e.reason.clone());
    let mut tx = ctx.tx().await?;
    mail::record_status(&mut tx, error.as_deref()).await?;
    tx.audit(None, "settings.mail_tested", ("settings", "mail"), json!({"ok": error.is_none(), "provider_message_id": sent.as_ref().ok()}));
    tx.commit().await?;
    Ok(Json(
        json!({"ok": error.is_none(), "message": error.unwrap_or_else(|| "The message was handed over. Check that it arrives.".into())}),
    ))
}
