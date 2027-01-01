//! Raising an alert. What happens at one moment is raised by the transaction in which it happens, so that no look
//! once a minute can miss it. What lasts is found by `alerts::evaluate`.

use crate::audit::{Problem, chain_id};
use crate::custody;
use crate::db::{self, LiveEvent, Tx};
use crate::error::Result;
use crate::mail::{self, Mail};
use crate::settings;
use crate::state::AppState;
use crate::util::{now, start_of_today, text, text_opt};
use serde_json::{Value, json};
use sqlx::{FromRow, PgConnection};
use time::OffsetDateTime;
use uuid::Uuid;

pub const EMERGENCY: &str = "break_glass_opened";
pub const RESTORED: &str = "restored";

pub struct Condition {
    pub kind: &'static str,
    /// The same condition keeps the same name, so it is raised once.
    pub name: String,
    pub department: Option<Uuid>,
    pub critical: bool,
    pub message: String,
}
impl Condition {
    pub fn severity(&self) -> &'static str {
        if self.critical { "critical" } else { "warning" }
    }
}

/// False when it is open already. The transaction must see the department and the platform.
pub async fn raise(tx: &mut Tx, state: &AppState, c: &Condition) -> Result<bool> {
    let id = Uuid::new_v4();
    let new = sqlx::query(
        "INSERT INTO alerts (id, department_id, kind, dedupe, severity, message) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(c.department)
    .bind(c.kind)
    .bind(&c.name)
    .bind(c.severity())
    .bind(&c.message)
    .execute(&mut **tx)
    .await?;
    if new.rows_affected() == 0 {
        return Ok(false);
    }
    tx.emit(LiveEvent::Alert { id, department_id: c.department });
    state.system_event(if c.critical { "error" } else { "warn" }, "alerts", c.kind, json!({"alert_id": id}), c.message.clone());
    // The people who can open a department in an emergency also run the mail settings, so this one cannot be switched off.
    let emergency = c.kind == EMERGENCY;
    if emergency || mail::stored(tx, state).await?.0.alert_notices {
        let sql = format!(
            "SELECT DISTINCT g.user_id FROM grants g JOIN users u ON u.id = g.user_id WHERE NOT u.disabled AND u.kind = 'person' AND g.role = 'admin'
             AND ((g.scope = 'platform' AND $1::uuid IS NULL) OR (g.scope = 'department' AND g.department_id = $1)) AND {}",
            custody::NOT_SUSPENDED
        );
        let to: Vec<Uuid> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(c.department).fetch_all(&mut *db::whole_access(tx).await?).await?;
        for user in to {
            let mail = if emergency { Mail::Emergency } else { Mail::Alert { kind: c.kind } };
            mail::notice(tx, state, user, mail).await?;
        }
    }
    Ok(true)
}

/// The platform changed what a department decides for itself. Every change is a notice of its own; the values are in the logs.
pub fn settings_changed<'a>(department: Uuid, names: impl Iterator<Item = &'a str>) -> Condition {
    let words = |name: &'a str| match name {
        "name" => "name of the department",
        "ai_enabled" => "use of AI",
        "max_ai_classification" => "most sensitive material that AI may process",
        "max_local_ai_classification" => "most sensitive material AI on our own network may process",
        "describe_pictures" => "automatic picture descriptions",
        "picture_language" => "picture description language",
        "second_opinion" => "check by a second model",
        "retention_days" => "retention period",
        "allow_self_certify" => "certifying one's own work",
        "daily_cost_cap_usd" => "daily AI cost limit",
        "url_import_hosts" => "websites for import",
        "default_classification" => "sensitivity chosen for new files",
        other => other,
    };
    let what = names.map(words).collect::<Vec<_>>().join(", ");
    Condition {
        kind: "settings_changed",
        name: format!("settings:{}", Uuid::new_v4()),
        department: Some(department),
        critical: false,
        message: format!(
            "A platform administrator changed settings of this department: {what}. The audit log says who it was, and the old and new values."
        ),
    }
}

/// `value` is what the last check left in the settings.
pub fn chain_broken(department: Option<Uuid>, value: &Value) -> Condition {
    let at = value["broken_at"].as_i64().map(|n| format!(" at entry {n}")).unwrap_or_default();
    let what = serde_json::from_value::<Problem>(value["problem"].clone()).map_or("", Problem::words);
    let what = if what.is_empty() { String::new() } else { format!(": {what}") };
    Condition {
        kind: "chain_broken",
        name: format!("chain:{}", chain_id(department)),
        department,
        critical: true,
        message: format!("The audit log failed its check{at}{what}. Keep the system as it is and call your security team."),
    }
}
pub fn heads_differ(problems: &str) -> Condition {
    let message = format!(
        "The audit logs do not match the heads that were saved outside the database: {problems}. Keep the system as it is and call your security team."
    );
    Condition { kind: "chain_broken", name: "heads".into(), department: None, critical: true, message }
}

pub fn cost(department: Uuid, spent: f64, cap: f64) -> Option<Condition> {
    if cap <= 0.0 || spent < cap * 0.8 {
        return None;
    }
    let full = spent >= cap;
    let message = if full {
        format!("The daily AI limit of USD {cap:.2} is used up. Paid AI waits until tomorrow. Local AI can continue.")
    } else {
        format!("USD {spent:.2} of the daily AI limit of USD {cap:.2} is used.")
    };
    let day = start_of_today().date();
    Some(Condition {
        kind: if full { "cost_100" } else { "cost_80" },
        name: format!("cost:{department}:{day}:{full}"),
        department: Some(department),
        critical: full,
        message,
    })
}
/// After a call was paid for. The limit may be reached in the last minute of the day.
pub async fn after_spending(tx: &mut Tx, state: &AppState, department: Uuid) -> Result<()> {
    let Some(cap) = settings::department(tx, department).await?.daily_cost_cap_usd else {
        return Ok(());
    };
    let spent = crate::broker::spent_today(tx, department).await?;
    if let Some(c) = cost(department, spent, cap) {
        raise(tx, state, &c).await?;
    }
    Ok(())
}

pub const UNCONFIRMED: &str = "The e-mail settings were changed in the app and nobody has confirmed them yet. Whoever runs that mail server can read reset links and codes. Until a second platform administrator confirms the change, an account that is reset by e-mail loses its access.";
pub const WITHDRAWN: &str = "The e-mail settings were changed in the app and taken back before anybody confirmed them. Whoever ran that mail server could read the reset links and codes that were sent meanwhile. Look at the audit log and at the accounts that were reset.";
/// One for the platform and one for each department.
pub async fn mail_unconfirmed(conn: &mut PgConnection) -> Result<Vec<Condition>> {
    let departments: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM departments ORDER BY id").fetch_all(conn).await?;
    let one = |department| Condition {
        kind: "mail_unconfirmed",
        name: format!("mail:{}", chain_id(department)),
        department,
        critical: true,
        message: UNCONFIRMED.into(),
    };
    Ok(std::iter::once(None).chain(departments.into_iter().map(Some)).map(one).collect())
}

/// One use of emergency access, for as long as its alert is looked at.
#[derive(FromRow)]
pub struct Emergency {
    pub id: Uuid,
    department_id: Uuid,
    started_at: OffsetDateTime,
    ended_at: Option<OffsetDateTime>,
    items: i64,
}
pub async fn emergencies(conn: &mut PgConnection, ids: &[Uuid]) -> Result<Vec<Emergency>> {
    // The log is written by the clock of the API, a few milliseconds from the one of the database.
    Ok(sqlx::query_as(
        "SELECT b.id, b.department_id, b.started_at, b.ended_at,
                (SELECT count(DISTINCT a.object_id) FROM audit_log a WHERE a.chain = b.department_id AND a.actor = 'user:' || b.user_id AND a.object_type = 'item'
                 AND a.at_ms >= extract(epoch FROM b.started_at) * 1000 - 1000 AND a.at_ms <= extract(epoch FROM coalesce(b.ended_at, now())) * 1000 + 5000) AS items
         FROM (SELECT id, department_id, user_id, started_at, coalesce(ended_at, CASE WHEN expires_at <= now() THEN expires_at END) AS ended_at
               FROM break_glass WHERE id = ANY($1)) b ORDER BY b.started_at",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?)
}
impl Emergency {
    fn minutes(&self) -> i64 {
        (self.ended_at.unwrap_or_else(now) - self.started_at).whole_minutes().max(0)
    }
    pub fn condition(&self) -> Condition {
        let items = match self.items {
            1 => "1 item".into(),
            n => format!("{n} items"),
        };
        let message = match (self.ended_at, self.minutes()) {
            (None, _) => {
                format!("A platform administrator has opened emergency access to this department. Opened with it so far: {items}.")
            }
            (Some(_), minutes) => {
                let time = match minutes {
                    0 => "less than a minute".into(),
                    1 => "1 minute".into(),
                    n => format!("{n} minutes"),
                };
                format!("A platform administrator had emergency access to this department for {time} and opened {items}.")
            }
        };
        Condition {
            kind: EMERGENCY,
            name: format!("glass:{}", self.id),
            department: Some(self.department_id),
            critical: false,
            message: format!("{message} The audit log says who, why and which."),
        }
    }
    pub fn value(&self) -> Value {
        json!({"break_glass_id": self.id, "started_at": text(self.started_at), "ended_at": text_opt(self.ended_at),
            "minutes": self.minutes(), "items_opened": self.items})
    }
}
/// Brings the open alerts about emergency access up to date and returns those whose access is still open.
pub async fn refresh_emergencies(tx: &mut Tx) -> Result<Vec<Condition>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM break_glass b WHERE (ended_at IS NULL AND expires_at > now())
           OR EXISTS (SELECT 1 FROM alerts a WHERE a.dedupe = 'glass:' || b.id AND a.resolved_at IS NULL)",
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut open = vec![];
    for e in emergencies(tx, &ids).await? {
        let c = e.condition();
        let changed: Option<Uuid> =
            sqlx::query_scalar("UPDATE alerts SET message = $2 WHERE dedupe = $1 AND resolved_at IS NULL AND message <> $2 RETURNING id")
                .bind(&c.name)
                .bind(&c.message)
                .fetch_optional(&mut **tx)
                .await?;
        if let Some(id) = changed {
            tx.emit(LiveEvent::Alert { id, department_id: c.department });
        }
        if e.ended_at.is_none() {
            open.push(c);
        }
    }
    Ok(open)
}
