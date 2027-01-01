//! What a report rests on. Certificates, locks, disposals and evidence packs are held against the audit log in both
//! directions: each that the tables name must be in the log, by the same person, at the same time and with the same hash, and
//! the other way round. What is not compared with anything is said in each report. Every field is on the list in
//! tests/api/fields.txt.

use super::sheet::{Sheet, cells};
use crate::error::Result;
use crate::evidence::log_check;
use crate::measures::Area;
use crate::state::AppState;
use crate::util::{now, text};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

/// Rows of one kind in one direction. The number in the summary is of all.
const MOST: i64 = 5000;
type Note = (&'static str, &'static str);
const NOTE: Note = (
    "Somebody may have changed the database. Do not rely on these rows. Call your security team.",
    "Pangkalan data mungkin telah diubah. Jangan bergantung pada baris ini. Hubungi pasukan keselamatan anda.",
);
const NOTE_CUT: Note = (
    "NOT ALL ARE LISTED: at most 5000 of each kind and problem. The number in the summary is complete. Somebody may have changed the database. Do not rely on these rows. Call your security team.",
    "TIDAK SEMUA DISENARAIKAN: paling banyak 5000 bagi setiap jenis dan masalah. Bilangan dalam ringkasan adalah lengkap. Pangkalan data mungkin telah diubah. Jangan bergantung pada baris ini. Hubungi pasukan keselamatan anda.",
);

pub struct Kind {
    name: (&'static str, &'static str),
    /// From where the rows come, with `items i`, the id of the thing and its time.
    rows: &'static str,
    id: &'static str,
    at: &'static str,
    action: &'static str,
    /// Which entries `a` are about it at all.
    about: &'static str,
    /// Whether the entry `a` and the row say the same.
    same: &'static str,
    /// An entry that ends what this one says.
    until: &'static str,
}
pub const CERTIFICATE: Kind = Kind {
    name: ("Certificate", "Pengesahan"),
    rows: "items i",
    id: "i.id",
    at: "i.certified_at",
    action: "item.certified",
    about: "true",
    same: "split_part(a.actor, ':', 2) = i.certified_by::text AND abs(a.at_ms - extract(epoch FROM i.certified_at) * 1000) < 60000
           AND i.sha256 = coalesce((SELECT o.detail::jsonb->>'sha256' FROM audit_log o WHERE o.chain = i.department_id AND o.object_id = i.id::text
             AND o.action IN ('item.created', 'item.stored') AND o.detail::jsonb->>'sha256' <> '' ORDER BY o.seq DESC LIMIT 1), i.sha256)
           AND i.kind = coalesce((SELECT o.detail::jsonb->>'kind' FROM audit_log o WHERE o.chain = i.department_id AND o.object_id = i.id::text
             AND o.action = 'item.created' ORDER BY o.seq LIMIT 1), i.kind)",
    until: "item.reopened",
};
pub const LOCK: Kind = Kind {
    name: ("Locked statement", "Pernyataan dikunci"),
    rows: "statements s JOIN items i ON i.id = s.item_id",
    id: "s.id",
    at: "s.locked_at",
    action: "statement.locked",
    about: "a.detail::jsonb->>'statement_id' = s.id::text",
    same: "a.detail::jsonb->>'sha256' = s.sha256 AND split_part(a.actor, ':', 2) = s.locked_by::text
           AND abs(a.at_ms - extract(epoch FROM s.locked_at) * 1000) < 60000 AND s.status = 'locked'",
    until: "",
};
pub const DISPOSAL: Kind = Kind {
    name: ("Disposal", "Pelupusan"),
    rows: "disposals d JOIN items i ON i.id = d.item_id",
    id: "i.id",
    at: "d.created_at",
    action: "item.disposed",
    about: "true",
    same: "a.detail::jsonb->>'certificate_sha256' = encode(sha256(convert_to(d.certificate, 'UTF8')), 'hex') AND a.detail::jsonb->>'sha256' = i.sha256
           AND abs(a.at_ms - extract(epoch FROM d.created_at) * 1000) < 60000",
    until: "",
};
pub const PACK: Kind = Kind {
    name: ("Evidence pack", "Pakej bukti"),
    rows: "jobs j JOIN items i ON i.id = j.item_id LEFT JOIN blobs b ON b.id = j.result_blob_id",
    id: "j.id",
    at: "CASE WHEN j.kind = 'export' AND j.params->>'format' = 'evidence_pack' AND j.result_blob_id IS NOT NULL THEN j.finished_at END",
    action: "export.created",
    about: "a.detail::jsonb->>'job_id' = j.id::text",
    // The entry is by the worker. Who asked for the pack is in the one before it.
    same: "a.detail::jsonb->>'format' = 'evidence_pack' AND a.detail::jsonb->>'sha256' = b.sha256 AND coalesce(a.detail::jsonb->>'size', b.size::text) = b.size::text
           AND abs(a.at_ms - extract(epoch FROM j.finished_at) * 1000) < 60000
           AND EXISTS (SELECT 1 FROM audit_log q WHERE q.chain = a.chain AND q.object_id = a.object_id AND q.action = 'export.requested'
             AND q.detail::jsonb->>'job_id' = j.id::text AND split_part(q.actor, ':', 2) = j.requested_by::text)",
    until: "",
};

/// Entry `a` is about the item `i`.
const ENTRY: &str = "a.chain = i.department_id AND a.object_type = 'item' AND a.object_id = i.id::text";
impl Kind {
    /// Whether an entry about the row has this detail at all. Those of earlier versions lack some.
    pub fn logged(&self, detail: &str) -> String {
        format!(
            "EXISTS (SELECT 1 FROM audit_log a WHERE {ENTRY} AND a.action = '{}' AND {} AND a.detail::jsonb->>'{detail}' IS NOT NULL)",
            self.action, self.about
        )
    }
    /// That no later entry ended what the entry `a` says.
    fn last(&self) -> String {
        format!(
            "NOT EXISTS (SELECT 1 FROM audit_log n WHERE n.chain = a.chain AND n.object_id = a.object_id AND n.seq > a.seq AND n.action = '{}')",
            self.until
        )
    }
    /// The rows of a list as the table `x`. x.at is the time of the entry that names the row as it is, so a time that was moved by
    /// less than what the comparison allows neither shows nor decides about the period. A row that no entry names so has its own
    /// time, and stands among the contradictions.
    pub fn rows(&self, columns: &str, joins: &str) -> String {
        let (rows, at, action, about, same, last) = (self.rows, self.at, self.action, self.about, self.same, self.last());
        format!(
            "(SELECT {columns}, coalesce((SELECT timestamptz 'epoch' + max(a.at_ms) * interval '1 millisecond' FROM audit_log a
                WHERE {ENTRY} AND a.action = '{action}' AND {about} AND {same} AND {last}), {at}) AS at
              FROM {rows} {joins} WHERE {{ITEMS}} AND {at} >= $6::timestamptz - interval '1 minute' AND {at} < $7::timestamptz + interval '1 minute') x"
        )
    }
}
/// The rows of `Kind::rows` that count.
pub const IN_PERIOD: &str = "x.at >= $6 AND x.at < $7";

/// Whether the audit logs that a report rests on are sound: those of its department and of the platform, walked now. A report
/// about the whole system names what the check of every hour found in each department, because walking all takes too long.
pub async fn logs(conn: &mut PgConnection, state: &AppState, area: &Area, s: &mut Sheet, of_log: bool) -> Result<()> {
    let w = s.w;
    let mut found = vec![];
    if let Some(d) = area.department {
        found.push((json!(w.t("Log of the department", "Log jabatan")), log_check(state, Some(d)).await?, text(now())));
    }
    found.push((json!(w.t("Log of the platform", "Log seluruh sistem")), log_check(state, None).await?, text(now())));
    if area.department.is_none() && !of_log {
        let kept: Vec<(String, Option<Value>)> = sqlx::query_as(
            "SELECT d.name, s.value FROM departments d LEFT JOIN settings s ON s.key = 'chain:' || d.id ORDER BY lower(d.name)",
        )
        .fetch_all(conn)
        .await?;
        for (name, v) in kept {
            let v = v.unwrap_or_else(|| json!({"valid": null, "problem": "not_yet"}));
            let at = v["checked_at"].as_str().unwrap_or("").to_owned();
            found.push((json!(name), v, at));
        }
    }
    let why = |problem: &Value| match problem.as_str() {
        None => "",
        Some("entry_changed") => {
            w.t("An entry or a checkpoint was changed or removed.", "Ada catatan atau titik semak yang diubah atau dibuang.")
        }
        Some("shortened") => w.t("Entries at the end are missing.", "Catatan di hujung tiada."),
        Some("no_checkpoint") => w.t("There is no signed checkpoint.", "Tiada titik semak yang ditandatangani."),
        Some("checkpoint_missing") => w.t("A signed checkpoint is missing.", "Satu titik semak yang ditandatangani tiada."),
        Some("not_yet") => w.t("Not checked yet.", "Belum disemak."),
        _ => w.t("It could not be checked.", "Ia tidak dapat disemak."),
    };
    let failed = found.iter().filter(|f| f.1["valid"] == false).count();
    s.fact("Audit logs that failed their check", "Log audit yang gagal dalam semakan", "int", failed);
    let (title, note) = if failed > 0 {
        (("AN AUDIT LOG FAILED ITS CHECK", "LOG AUDIT GAGAL DALAM SEMAKAN"), Some(NOTE_LOG))
    } else {
        (("Check of the audit logs", "Semakan log audit"), None)
    };
    s.table(
        title,
        note,
        &[
            ("log", "Audit log", "Log audit", "text"),
            ("valid", "Passed its check", "Lulus semakan", "bool"),
            ("problem", "Problem", "Masalah", "text"),
            ("checked", "Checked at", "Disemak pada", "datetime"),
        ],
        found.iter().map(|(name, v, at)| cells![name, v["valid"], why(&v["problem"]), at]).collect(),
    );
    Ok(())
}
const NOTE_LOG: Note = (
    "NOT CONFIRMED: this report rests on a log that failed its check. Call your security team.",
    "TIDAK DISAHKAN: laporan ini bergantung pada log yang gagal dalam semakan. Hubungi pasukan keselamatan anda.",
);

/// What was compared, said in the report itself.
pub fn basis(s: &mut Sheet, kind: &str) {
    let said = match kind {
        "evidence_status" => (
            "Who, when, and the SHA-256 of certificates, locked statements and evidence packs, with the kind of the item and the size of the pack where the log has them. The log of earlier versions has no sizes: the list of evidence packs says for which the size was compared. The rest is read from the database as it is: the number of statements by state, titles, and the names that belong to the people and departments today.",
            "Siapa, bila dan SHA-256 bagi pengesahan, pernyataan yang dikunci dan pakej bukti, serta jenis item dan saiz pakej jika ada dalam log. Log versi terdahulu tiada saiz: senarai pakej bukti menyatakan saiz yang mana telah dibandingkan. Selebihnya dibaca daripada pangkalan data seperti sedia ada: bilangan pernyataan mengikut status, tajuk, serta nama orang dan jabatan pada hari ini.",
        ),
        "retention_and_disposal" => (
            "The disposals, which are printed from their certificates. What must be kept until when, and what is on hold, is read from the database as it is.",
            "Pelupusan, yang dicetak daripada sijilnya. Apa yang perlu disimpan sehingga bila, dan apa yang dalam pegangan, dibaca daripada pangkalan data seperti sedia ada.",
        ),
        "audit_activity" | "security_events" => (
            "This report is made from the log itself, and the check of the log stands in it. The names beside the entries are those that the people and departments have today.",
            "Laporan ini dibuat daripada log itu sendiri, dan semakan log itu ada di dalamnya. Nama di sebelah catatan ialah nama orang dan jabatan pada hari ini.",
        ),
        _ => (
            "Nothing in this report. It is read from the database as it is.",
            "Tiada apa-apa dalam laporan ini. Ia dibaca daripada pangkalan data seperti sedia ada.",
        ),
    };
    s.means(("Compared with the audit log", "Dibandingkan dengan log audit"), said);
}

pub async fn evidence(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    check(conn, area, s, &[CERTIFICATE, LOCK, PACK]).await
}
pub async fn disposals(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    check(conn, area, s, &[DISPOSAL]).await
}

async fn check(conn: &mut PgConnection, area: &Area, s: &mut Sheet, kinds: &[Kind]) -> Result<()> {
    let (mut found, mut total) = (vec![], 0);
    for k in kinds {
        let (id, rows, at, action, about, same, last) = (k.id, k.rows, k.at, k.action, k.about, k.same, k.last());
        let unnamed: Vec<(Uuid, Uuid, i64)> = area
            .rows(&mut *conn, &format!("SELECT {id}, i.id, count(*) OVER () FROM {rows} WHERE {{ITEMS}} AND {at} >= $6 AND {at} < $7
                AND NOT EXISTS (SELECT 1 FROM audit_log a WHERE {ENTRY} AND a.action = '{action}' AND {about} AND {same} AND {last}) LIMIT {MOST}"))
            .await?;
        let known: String = match k.action {
            "statement.locked" => "(a.detail::jsonb->>'statement_id')::uuid".into(),
            "export.created" => "(a.detail::jsonb->>'job_id')::uuid".into(),
            _ => "a.object_id::uuid".into(),
        };
        // Of a workspace only what its items were made in: a row that is gone cannot say where it was.
        let missing: Vec<(Uuid, Uuid, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {known}, a.object_id::uuid, count(*) OVER () FROM audit_log a WHERE a.action = '{action}' AND a.object_type = 'item' AND a.at_ms >= $3 AND a.at_ms < $4
               AND ($1::uuid IS NULL OR a.chain = $1) AND ($5 OR a.detail::jsonb->>'format' = 'evidence_pack')
               AND ($2::uuid IS NULL OR $2::text = (SELECT c.detail::jsonb->>'workspace_id' FROM audit_log c WHERE c.chain = a.chain
                 AND c.object_id = a.object_id AND c.action = 'item.created' ORDER BY c.seq LIMIT 1))
               AND {last} AND NOT EXISTS (SELECT 1 FROM {rows} WHERE {ENTRY} AND {at} IS NOT NULL AND {about} AND {same}) LIMIT {MOST}"
        )))
        .bind(area.department)
        .bind(area.workspace)
        .bind(area.from.unix_timestamp() * 1000)
        .bind(area.to.unix_timestamp() * 1000)
        .bind(action != "export.created")
        .fetch_all(&mut *conn)
        .await?;
        let name = s.w.t(k.name.0, k.name.1);
        let not_logged = s.w.t("The audit log does not name it as it is here.", "Log audit tidak menamakannya seperti di sini.");
        let not_here = s.w.t("The audit log names it, but not as it is here.", "Log audit menamakannya, tetapi bukan seperti di sini.");
        total += [&unnamed, &missing].iter().filter_map(|rows| rows.first()).map(|r| r.2).sum::<i64>();
        found.extend(unnamed.into_iter().map(|(id, item, _)| cells![name, id, item, not_logged]));
        found.extend(missing.into_iter().map(|(id, item, _)| cells![name, id, item, not_here]));
    }
    s.fact("Contradictions with the audit log", "Percanggahan dengan log audit", "int", total);
    if !found.is_empty() {
        s.list(
            ("CONTRADICTIONS WITH THE AUDIT LOG", "PERCANGGAHAN DENGAN LOG AUDIT"),
            Some(if total > found.len() as i64 { NOTE_CUT } else { NOTE }),
            &[
                ("what", "What", "Apa", "text"),
                ("id", "ID", "ID", "text"),
                ("item", "Item ID", "ID item", "text"),
                ("problem", "Problem", "Masalah", "text"),
            ],
            found,
        );
    }
    Ok(())
}
