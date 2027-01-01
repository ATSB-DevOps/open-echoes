//! What a recording device says about how a recording came about: when it began and ended, whether a person ended it,
//! and where sound is missing. It is the word of the device. Echoes measured none of it. See CONTRACT section 29.

use super::warnings;
use crate::blob::{self, Owner};
use crate::crypto::{DataKey, canonical};
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::keys;
use crate::state::AppState;
use crate::util::text;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

const MOST_MISSING: usize = 1000;
/// No recording is longer than this.
const LONGEST_MS: i64 = 7 * 24 * 3600 * 1000;
/// How far the clock of the device may move during a recording.
const CLOCK_MS: i64 = 60_000;
const STORED_MAX: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EndedBy {
    Person,
    Itself,
}
/// Why a recording ended although nobody ended it.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The microphone went away: unplugged, taken by a call, or its permission withdrawn.
    MicrophoneLost,
    /// The recorder stopped without an error.
    RecorderStopped,
    RecorderError,
    /// The device could not store any more.
    StorageFailed,
    /// The page, the program or the device was closed or crashed.
    Crashed,
    DeviceAsleep,
    PowerLost,
    Unknown,
}
/// Why a stretch is missing.
#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    /// The microphone was switched off or taken by something else. The recording is silent there.
    MicrophoneMuted,
    /// Storing fell behind.
    StoringBehind,
    DeviceAsleep,
    Crashed,
    Unknown,
}
impl GapReason {
    /// Whether the recording runs on through the stretch, without a voice in it.
    fn in_file(self) -> bool {
        matches!(self, Self::MicrophoneMuted)
    }
}

/// start_ms and end_ms count from the beginning without the pauses, as if nothing were missing.
#[derive(Serialize, Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct Missing {
    start_ms: i64,
    end_ms: i64,
    reason: GapReason,
}
#[derive(Serialize, Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// RFC 3339, by the clock of the device.
    started_at: String,
    ended_at: String,
    ended_by: EndedBy,
    /// Goes with ended_by "itself" and only with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<EndReason>,
    /// In order, without overlaps, at most 1000. [] when nothing is missing.
    missing: Vec<Missing>,
    /// How long the recorder was paused by a person, all pauses together. 0 when it never was. Left out by a sender that does
    /// not know; then a recording that is too short cannot be told from one with a pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paused_ms: Option<i64>,
}

fn moment(value: &str) -> Result<OffsetDateTime> {
    let time = OffsetDateTime::parse(value, &Rfc3339).ok().map(|t| t.to_offset(time::UtcOffset::UTC));
    time.filter(|t| (2000..2100).contains(&t.year()))
        .ok_or_else(|| AppError::invalid("capture.started_at and capture.ended_at must be RFC 3339 times."))
}

impl Capture {
    /// What came with a new file of this kind, checked. Every way in goes through here.
    pub fn accept(sent: Option<Self>, kind: &str) -> Result<Option<Self>> {
        if sent.is_some() && !matches!(kind, "audio" | "video") {
            return Err(AppError::invalid("capture is only for recordings."));
        }
        sent.map(Self::checked).transpose()
    }
    /// With its times in UTC.
    fn checked(self) -> Result<Self> {
        let bad = |why: &str| Err(AppError::invalid(format!("capture is not valid: {why}")));
        let (from, to) = (moment(&self.started_at)?, moment(&self.ended_at)?);
        let elapsed = (to - from).whole_milliseconds();
        if elapsed < 0 || elapsed > LONGEST_MS as i128 {
            return bad("it must end after it started, within 7 days.");
        }
        if (self.ended_by == EndedBy::Itself) != self.reason.is_some() {
            return bad("reason goes with ended_by itself, and only with it.");
        }
        if self.missing.len() > MOST_MISSING {
            return bad("missing can have at most 1000 entries. Join those that are close together.");
        }
        let mut last = 0;
        for m in &self.missing {
            if m.start_ms < last || m.end_ms <= m.start_ms {
                return bad("missing must be in order, without overlaps, and each must end after it starts.");
            }
            last = m.end_ms;
        }
        if last as i128 > elapsed + CLOCK_MS as i128 {
            return bad("a missing stretch lies after the end.");
        }
        if self.paused_ms.is_some_and(|p| p < 0 || p as i128 > elapsed + CLOCK_MS as i128) {
            return bad("paused_ms is negative or longer than the recording.");
        }
        Ok(Self { started_at: text(from), ended_at: text(to), ..self })
    }

    /// Whether it says that the recording is not whole.
    pub fn interrupted(&self) -> bool {
        self.ended_by == EndedBy::Itself || !self.missing.is_empty()
    }
    pub fn pauses_known(&self) -> bool {
        self.paused_ms.is_some()
    }
    fn elapsed_ms(&self) -> Result<i64> {
        Ok((moment(&self.ended_at)? - moment(&self.started_at)?).whole_milliseconds() as i64)
    }
    /// How long the file should be by this report, when the length that was measured cannot be right. Too long is always
    /// noticed: more sound than time has passed. Too short only when the sender says how long the pauses were.
    ///
    /// The clock of the device may be set while it records, by the minute that is allowed for the missing stretches too, and
    /// 2 % leave room for recorders whose sample rate or time stamps are not exact. A list with as many stretches as are
    /// allowed was perhaps shortened by joining them, sound in between included, so it says nothing about the length.
    pub fn length_differs(&self, measured_ms: i64) -> Result<Option<i64>> {
        if self.missing.len() >= MOST_MISSING {
            return Ok(None);
        }
        let lost: i64 = self.missing.iter().filter(|m| !m.reason.in_file()).map(|m| m.end_ms - m.start_ms).sum();
        let reported = (self.elapsed_ms()? - lost - self.paused_ms.unwrap_or(0)).max(0);
        let room = CLOCK_MS + reported / 50;
        let differs = measured_ms > reported + room || self.paused_ms.is_some() && measured_ms < reported - room;
        Ok(differs.then_some(reported))
    }
    /// The same report has the same digest in one department. Keyed, because the times could be guessed from a plain hash.
    fn digest(&self, department: &DataKey) -> Result<String> {
        // Pauses are no interruption, and earlier senders did not count them.
        let same = Self { paused_ms: None, ..self.clone() };
        Ok(department.derive("echoes:v1:capture").mac(canonical(&serde_json::to_value(same)?).as_bytes()))
    }
    pub fn missing_ms(&self) -> i64 {
        self.missing.iter().map(|m| m.end_ms - m.start_ms).sum()
    }
    /// What the log says: how many and why, no times.
    pub fn for_log(&self) -> Result<Value> {
        let mut reasons: BTreeMap<String, i64> = BTreeMap::new();
        for m in &self.missing {
            *reasons.entry(serde_json::to_value(m.reason)?.as_str().unwrap_or("").to_owned()).or_default() += 1;
        }
        Ok(
            json!({"reported_by": "device", "ended_by": self.ended_by, "reason": self.reason, "missing": self.missing.len(), "missing_reasons": reasons}),
        )
    }
    pub fn value(&self) -> Value {
        // Where a stretch belongs in the file, and so in the transcript: what was lost before it takes no time there.
        let mut lost = 0;
        let missing: Vec<Value> = self
            .missing
            .iter()
            .map(|m| {
                let at = m.start_ms - lost;
                if !m.reason.in_file() {
                    lost += m.end_ms - m.start_ms;
                }
                json!({"start_ms": m.start_ms, "end_ms": m.end_ms, "at_ms": at, "reason": m.reason})
            })
            .collect();
        json!({"reported_by": "device", "started_at": self.started_at, "ended_at": self.ended_at, "ended_by": self.ended_by, "reason": self.reason,
            "missing": missing, "missing_ms": self.missing_ms(), "paused_ms": self.paused_ms})
    }

    /// Keeps it with a new item, sealed under the item's key as a file of its own, and warns when something is missing.
    /// Nothing writes it a second time. Returns what the log says about it: codes, counts and the hash of the file.
    pub async fn store(&self, tx: &mut Tx, state: &AppState, department: Uuid, item: Uuid) -> Result<Value> {
        // The hash of a file is kept in clear. Without something random in it the times could be guessed from it.
        let kept = json!({"format": "echoes-capture-v1", "reported_by": "device", "random": Uuid::new_v4(), "capture": self});
        let mut writer = state.blobs.writer().await?;
        writer.write(&serde_json::to_vec(&kept)?).await?;
        let file = writer.finish().await?;
        let owner = Owner { department: Some(department), item: Some(item), job: None };
        blob::insert(tx, state, owner, &file, "capture", "", "application/json").await?;
        if self.interrupted() {
            let by_itself = self.ended_by == EndedBy::Itself;
            let params = json!({"missing": self.missing.len(), "missing_ms": self.missing_ms(), "ended_by_itself": by_itself});
            warnings::of_source(tx, department, item, "recording_interrupted", &params).await?;
        }
        let mut entry = self.for_log()?;
        entry["sha256"] = file.sha256.clone().into();
        Ok(entry)
    }
}

/// Where a report belongs: the upload it came with, and what is known of the file.
pub struct Sent<'a> {
    pub department: Uuid,
    pub upload: Option<Uuid>,
    pub whole_sha256: Option<&'a str>,
    /// Of the first 16 MiB.
    pub first_sha256: Option<&'a str>,
}
/// Keeps the fact that an interruption was reported, from the moment the upload begins. Giving up the upload does not
/// take it back.
pub async fn remember(tx: &mut Tx, state: &AppState, sent: &Sent<'_>, report: Option<&Capture>) -> Result<()> {
    let Some(c) = report.filter(|c| c.interrupted()) else { return Ok(()) };
    let key = keys::department(tx, state, sent.department).await?;
    sqlx::query(
        "INSERT INTO capture_reports (id, department_id, upload_id, whole_sha256, first_part_sha256, digest, missing, missing_ms, ended_by_itself)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(Uuid::new_v4())
    .bind(sent.department)
    .bind(sent.upload)
    .bind(sent.whole_sha256)
    .bind(sent.first_sha256)
    .bind(c.digest(&key)?)
    .bind(c.missing.len() as i32)
    .bind(c.missing_ms())
    .bind(c.ended_by == EndedBy::Itself)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
/// Warns when the same file, or one that begins with the same 16 MiB, came to the department before with a report of an
/// interruption, and comes now with another report or with none.
pub async fn compare(tx: &mut Tx, state: &AppState, sent: &Sent<'_>, report: Option<&Capture>, item: Uuid) -> Result<()> {
    let digest = match report {
        Some(c) => Some(c.digest(&keys::department(tx, state, sent.department).await?)?),
        None => None,
    };
    let earlier: Vec<(i32, i64, bool)> = sqlx::query_as(
        "SELECT missing, missing_ms, ended_by_itself FROM capture_reports WHERE department_id = $1 AND (whole_sha256 = $2 OR first_part_sha256 = $3)
           AND upload_id IS DISTINCT FROM coalesce($4, '00000000-0000-0000-0000-000000000000'::uuid) AND digest IS DISTINCT FROM $5 ORDER BY created_at DESC, id",
    )
    .bind(sent.department)
    .bind(sent.whole_sha256)
    .bind(sent.first_sha256)
    .bind(sent.upload)
    .bind(digest)
    .fetch_all(&mut **tx)
    .await?;
    let Some((missing, missing_ms, by_itself)) = earlier.first() else { return Ok(()) };
    let params = json!({"earlier": earlier.len(), "missing": missing, "missing_ms": missing_ms, "ended_by_itself": by_itself, "report_given": report.is_some()});
    warnings::of_source(tx, sent.department, item, "earlier_interruption_reported", &params).await
}

/// What the device reported about this item, with the text of the file that holds it.
pub async fn load(conn: &mut PgConnection, state: &AppState, item: Uuid) -> Result<Option<(Capture, String)>> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM blobs WHERE item_id = $1 AND kind = 'capture' AND deleted_at IS NULL ORDER BY created_at LIMIT 1",
    )
    .bind(item)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(id) = id else { return Ok(None) };
    let bytes = blob::load(conn, state, id).await?.bytes(state, STORED_MAX).await?;
    let mut kept: Value = serde_json::from_slice(&bytes)?;
    Ok(Some((serde_json::from_value(kept["capture"].take())?, String::from_utf8_lossy(&bytes).into_owned())))
}
/// The same for a page or a job, or null.
pub async fn of(conn: &mut PgConnection, state: &AppState, item: Uuid) -> Result<Value> {
    Ok(load(conn, state, item).await?.map_or(Value::Null, |(c, _)| c.value()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(v: Value) -> Result<Capture> {
        serde_json::from_value::<Capture>(v).map_err(|_| AppError::invalid("shape"))?.checked()
    }
    fn base() -> Value {
        json!({"started_at": "2026-12-26T09:00:00+08:00", "ended_at": "2026-12-26T10:00:00+08:00", "ended_by": "person", "missing": []})
    }

    #[test]
    fn only_what_makes_sense_is_taken() {
        let with = |field: &str, v: Value| {
            let mut b = base();
            b[field] = v;
            read(b).is_ok()
        };
        let gap = |from: i64, to: i64| json!({"start_ms": from, "end_ms": to, "reason": "device_asleep"});
        assert_eq!(read(base()).unwrap().started_at, "2026-12-26T01:00:00Z");
        assert!(with("missing", json!([gap(0, 5000), gap(5000, 6000), gap(3_599_000, 3_600_000)])));
        for bad in [
            json!([gap(5000, 6000), gap(0, 5000)]),
            json!([gap(0, 5000), gap(4000, 6000)]),
            json!([gap(5000, 5000)]),
            json!([gap(-1, 5000)]),
            json!([gap(0, 3_700_000)]),
            json!([{"start_ms": 0, "end_ms": 5, "reason": "the witness left"}]),
            json!([{"start_ms": 0, "end_ms": 5, "reason": "unknown", "note": "the witness left"}]),
            json!([{"start_ms": 0.5, "end_ms": 5, "reason": "unknown"}]),
            Value::Null,
            (0..1001).map(|i| gap(i * 10, i * 10 + 5)).collect(),
        ] {
            assert!(!with("missing", bad.clone()), "{bad}");
        }
        assert!(with("missing", (0..1000).map(|i| gap(i * 10, i * 10 + 5)).collect()));
        for (field, v) in [
            ("ended_at", json!("2026-12-26T08:59:59+08:00")),
            ("ended_at", json!("2027-12-26T10:00:00+08:00")),
            ("started_at", json!("this morning")),
            ("started_at", json!("0001-01-01T00:00:00Z")),
            ("ended_by", json!("itself")),
            ("ended_by", json!("somebody")),
            ("reason", json!("crashed")),
            ("note", json!("the witness left")),
        ] {
            assert!(!with(field, v.clone()), "{field} {v}");
        }
        let mut itself = base();
        (itself["ended_by"], itself["reason"]) = (json!("itself"), json!("microphone_lost"));
        assert!(read(itself.clone()).is_ok());
        itself["reason"] = "the witness pulled the plug".into();
        assert!(read(itself).is_err());
    }

    #[test]
    fn a_length_is_only_doubted_when_it_cannot_be_right() {
        let hour = 3_600_000;
        let of = |missing: Value, paused: Value| {
            let mut b = base();
            (b["missing"], b["paused_ms"]) = (missing, paused);
            read(b).unwrap()
        };
        let lost = json!([{"start_ms": 0, "end_ms": 600_000, "reason": "device_asleep"}, {"start_ms": 700_000, "end_ms": 900_000, "reason": "microphone_muted"}]);
        for (c, measured, expected) in [
            (of(json!([]), Value::Null), hour, None),
            (of(json!([]), Value::Null), hour + 60_000 + hour / 50, None),
            (of(json!([]), Value::Null), hour + 61_000 + hour / 50, Some(hour)),
            // There may have been a pause that nobody told.
            (of(json!([]), Value::Null), 4000, None),
            (of(json!([]), json!(0)), 4000, Some(hour)),
            (of(json!([]), json!(0)), hour - 60_000, None),
            (of(json!([]), json!(1_800_000)), 1_800_000, None),
            (of(json!([]), json!(1_800_000)), hour, Some(1_800_000)),
            // What was lost takes no time in the file, what was muted does.
            (of(lost.clone(), json!(0)), hour - 600_000, None),
            (of(lost, json!(0)), hour, Some(hour - 600_000)),
        ] {
            assert_eq!(c.length_differs(measured).unwrap(), expected, "{measured}");
        }
        let full: Value = (0..1000).map(|i| json!({"start_ms": i * 3000, "end_ms": i * 3000 + 2999, "reason": "device_asleep"})).collect();
        assert_eq!(of(full, json!(0)).length_differs(hour * 2).unwrap(), None);
        for bad in [json!(-1), json!(hour + 60_001), json!(1.5)] {
            let mut b = base();
            b["paused_ms"] = bad;
            assert!(read(b).is_err());
        }
        assert_eq!(read(base()).unwrap().value()["paused_ms"], Value::Null);
    }

    #[test]
    fn places_in_the_file_leave_out_what_was_lost() {
        let mut b = base();
        b["missing"] = json!([{"start_ms": 1000, "end_ms": 5000, "reason": "storing_behind"}, {"start_ms": 6000, "end_ms": 7000, "reason": "microphone_muted"},
            {"start_ms": 9000, "end_ms": 9500, "reason": "device_asleep"}]);
        let c = read(b).unwrap();
        let v = c.value();
        let at: Vec<i64> = v["missing"].as_array().unwrap().iter().map(|m| m["at_ms"].as_i64().unwrap()).collect();
        assert_eq!((at, v["missing_ms"].as_i64()), (vec![1000, 2000, 5000], Some(5500)));
        let log = c.for_log().unwrap();
        assert_eq!(log["missing_reasons"], json!({"device_asleep": 1, "microphone_muted": 1, "storing_behind": 1}));
        assert!(!log.to_string().contains("ms\"") && !log.to_string().contains("2026"));
    }
}
