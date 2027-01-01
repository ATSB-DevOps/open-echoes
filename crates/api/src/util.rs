//! Small helpers: times, pages, request extractors.

use crate::error::{AppError, Result};
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;

/// Days in Echoes are calendar days in Malaysia, which has no daylight saving.
pub const TIMEZONE: &str = "Asia/Kuala_Lumpur";
const LOCAL: UtcOffset = match UtcOffset::from_hms(8, 0, 0) {
    Ok(o) => o,
    Err(_) => UtcOffset::UTC,
};

pub fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}
pub fn now_ms() -> i64 {
    (now().unix_timestamp_nanos() / 1_000_000) as i64
}
pub fn text(time: OffsetDateTime) -> String {
    let time = time.replace_nanosecond(time.millisecond() as u32 * 1_000_000).unwrap_or(time);
    time.format(&Rfc3339).unwrap_or_default()
}
pub fn text_opt(time: Option<OffsetDateTime>) -> Option<String> {
    time.map(text)
}
pub fn ms_to_text(ms: i64) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(ms as i128 * 1_000_000).map(text).unwrap_or_default()
}
pub fn start_of_today() -> OffsetDateTime {
    now().to_offset(LOCAL).replace_time(time::Time::MIDNIGHT)
}

/// RFC 3339, or a whole local day. With `end`, a day means the start of the next one.
pub fn parse_time(value: &str, end: bool) -> Result<OffsetDateTime> {
    if let Ok(time) = OffsetDateTime::parse(value, &Rfc3339) {
        return Ok(time);
    }
    let format = time::macros::format_description!("[year]-[month]-[day]");
    let date = Date::parse(value, &format).map_err(|_| AppError::invalid("Dates must look like 2026-12-31 or be RFC 3339 times."))?;
    let day = date.midnight().assume_offset(LOCAL);
    Ok(if end { day + Duration::days(1) } else { day })
}

/// A reporting period. Defaults to the last 30 days.
pub fn period(from: Option<&str>, to: Option<&str>) -> Result<(OffsetDateTime, OffsetDateTime)> {
    let to = to.map(|t| parse_time(t, true)).transpose()?.unwrap_or_else(|| start_of_today() + Duration::days(1));
    let from = from.map(|t| parse_time(t, false)).transpose()?.unwrap_or(to - Duration::days(30));
    if from >= to || to - from > Duration::days(3 * 366) {
        return Err(AppError::invalid("The period must end after it starts and cover at most three years."));
    }
    Ok((from, to))
}

/// Keyset paging over (created_at, id), newest first.
pub struct Page {
    pub before: OffsetDateTime,
    pub before_id: Uuid,
    pub limit: i64,
}
impl Page {
    pub fn new(cursor: Option<&str>, limit: Option<i64>) -> Result<Self> {
        let limit = limit.unwrap_or(50).clamp(1, 200);
        let Some(cursor) = cursor.filter(|c| !c.is_empty()) else {
            return Ok(Self { before: now() + Duration::days(3650), before_id: Uuid::max(), limit });
        };
        let bad = || AppError::invalid("The cursor is not valid.");
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(cursor).map_err(|_| bad())?;
        let raw = String::from_utf8(raw).map_err(|_| bad())?;
        let (micros, id) = raw.split_once('|').ok_or_else(bad)?;
        let nanos = micros.parse::<i128>().map_err(|_| bad())?.checked_mul(1000).ok_or_else(bad)?;
        Ok(Self {
            before: OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| bad())?,
            before_id: id.parse().map_err(|_| bad())?,
            limit,
        })
    }
    pub fn cursor(at: OffsetDateTime, id: Uuid) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{}|{id}", at.unix_timestamp_nanos() / 1000))
    }
    /// `keys` are the (time, id) of the rows read with LIMIT `limit`.
    pub fn next(&self, keys: &[(OffsetDateTime, Uuid)]) -> Option<String> {
        (keys.len() as i64 == self.limit).then(|| keys.last().map(|(t, i)| Self::cursor(*t, *i))).flatten()
    }
}
pub fn list(items: Vec<Value>) -> Value {
    json!({"items": items, "next": null})
}
/// Only the newest of them, and how many there are.
pub fn newest((items, total): (Vec<Value>, i64)) -> Value {
    json!({"items": items, "next": null, "total": total})
}

/// Display names for a set of users.
pub struct People(HashMap<Uuid, String>);
impl People {
    pub async fn load(conn: &mut PgConnection, ids: impl IntoIterator<Item = Option<Uuid>>) -> Result<Self> {
        let ids: Vec<Uuid> = ids.into_iter().flatten().collect::<std::collections::HashSet<_>>().into_iter().collect();
        if ids.is_empty() {
            return Ok(Self(HashMap::new()));
        }
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("SELECT id, display_name FROM users WHERE id = ANY($1)").bind(&ids).fetch_all(conn).await?;
        Ok(Self(rows.into_iter().collect()))
    }
    pub fn get(&self, id: Option<Uuid>) -> Value {
        match id {
            Some(id) => json!({"id": id, "name": self.name(id)}),
            None => Value::Null,
        }
    }
    pub fn name(&self, id: Uuid) -> &str {
        self.0.get(&id).map(String::as_str).unwrap_or("Unknown")
    }
}

pub fn error_value(code: &Option<String>, message: &Option<String>) -> Value {
    match code {
        Some(code) => json!({"code": code, "message": message.as_deref().unwrap_or("")}),
        None => Value::Null,
    }
}

/// Text that a stranger may have written, for a log: no control characters, nothing that turns or hides text, at most `max` characters.
pub fn foreign_text(text: &str, max: usize) -> String {
    // Unicode's Default_Ignorable_Code_Point, and the line and direction marks.
    let hidden = |c: char| {
        matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
    };
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !hidden(*c)).take(max).collect();
    clean.trim().to_owned()
}

/// Trims a required text field and checks its length.
pub fn require_text(value: &str, what: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(AppError::invalid(format!("{what} must have between 1 and {max} characters.")));
    }
    Ok(value.to_owned())
}

/// A language tag such as "ms" or "zh-Hans".
pub fn check_language(code: &str) -> Result<String> {
    let ok = (2..=12).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if ok { Ok(code.to_owned()) } else { Err(AppError::invalid("That is not a language code.")) }
}

/// JSON body with our own error shape.
pub struct Body<T>(pub T);
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = AppError;
    async fn from_request(req: Request, state: &S) -> Result<Self> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(JsonRejection::BytesRejection(_)) => {
                Err(AppError::new(axum::http::StatusCode::PAYLOAD_TOO_LARGE, "too_large", "The request is too large."))
            }
            // serde repeats a value that is not in a list, so only the names of fields and the list are passed on.
            Err(JsonRejection::JsonDataError(e)) => {
                let detail = std::error::Error::source(&e).map(|s| s.to_string()).unwrap_or_default();
                if let Some((_, expected)) = detail.strip_prefix("unknown variant").and_then(|d| d.rsplit_once("`, expected ")) {
                    return Err(AppError::invalid(format!(
                        "One of the values is not in the list. Expected {}.",
                        expected.replace('`', "")
                    )));
                }
                let named = ["missing field", "unknown field", "duplicate field"].iter().any(|p| detail.starts_with(p));
                let field = if named { detail.split('`').nth(1).unwrap_or("") } else { "" };
                Err(AppError::invalid(match field.is_empty() {
                    true => "The request does not have the expected fields.".to_owned(),
                    false => {
                        format!("The request does not have the expected fields. Check \"{field}\".")
                    }
                }))
            }
            Err(_) => Err(AppError::invalid("The request must be JSON.")),
        }
    }
}

/// Query string with our own error shape.
pub struct Q<T>(pub T);
impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for Q<T> {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        let Query(value) = Query::<T>::from_request_parts(parts, state)
            .await
            .map_err(|_| AppError::invalid("A value in the address is missing or not valid."))?;
        Ok(Self(value))
    }
}

/// An id in the path. Anything that is not a UUID does not exist.
pub struct Id(pub Uuid);
impl<S: Send + Sync> FromRequestParts<S> for Id {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        let Path(id) = Path::<Uuid>::from_request_parts(parts, state).await.map_err(|_| AppError::not_found())?;
        Ok(Self(id))
    }
}
pub struct Ids(pub Uuid, pub Uuid);
impl<S: Send + Sync> FromRequestParts<S> for Ids {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self> {
        let Path((a, b)) = Path::<(Uuid, Uuid)>::from_request_parts(parts, state).await.map_err(|_| AppError::not_found())?;
        Ok(Self(a, b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_round_trip() {
        let (t, id) = (now(), Uuid::new_v4());
        let p = Page::new(Some(&Page::cursor(t, id)), None).unwrap();
        assert_eq!(p.before_id, id);
        assert!((p.before - t).abs() < Duration::microseconds(2));
        assert!(Page::new(Some("nonsense"), None).is_err());
    }

    #[test]
    fn foreign_text_hides_nothing() {
        assert_eq!(foreign_text("a\u{1b}[31mb\u{202e}c\u{e0041}\u{e0142}d\u{fe0f}\u{3164}\n", 200), "a [31mbcd");
        assert_eq!(foreign_text("Ditolak: 拒绝 மறுப்பு", 200), "Ditolak: 拒绝 மறுப்பு");
    }

    #[test]
    fn days_are_malaysian() {
        assert_eq!(text(parse_time("2026-12-25", false).unwrap().to_offset(UtcOffset::UTC)), "2026-12-24T16:00:00Z");
        assert_eq!(text(parse_time("2026-12-25", true).unwrap().to_offset(UtcOffset::UTC)), "2026-12-25T16:00:00Z");
        assert!(parse_time("yesterday", false).is_err());
    }
}
