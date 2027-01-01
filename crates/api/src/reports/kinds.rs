//! The figures of each report. Tables hold counts, times, money, ids, names of staff and titles of items that the reader
//! may open, and nothing else of their content.

use super::against_log::{self, CERTIFICATE, DISPOSAL, IN_PERIOD as COUNTED, LOCK, PACK};
use super::sheet::{Sheet, Words, cells};
use crate::audit::chain_id;
use crate::authz::{Access, Classification, Role};
use crate::broker::prompts;
use crate::content::Keyring;
use crate::crypto::place;
use crate::custody::NOT_SUSPENDED;
use crate::error::Result;
use crate::measures::Area;
use crate::state::AppState;
use crate::util::{ms_to_text, text, text_opt};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use time::OffsetDateTime;
use uuid::Uuid;

pub struct Kind {
    pub name: &'static str,
    pub scopes: &'static [&'static str],
    pub title: (&'static str, &'static str),
}
impl Kind {
    /// Drawn from the audit log, so it is for whoever may read that.
    pub fn of_log(&self) -> bool {
        matches!(self.name, "audit_activity" | "security_events")
    }
    /// The least role that may have it for a department.
    pub fn department_role(&self, access: &Access) -> Role {
        match self.name {
            "access_review" => Role::Operator,
            _ if self.of_log() => access.log_role(),
            _ => Role::Viewer,
        }
    }
}
const ALL: &[&str] = &["platform", "department", "workspace"];
const UPPER: &[&str] = &["platform", "department"];
pub const KINDS: [Kind; 9] = [
    Kind { name: "usage_and_cost", scopes: ALL, title: ("Use and cost", "Penggunaan dan kos") },
    Kind { name: "turnaround_and_backlog", scopes: ALL, title: ("Turnaround and backlog", "Tempoh siap dan tunggakan") },
    Kind { name: "transcription_quality", scopes: ALL, title: ("Transcription quality", "Mutu transkripsi") },
    Kind { name: "ai_register_and_use", scopes: UPPER, title: ("AI register and use", "Daftar dan penggunaan AI") },
    Kind { name: "access_review", scopes: ALL, title: ("Who has access", "Siapa ada akses") },
    Kind { name: "audit_activity", scopes: UPPER, title: ("Audit activity", "Aktiviti audit") },
    Kind { name: "retention_and_disposal", scopes: ALL, title: ("Retention and disposal", "Penyimpanan dan pelupusan") },
    Kind { name: "evidence_status", scopes: ALL, title: ("Evidence status", "Status bukti") },
    Kind { name: "security_events", scopes: UPPER, title: ("Security events", "Peristiwa keselamatan") },
];

/// What a report shows, and the items whose title is in it. An API key may read reports but not items, so what it makes
/// has no titles.
pub async fn figures(
    conn: &mut PgConnection,
    state: &AppState,
    area: &Area,
    kind: &Kind,
    (w, coded): (Words, bool),
    person: bool,
) -> Result<(Value, Vec<Uuid>)> {
    let mut s = Sheet::new(w, area.totals_only(), coded);
    match kind.name {
        "usage_and_cost" => usage(conn, area, &mut s).await?,
        "turnaround_and_backlog" => turnaround(conn, area, &mut s).await?,
        "transcription_quality" => quality(conn, area, &mut s).await?,
        "ai_register_and_use" => register(conn, state, area, &mut s).await?,
        "access_review" => access(conn, state, area, &mut s).await?,
        "audit_activity" => activity(conn, area, &mut s).await?,
        "retention_and_disposal" => retention(conn, area, &mut s).await?,
        "evidence_status" => evidence(conn, area, &mut s).await?,
        _ => security(conn, area, &mut s).await?,
    }
    if kind.of_log() || matches!(kind.name, "retention_and_disposal" | "evidence_status") {
        against_log::logs(conn, state, area, &mut s, kind.of_log()).await?;
    }
    against_log::basis(&mut s, kind.name);
    if s.totals_only {
        s.means(
            ("Whole system", "Seluruh sistem"),
            (
                "Totals only. Lists of items, people and reasons are in the reports of each department.",
                "Jumlah sahaja. Senarai item, orang dan sebab ada dalam laporan setiap jabatan.",
            ),
        );
    }
    let named = if person { s.add_titles(conn, state).await? } else { vec![] };
    Ok((s.finish(), named))
}

/// Said under lists that can be cut. The counts in the summary are always of everything.
const CUT: Option<(&str, &str)> =
    Some(("At most 5000 rows. The counts above are complete.", "Paling banyak 5000 baris. Bilangan di atas adalah lengkap."));
const IN_PERIOD: &str = "i.created_at >= $6 AND i.created_at < $7";

async fn usage(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let kinds: Vec<(String, i64, i64, i64)> = area
        .rows(conn, &format!("SELECT i.kind, count(*), coalesce(sum(i.size), 0)::bigint, coalesce(sum(i.duration_ms), 0)::bigint FROM items i WHERE {{ITEMS}} AND {IN_PERIOD} GROUP BY 1 ORDER BY 2 DESC"))
        .await?;
    type Use = (String, String, i64, i64, i64, i64, i64, f64);
    let calls: Vec<Use> = area
        .rows(conn, "SELECT m.model, m.purpose, count(*) FILTER (WHERE m.status <> 'refused'), count(*) FILTER (WHERE m.status = 'refused'), coalesce(sum(m.input_tokens), 0)::bigint,
                            coalesce(sum(m.output_tokens), 0)::bigint, coalesce(sum(m.audio_ms) FILTER (WHERE m.status <> 'refused'), 0)::bigint, coalesce(sum(m.cost_usd), 0)
                     FROM model_call_log m JOIN items i ON i.id = m.item_id WHERE {ITEMS} AND m.created_at >= $6 AND m.created_at < $7 GROUP BY 1, 2 ORDER BY 8 DESC")
        .await?;
    let places: Vec<(String, i64, i64, i64, f64)> = area
        .rows(conn, &format!("SELECT d.name, coalesce(a.items, 0), coalesce(a.length, 0), coalesce(c.calls, 0), coalesce(c.cost, 0) FROM departments d
                     LEFT JOIN (SELECT i.department_id, count(*) AS items, sum(i.duration_ms)::bigint AS length FROM items i WHERE {{ITEMS}} AND {IN_PERIOD} GROUP BY 1) a ON a.department_id = d.id
                     LEFT JOIN (SELECT i.department_id, count(*) FILTER (WHERE m.status <> 'refused') AS calls, sum(m.cost_usd) AS cost FROM model_call_log m JOIN items i ON i.id = m.item_id
                                WHERE {{ITEMS}} AND m.created_at >= $6 AND m.created_at < $7 GROUP BY 1) c ON c.department_id = d.id
                     WHERE a.department_id IS NOT NULL OR c.department_id IS NOT NULL ORDER BY 5 DESC"))
        .await?;
    let days: Vec<(String, i64, f64)> = area
        .rows(conn, "SELECT to_char(m.created_at AT TIME ZONE 'Asia/Kuala_Lumpur', 'YYYY-MM-DD'), count(*), coalesce(sum(m.cost_usd), 0) FROM model_call_log m JOIN items i ON i.id = m.item_id
                     WHERE {ITEMS} AND m.status <> 'refused' AND m.created_at >= $6 AND m.created_at < $7 GROUP BY 1 ORDER BY 1")
        .await?;
    s.fact("Items added", "Item ditambah", "int", kinds.iter().map(|k| k.1).sum::<i64>());
    s.fact("Length of recordings", "Tempoh rakaman", "duration_ms", kinds.iter().map(|k| k.3).sum::<i64>());
    s.fact("AI calls", "Panggilan AI", "int", calls.iter().map(|c| c.2).sum::<i64>());
    s.fact("Estimated AI cost", "Anggaran kos AI", "usd", calls.iter().map(|c| c.7).sum::<f64>());
    s.table(
        ("Items added", "Item ditambah"),
        None,
        &[
            ("kind", "Kind", "Jenis", "item_kind"),
            ("items", "Items", "Item", "int"),
            ("size", "Size", "Saiz", "bytes"),
            ("length", "Length", "Tempoh", "duration_ms"),
        ],
        kinds.into_iter().map(|k| cells![k.0, k.1, k.2, k.3]).collect(),
    );
    s.table(
        ("AI use by model and purpose", "Penggunaan AI mengikut model dan tujuan"),
        None,
        &[
            ("model", "Model", "Model", "text"),
            ("purpose", "Purpose", "Tujuan", "purposes"),
            ("calls", "Calls", "Panggilan", "int"),
            ("refused", "Refused", "Ditolak", "int"),
            ("input", "Tokens in", "Token masuk", "int"),
            ("output", "Tokens out", "Token keluar", "int"),
            ("audio", "Audio sent", "Audio dihantar", "duration_ms"),
            ("cost", "Cost", "Kos", "usd"),
        ],
        calls.into_iter().map(|c| cells![c.0, c.1, c.2, c.3, c.4, c.5, c.6, c.7]).collect(),
    );
    s.table(
        ("By department", "Mengikut jabatan"),
        None,
        &[
            ("department", "Department", "Jabatan", "text"),
            ("items", "Items added", "Item ditambah", "int"),
            ("length", "Length of recordings", "Tempoh rakaman", "duration_ms"),
            ("calls", "AI calls", "Panggilan AI", "int"),
            ("cost", "Cost", "Kos", "usd"),
        ],
        places.into_iter().map(|p| cells![p.0, p.1, p.2, p.3, p.4]).collect(),
    );
    s.table(
        ("AI cost by day", "Kos AI mengikut hari"),
        None,
        &[("day", "Day", "Hari", "date"), ("calls", "Calls", "Panggilan", "int"), ("cost", "Cost", "Kos", "usd")],
        days.into_iter().map(|d| cells![d.0, d.1, d.2]).collect(),
    );
    s.means(
        ("Cost", "Kos"),
        ("Estimated using provider prices. Invoices may differ.", "Dianggarkan mengikut harga penyedia. Invois mungkin berbeza."),
    );
    s.means(
        ("Refused", "Ditolak"),
        (
            "Calls that the rules of the department or the installation stopped before anything was sent.",
            "Panggilan yang dihentikan oleh peraturan jabatan atau sistem sebelum apa-apa dihantar.",
        ),
    );
    Ok(())
}

async fn turnaround(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let (draft, certified) = crate::measures::turnaround(conn, area).await?;
    let backlog = crate::measures::backlog(conn, area).await?;
    let ms = |v: Option<f64>| v.map(|v| (v * 1000.0) as i64);
    s.fact("Items waiting to be checked", "Item menunggu semakan", "int", backlog.iter().map(|b| b.1).sum::<i64>());
    s.table(
        ("How long the work takes", "Berapa lama kerja mengambil masa"),
        None,
        &[
            ("step", "Step", "Langkah", "text"),
            ("median", "Median", "Median", "duration_ms"),
            ("p90", "9 of 10 within", "9 daripada 10 dalam", "duration_ms"),
        ],
        vec![
            cells![s.w.t("From adding to machine text", "Dari ditambah hingga teks mesin"), ms(draft.0), ms(draft.1)],
            cells![s.w.t("From machine text to certified", "Dari teks mesin hingga disahkan"), ms(certified.0), ms(certified.1)],
        ],
    );
    let age = |b: &str| match b {
        "0-1d" => s.w.t("Less than a day", "Kurang sehari"),
        "1-3d" => s.w.t("1 to 3 days", "1 hingga 3 hari"),
        "3-7d" => s.w.t("3 to 7 days", "3 hingga 7 hari"),
        _ => s.w.t("More than a week", "Lebih seminggu"),
    };
    let rows = backlog.iter().map(|b| cells![age(b.0), b.1]).collect();
    s.table(
        ("Waiting now, by age", "Menunggu sekarang, mengikut umur"),
        None,
        &[("age", "Age", "Umur", "text"), ("items", "Items", "Item", "int")],
        rows,
    );
    let status: Vec<(String, i64)> = area
        .rows(conn, &format!("SELECT i.status, count(*) FROM items i WHERE {{ITEMS}} AND {IN_PERIOD} GROUP BY 1 ORDER BY 2 DESC"))
        .await?;
    s.table(
        ("Items added in the period, by state now", "Item ditambah dalam tempoh, mengikut status kini"),
        None,
        &[("status", "State", "Status", "item_status"), ("items", "Items", "Item", "int")],
        status.into_iter().map(|r| cells![r.0, r.1]).collect(),
    );
    let oldest: Vec<(Uuid, String, OffsetDateTime)> = area
        .rows(conn, "SELECT i.id, i.kind, coalesce(i.ready_at, i.created_at) FROM items i WHERE {ITEMS} AND i.status = 'needs_review' ORDER BY 3 LIMIT 50")
        .await?;
    s.list(
        ("Waiting longest", "Paling lama menunggu"),
        Some(("At most 50.", "Paling banyak 50.")),
        &[
            ("item", "Item ID", "ID item", "item"),
            ("kind", "Kind", "Jenis", "item_kind"),
            ("since", "Text ready since", "Teks sedia sejak", "datetime"),
        ],
        oldest.into_iter().map(|r| cells![r.0, r.1, text(r.2)]).collect(),
    );
    s.means(("Median", "Median"), ("Half of the items took less.", "Separuh daripada item mengambil masa kurang."));
    Ok(())
}

async fn quality(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let rows = crate::measures::quality(conn, area, true).await?;
    let own = crate::measures::quality(conn, area, false).await?;
    let (words, changed): (i64, i64) = (rows.iter().map(|r| r.1).sum(), rows.iter().map(|r| r.2).sum());
    s.fact("Words a machine heard or read", "Perkataan yang didengar atau dibaca mesin", "int", words);
    s.fact(
        "Corrections per 100 of these words",
        "Pembetulan setiap 100 perkataan tersebut",
        "number",
        (words > 0).then(|| changed as f64 * 100.0 / words as f64),
    );
    s.table(
        ("Recordings and scans, by language", "Rakaman dan imbasan, mengikut bahasa"),
        None,
        &[
            ("language", "Language", "Bahasa", "language"),
            ("words", "Machine words", "Perkataan mesin", "int"),
            ("changed", "Words changed", "Perkataan diubah", "int"),
            ("rate", "Per 100 words", "Setiap 100 perkataan", "number"),
            ("disagree", "Models disagree", "Model tidak sepakat", "percent"),
        ],
        rows.into_iter()
            .map(|r| cells![r.0, r.1, r.2, (r.1 > 0).then(|| r.2 as f64 * 100.0 / r.1 as f64), (r.4 > 0).then(|| r.3 as f64 / r.4 as f64)])
            .collect(),
    );
    s.table(
        ("Typed text, by language", "Teks bertaip, mengikut bahasa"),
        Some((
            "Taken from documents and web pages as it stands there. No model wrote it, so it says nothing about the quality of the machine.",
            "Diambil daripada dokumen dan laman web seperti sedia ada. Tiada model yang menulisnya, jadi ia tidak menunjukkan mutu mesin.",
        )),
        &[
            ("language", "Language", "Bahasa", "language"),
            ("words", "Words", "Perkataan", "int"),
            ("changed", "Words changed", "Perkataan diubah", "int"),
        ],
        own.into_iter().map(|r| cells![r.0, r.1, r.2]).collect(),
    );
    if area.by_person {
        let people: Vec<(String, i64, i64)> = area
            .rows(conn, "SELECT u.display_name, count(*), coalesce(sum(r.words_changed), 0)::bigint FROM segment_revisions r JOIN items i ON i.id = r.item_id JOIN users u ON u.id = r.author_id
                         WHERE {ITEMS} AND r.source = 'human' AND r.created_at >= $6 AND r.created_at < $7 GROUP BY u.id ORDER BY 3 DESC")
            .await?;
        s.list(
            ("Corrections by person", "Pembetulan mengikut orang"),
            None,
            &[
                ("person", "Person", "Orang", "text"),
                ("edits", "Edits", "Suntingan", "int"),
                ("words", "Words changed", "Perkataan diubah", "int"),
            ],
            people.into_iter().map(|p| cells![p.0, p.1, p.2]).collect(),
        );
    }
    s.means(
        ("Per 100 words", "Setiap 100 perkataan"),
        (
            "Words that differ between the first machine text and the certified text, for every 100 the machine wrote, in items certified in the period. A word changed twice counts once. Lower is better.",
            "Perkataan yang berbeza antara teks mesin yang pertama dan teks yang disahkan, bagi setiap 100 yang ditulis mesin, dalam item yang disahkan dalam tempoh. Perkataan yang diubah dua kali dikira sekali. Lebih rendah lebih baik.",
        ),
    );
    s.means(
        ("Models disagree", "Model tidak sepakat"),
        (
            "Share of words a second model heard differently, where one was used. It is not a measure of confidence.",
            "Bahagian perkataan yang didengar berbeza oleh model kedua, jika digunakan. Ia bukan ukuran keyakinan.",
        ),
    );
    Ok(())
}

async fn register(conn: &mut PgConnection, state: &AppState, area: &Area, s: &mut Sheet) -> Result<()> {
    let models: Vec<(String, String, String, String, i64, i64, f64, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT model, provider, host, string_agg(DISTINCT purpose, ', ' ORDER BY purpose), count(*) FILTER (WHERE status <> 'refused'), count(*) FILTER (WHERE status = 'error'),
                coalesce(sum(cost_usd), 0), max(created_at) FILTER (WHERE status <> 'refused')
         FROM model_call_log WHERE ($1::uuid IS NULL OR department_id = $1) AND created_at >= $2 AND created_at < $3 GROUP BY 1, 2, 3 ORDER BY 5 DESC",
    )
    .bind(area.department)
    .bind(area.from)
    .bind(area.to)
    .fetch_all(&mut *conn)
    .await?;
    let mut services = vec![state.cfg.provider_host()];
    services.extend(crate::broker::openai::list(conn).await?.into_iter().filter(|e| !e.purposes.is_empty()).map(|e| e.url));
    s.fact("Service set now", "Perkhidmatan yang ditetapkan kini", "text", services.join(", "));
    s.fact(
        "Sent for storage or training",
        "Dihantar untuk simpanan atau latihan",
        "text",
        s.w.t(
            "Google requests disable storage. Check other providers separately.",
            "Permintaan Google mematikan penyimpanan. Semak penyedia lain secara berasingan.",
        ),
    );
    s.table(
        ("Models used", "Model digunakan"),
        None,
        &[
            ("model", "Model", "Model", "text"),
            ("provider", "Provider", "Pembekal", "text"),
            ("host", "Host", "Hos", "text"),
            ("purposes", "Purposes", "Tujuan", "purposes"),
            ("calls", "Calls", "Panggilan", "int"),
            ("errors", "Failed", "Gagal", "int"),
            ("cost", "Cost", "Kos", "usd"),
            ("last", "Last used", "Terakhir digunakan", "datetime"),
        ],
        models.into_iter().map(|m| cells![m.0, m.1, m.2, m.3, m.4, m.5, m.6, text_opt(m.7)]).collect(),
    );
    let protection:Vec<(Option<bool>,Option<String>,Option<String>,String,i64,i64)>=sqlx::query_as(
        "SELECT (masking->>'masked')::boolean,masking->>'finder',masking->>'rules',coalesce(kind,'-'),count(*),coalesce(sum(amount::bigint),0)::bigint
         FROM model_call_log LEFT JOIN LATERAL jsonb_each_text(masking->'counts') c(kind,amount) ON true
         WHERE ($1::uuid IS NULL OR department_id=$1) AND created_at >= $2 AND created_at < $3 GROUP BY 1,2,3,4 ORDER BY 1,2,3,4")
         .bind(area.department).bind(area.from).bind(area.to).fetch_all(&mut *conn).await?;
    s.table(
        ("Text masking", "Penyamaran teks"),
        Some((
            "A call can appear under several kinds. A blank means no record.",
            "Satu panggilan boleh muncul di bawah beberapa jenis. Ruang kosong bermaksud tiada rekod.",
        )),
        &[
            ("masked", "Masking", "Penyamaran", "bool"),
            ("finder", "Finder", "Pengesan", "text"),
            ("rules", "Rule fingerprint", "Cap jari peraturan", "text"),
            ("kind", "Kind", "Jenis", "text"),
            ("calls", "Calls", "Panggilan", "int"),
            ("count", "Passages", "Petikan", "int"),
        ],
        protection.into_iter().map(|r| cells![r.0, r.1, r.2, r.3, r.4, r.5]).collect(),
    );
    s.table(
        ("Instructions for the models now", "Arahan kepada model kini"),
        None,
        &[
            ("id", "Name", "Nama", "text"),
            ("purpose", "Purpose", "Tujuan", "purposes"),
            ("version", "Version", "Versi", "text"),
            ("sha256", "SHA-256", "SHA-256", "text"),
        ],
        prompts::ALL.iter().map(|p| cells![p.id, p.purpose, p.version, p.sha256()]).collect(),
    );
    let rules: Vec<(String, Value)> =
        sqlx::query_as("SELECT name, settings FROM departments WHERE $1::uuid IS NULL OR id = $1 ORDER BY lower(name)")
            .bind(area.department)
            .fetch_all(&mut *conn)
            .await?;
    s.table(
        ("Rules of the departments now", "Peraturan jabatan kini"),
        None,
        &[
            ("department", "Department", "Jabatan", "text"),
            ("ai", "AI on", "AI aktif", "bool"),
            ("max", "Outside AI ceiling", "Had AI luar", "text"),
            ("max_local", "Own network ceiling", "Had rangkaian sendiri", "text"),
            ("second", "Second check", "Semakan kedua", "bool"),
            ("cap", "Daily limit", "Had harian", "usd"),
            ("self", "May certify own edits", "Boleh sahkan suntingan sendiri", "bool"),
        ],
        rules
            .into_iter()
            .map(|(n, r)| {
                cells![
                    n,
                    r["ai_enabled"],
                    s.w.pick(&Classification::labels(r["max_ai_classification"].as_str().unwrap_or(""))),
                    s.w.pick(&Classification::labels(r["max_local_ai_classification"].as_str().unwrap_or("internal"))),
                    r["second_opinion"],
                    r["daily_cost_cap_usd"],
                    r["allow_self_certify"]
                ]
            })
            .collect(),
    );
    let refused: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT policy_reason, count(*) FROM model_call_log WHERE status = 'refused' AND ($1::uuid IS NULL OR department_id = $1) AND created_at >= $2 AND created_at < $3 GROUP BY 1 ORDER BY 2 DESC",
    )
    .bind(area.department)
    .bind(area.from)
    .bind(area.to)
    .fetch_all(conn)
    .await?;
    s.table(
        ("Calls stopped by the rules", "Panggilan dihentikan oleh peraturan"),
        None,
        &[("reason", "Reason", "Sebab", "refusal"), ("calls", "Calls", "Panggilan", "int")],
        refused.into_iter().map(|r| cells![r.0, r.1]).collect(),
    );
    Ok(())
}

/// Names of the workspaces that the reader may open, by id.
async fn workspace_names(conn: &mut PgConnection, state: &AppState, area: &Area, ids: Vec<Uuid>) -> Result<BTreeMap<Uuid, String>> {
    let ids: Vec<Uuid> = ids.into_iter().filter(|id| area.may_open(*id)).collect();
    let rows: Vec<(Uuid, Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT id, department_id, name_sealed FROM workspaces WHERE id = ANY($1)").bind(ids).fetch_all(&mut *conn).await?;
    let mut ring = Keyring::new(state);
    let mut names = BTreeMap::new();
    for (id, department, sealed) in rows {
        let key = ring.department(&mut *conn, department).await?;
        names.insert(id, key.open_str(place("workspaces", "name", &id.to_string(), None), &sealed)?);
    }
    Ok(names)
}

async fn access(conn: &mut PgConnection, state: &AppState, area: &Area, s: &mut Sheet) -> Result<()> {
    type Row = (String, String, String, String, Option<Uuid>, String, String, OffsetDateTime, Option<OffsetDateTime>, bool);
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT u.display_name, CASE WHEN u.kind = 'service' THEN 'API' ELSE u.email END, g.scope, coalesce(d.name, '-'), g.workspace_id, g.role, g.source, g.created_at,
                CASE WHEN u.kind = 'service' THEN (SELECT max(last_used_at) FROM service_keys k WHERE k.user_id = u.id) ELSE u.last_sign_in_at END, u.disabled OR NOT {NOT_SUSPENDED}
         FROM grants g JOIN users u ON u.id = g.user_id LEFT JOIN departments d ON d.id = g.department_id
         WHERE ($1::uuid IS NULL OR g.department_id = $1) AND ($2::uuid IS NULL OR g.workspace_id = $2)
         ORDER BY lower(u.display_name), g.scope, d.name"
    )))
    .bind(area.department)
    .bind(area.workspace)
    .fetch_all(&mut *conn)
    .await?;
    let idle = rows.iter().filter(|r| r.8.is_none_or(|t| area.to - t > time::Duration::days(90))).count();
    s.fact("Grants", "Pemberian akses", "int", rows.len());
    s.fact("Not used for 90 days", "Tidak digunakan 90 hari", "int", idle);
    if area.totals_only() {
        let mut by: BTreeMap<(String, String, String), i64> = BTreeMap::new();
        for r in &rows {
            *by.entry((r.2.clone(), r.3.clone(), r.5.clone())).or_default() += 1;
        }
        s.table(
            ("Grants by department and role", "Pemberian akses mengikut jabatan dan peranan"),
            None,
            &[
                ("scope", "Scope", "Skop", "scope"),
                ("department", "Department", "Jabatan", "text"),
                ("role", "Role", "Peranan", "role"),
                ("grants", "Grants", "Pemberian akses", "int"),
            ],
            by.into_iter().map(|((scope, department, role), n)| cells![scope, department, role, n]).collect(),
        );
    }
    // A program gets the ids.
    let ids = if s.totals_only || s.coded { vec![] } else { rows.iter().filter_map(|r| r.4).collect() };
    let names = workspace_names(conn, state, area, ids).await?;
    let place = |id: Option<Uuid>| id.map(|id| names.get(&id).cloned().unwrap_or_else(|| id.to_string()));
    let mut columns = vec![
        ("person", "Person or system", "Orang atau sistem", "text"),
        ("address", "E-mail", "E-mel", "text"),
        ("scope", "Scope", "Skop", "scope"),
        ("department", "Department", "Jabatan", "text"),
        ("workspace", "Case or project", "Kes atau projek", "text"),
        ("role", "Role", "Peranan", "role"),
        ("source", "Given by", "Diberi oleh", "given_by"),
        ("since", "Since", "Sejak", "date"),
        ("used", "Last used", "Terakhir digunakan", "datetime"),
        ("blocked", "Blocked", "Disekat", "bool"),
    ];
    let mut cells: Vec<Vec<Value>> =
        rows.into_iter().map(|r| cells![r.0, r.1, r.2, r.3, place(r.4), r.5, r.6, text(r.7), text_opt(r.8), r.9]).collect();
    // Addresses are for those who give access.
    if !area.by_person {
        columns.remove(1);
        cells.iter_mut().for_each(|row| drop(row.remove(1)));
    }
    s.list(("Who has access to what", "Siapa ada akses kepada apa"), None, &columns, cells);
    if area.workspace.is_some() {
        s.means(
            ("Not in this list", "Tiada dalam senarai ini"),
            (
                "People with a role for the whole department. The review of the department lists them, and emergency access.",
                "Orang yang mempunyai peranan bagi seluruh jabatan. Semakan jabatan menyenaraikan mereka, dan akses kecemasan.",
            ),
        );
        return Ok(());
    }
    let glasses: Vec<(String, String, String, OffsetDateTime, OffsetDateTime)> = sqlx::query_as(
        "SELECT u.display_name, d.name, b.reason, b.started_at, coalesce(b.ended_at, b.expires_at) FROM break_glass b JOIN users u ON u.id = b.user_id JOIN departments d ON d.id = b.department_id
         WHERE ($1::uuid IS NULL OR b.department_id = $1) AND b.started_at >= $2 AND b.started_at < $3 ORDER BY b.started_at",
    )
    .bind(area.department)
    .bind(area.from)
    .bind(area.to)
    .fetch_all(conn)
    .await?;
    s.fact("Emergency access opened", "Akses kecemasan dibuka", "int", glasses.len());
    s.list(
        ("Emergency access in the period", "Akses kecemasan dalam tempoh"),
        None,
        &[
            ("person", "Person", "Orang", "text"),
            ("department", "Department", "Jabatan", "text"),
            ("reason", "Reason", "Sebab", "text"),
            ("from", "From", "Dari", "datetime"),
            ("to", "To", "Hingga", "datetime"),
        ],
        glasses.into_iter().map(|g| cells![g.0, g.1, g.2, text(g.3), text(g.4)]).collect(),
    );
    s.means(
        ("Case or project", "Kes atau projek"),
        ("One that you may not open yourself is given as its id.", "Yang tidak boleh anda buka sendiri diberi sebagai ID."),
    );
    Ok(())
}

async fn chain_counts(conn: &mut PgConnection, area: &Area, by: &'static str) -> Result<Vec<(String, i64)>> {
    let sql = format!(
        "SELECT {by}, count(*) FROM audit_log a WHERE a.chain = $1 AND a.at_ms >= $2 AND a.at_ms < $3 GROUP BY 1 ORDER BY 2 DESC, 1"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(chain_id(area.department))
        .bind(area.from.unix_timestamp() * 1000)
        .bind(area.to.unix_timestamp() * 1000)
        .fetch_all(conn)
        .await?)
}
const ACTOR: &str = "coalesce((SELECT u.display_name FROM users u WHERE a.actor = 'user:' || u.id OR a.actor = 'service:' || u.id),
        CASE WHEN a.actor LIKE 'server:%' THEN 'server operator (' || substr(a.actor, 8) || ')' ELSE a.actor END)";
const DAY: &str = "to_char(to_timestamp(a.at_ms / 1000.0) AT TIME ZONE 'Asia/Kuala_Lumpur', 'YYYY-MM-DD')";

async fn activity(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let actions = chain_counts(conn, area, "a.action").await?;
    s.fact("Entries", "Catatan", "int", actions.iter().map(|a| a.1).sum::<i64>());
    let columns =
        |k: &'static str, en: &'static str, ms: &'static str, t: &'static str| [(k, en, ms, t), ("entries", "Entries", "Catatan", "int")];
    let rows = |list: Vec<(String, i64)>| list.into_iter().map(|r| cells![r.0, r.1]).collect::<Vec<_>>();
    s.table(("By action", "Mengikut tindakan"), None, &columns("action", "Action", "Tindakan", "action"), rows(actions));
    let people = chain_counts(conn, area, ACTOR).await?;
    s.list(("By person or system", "Mengikut orang atau sistem"), None, &columns("actor", "Who", "Siapa", "actor"), rows(people));
    let mut days = chain_counts(conn, area, DAY).await?;
    days.sort();
    s.table(("By day", "Mengikut hari"), None, &columns("day", "Day", "Hari", "date"), rows(days));
    s.means(
        ("Entries", "Catatan"),
        (
            "Entries of one audit log: the department's, or that of the whole system. Each entry is chained to the one before it.",
            "Catatan satu log audit: log jabatan, atau log seluruh sistem. Setiap catatan dirantai kepada catatan sebelumnya.",
        ),
    );
    Ok(())
}

/// How many of something each department has, for reports without a list of them.
async fn by_department(
    conn: &mut PgConnection,
    area: &Area,
    s: &mut Sheet,
    title: (&'static str, &'static str),
    kind: &against_log::Kind,
) -> Result<()> {
    if !area.totals_only() {
        return Ok(());
    }
    let rows: Vec<(String, i64)> = area
        .rows(conn, &format!("SELECT d.name, count(*) FROM {} JOIN departments d ON d.id = x.department_id WHERE {COUNTED} GROUP BY d.id ORDER BY 2 DESC, 1", kind.rows("i.department_id", "")))
        .await?;
    s.table(
        title,
        None,
        &[("department", "Department", "Jabatan", "text"), ("count", "Count", "Bilangan", "int")],
        rows.into_iter().map(|r| cells![r.0, r.1]).collect(),
    );
    Ok(())
}

async fn retention(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let (overdue, due, held, none): (i64, i64, i64, i64) = area
        .row(conn, "SELECT count(*) FILTER (WHERE i.retention_until <= now()), count(*) FILTER (WHERE i.retention_until > now() AND i.retention_until < now() + interval '30 days'),
                           count(*) FILTER (WHERE i.legal_hold), count(*) FILTER (WHERE i.retention_until IS NULL) FROM items i WHERE {ITEMS} AND i.status <> 'disposed'")
        .await?;
    s.fact("Past their date", "Melepasi tarikh", "int", overdue);
    s.fact("Due within 30 days", "Tiba masa dalam 30 hari", "int", due);
    s.fact("On legal hold", "Dalam pegangan undang-undang", "int", held);
    s.fact("Without a date", "Tanpa tarikh", "int", none);
    let late: Vec<(Uuid, String, String, OffsetDateTime, bool)> = area
        .rows(conn, "SELECT i.id, i.kind, i.status, i.retention_until, i.legal_hold FROM items i WHERE {ITEMS} AND i.status <> 'disposed' AND i.retention_until < now() + interval '30 days' ORDER BY 4 LIMIT 5000")
        .await?;
    s.list(
        ("Due now or soon", "Tiba masa sekarang atau tidak lama lagi"),
        CUT,
        &[
            ("item", "Item ID", "ID item", "item"),
            ("kind", "Kind", "Jenis", "item_kind"),
            ("status", "State", "Status", "item_status"),
            ("until", "Keep until", "Simpan hingga", "date"),
            ("hold", "Legal hold", "Pegangan undang-undang", "bool"),
        ],
        late.into_iter().map(|r| cells![r.0, r.1, r.2, text(r.3), r.4]).collect(),
    );
    let gone: Vec<(Uuid, String, OffsetDateTime)> = area
        .rows(
            conn,
            &format!("SELECT x.id, x.certificate, x.at FROM {} WHERE {COUNTED} ORDER BY 3", DISPOSAL.rows("i.id, d.certificate", "")),
        )
        .await?;
    s.fact("Disposed of in the period", "Dilupuskan dalam tempoh", "int", gone.len());
    by_department(conn, area, s, ("Disposed of in the period", "Dilupuskan dalam tempoh"), &DISPOSAL).await?;
    s.list(
        ("Disposed of in the period", "Dilupuskan dalam tempoh"),
        None,
        &[
            ("item", "Item ID", "ID item", "item"),
            ("at", "When", "Bila", "datetime"),
            ("by", "By", "Oleh", "text"),
            ("reason", "Reason", "Sebab", "text"),
            ("sha256", "SHA-256 of the original", "SHA-256 fail asal", "text"),
        ],
        gone.into_iter()
            .map(|(id, certificate, at)| {
                let c: Value = serde_json::from_str(&certificate).unwrap_or_default();
                cells![id, text(at), c["disposal"]["disposed_by"], c["disposal"]["reason"], c["sha256"]]
            })
            .collect(),
    );
    against_log::disposals(conn, area, s).await
}

async fn evidence(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    let certified: Vec<(Uuid, String, String, Option<String>, OffsetDateTime, i64)> = area
        .rows(
            conn,
            &format!(
                "SELECT x.id, x.kind, x.sha256, x.display_name, x.at, count(*) OVER () FROM {} WHERE {COUNTED} ORDER BY 5 LIMIT 5000",
                CERTIFICATE.rows("i.id, i.kind, i.sha256, u.display_name", "LEFT JOIN users u ON u.id = i.certified_by")
            ),
        )
        .await?;
    let statements: Vec<(String, i64)> = area
        .rows(conn, "SELECT s.status, count(*) FROM statements s JOIN items i ON i.id = s.item_id WHERE {ITEMS} GROUP BY 1 ORDER BY 2 DESC")
        .await?;
    let locked: Vec<(Uuid, Uuid, Option<String>, Option<String>, OffsetDateTime, i64)> = area
        .rows(
            conn,
            &format!(
                "SELECT x.id, x.item_id, x.display_name, x.sha256, x.at, count(*) OVER () FROM {} WHERE {COUNTED} ORDER BY 5 LIMIT 5000",
                LOCK.rows("s.id, s.item_id, u.display_name, s.sha256", "LEFT JOIN users u ON u.id = s.locked_by")
            ),
        )
        .await?;
    let packs: Vec<(Uuid, Option<String>, Option<String>, Option<i64>, bool, OffsetDateTime, i64)> = area
        .rows(
            conn,
            &format!(
                "SELECT x.item_id, x.display_name, x.sha256, x.size, x.size_logged, x.at, count(*) OVER () FROM {} WHERE {COUNTED} ORDER BY 6 LIMIT 5000",
                PACK.rows(&format!("j.item_id, u.display_name, b.sha256, b.size, {} AS size_logged", PACK.logged("size")), "LEFT JOIN users u ON u.id = j.requested_by")
            ),
        )
        .await?;
    s.fact("Items certified", "Item disahkan", "int", certified.first().map_or(0, |r| r.5));
    s.fact("Statements locked", "Pernyataan dikunci", "int", locked.first().map_or(0, |r| r.5));
    s.fact("Evidence packs made", "Pakej bukti dibuat", "int", packs.first().map_or(0, |r| r.6));
    by_department(conn, area, s, ("Certified items", "Item disahkan"), &CERTIFICATE).await?;
    s.list(
        ("Certified items", "Item disahkan"),
        CUT,
        &[
            ("item", "Item ID", "ID item", "item"),
            ("kind", "Kind", "Jenis", "item_kind"),
            ("by", "Certified by", "Disahkan oleh", "text"),
            ("at", "When", "Bila", "datetime"),
            ("sha256", "SHA-256 of the original", "SHA-256 fail asal", "text"),
        ],
        certified.into_iter().map(|c| cells![c.0, c.1, c.3, text(c.4), c.2]).collect(),
    );
    s.table(
        ("Statements by state now", "Pernyataan mengikut status kini"),
        None,
        &[("status", "State", "Status", "statement_status"), ("count", "Statements", "Pernyataan", "int")],
        statements.into_iter().map(|r| cells![r.0, r.1]).collect(),
    );
    s.list(
        ("Locked statements", "Pernyataan dikunci"),
        CUT,
        &[
            ("statement", "Statement ID", "ID pernyataan", "text"),
            ("item", "Item ID", "ID item", "item"),
            ("by", "Locked by", "Dikunci oleh", "text"),
            ("at", "When", "Bila", "datetime"),
            ("sha256", "SHA-256", "SHA-256", "text"),
        ],
        locked.into_iter().map(|l| cells![l.0, l.1, l.2, text(l.4), l.3]).collect(),
    );
    s.list(
        ("Evidence packs", "Pakej bukti"),
        CUT,
        &[
            ("item", "Item ID", "ID item", "item"),
            ("by", "Made by", "Dibuat oleh", "text"),
            ("at", "When", "Bila", "datetime"),
            ("size", "Size", "Saiz", "bytes"),
            ("size_logged", "Size compared with the log", "Saiz dibandingkan dengan log", "bool"),
            ("sha256", "SHA-256", "SHA-256", "text"),
        ],
        packs.into_iter().map(|p| cells![p.0, p.1.filter(|_| area.by_person), text(p.5), p.3, p.4, p.2]).collect(),
    );
    if !area.by_person && !area.totals_only() {
        s.means(
            ("Made by", "Dibuat oleh"),
            ("Only administrators see who made an evidence pack.", "Hanya pentadbir dapat melihat siapa yang membuat pakej bukti."),
        );
    }
    against_log::evidence(conn, area, s).await
}

async fn security(conn: &mut PgConnection, area: &Area, s: &mut Sheet) -> Result<()> {
    const WATCHED: [&str; 13] = [
        "access.",
        "admin_proposal.",
        "sign_in.",
        "break_glass.",
        "grant.",
        "oidc_rule.",
        "user.",
        "mfa.",
        "password.",
        "api_key.",
        "service_account.",
        "settings.",
        "department.",
    ];
    type Row = (i64, String, String, Option<String>, Option<String>, String, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT a.at_ms, {ACTOR}, a.action, a.object_type, a.object_id, a.detail,
                CASE a.object_type WHEN 'user' THEN (SELECT u.display_name FROM users u WHERE u.id::text = a.object_id)
                                   WHEN 'department' THEN (SELECT d.name FROM departments d WHERE d.id::text = a.object_id) END
         FROM audit_log a
         WHERE a.chain = $1 AND a.at_ms >= $2 AND a.at_ms < $3 AND EXISTS (SELECT 1 FROM unnest($4::text[]) p WHERE starts_with(a.action, p)) ORDER BY a.seq DESC LIMIT 5000"
    )))
    .bind(chain_id(area.department))
    .bind(area.from.unix_timestamp() * 1000)
    .bind(area.to.unix_timestamp() * 1000)
    .bind(WATCHED.map(str::to_owned).to_vec())
    .fetch_all(&mut *conn)
    .await?;
    let totals: Vec<(String, i64)> = sqlx::query_as(
        // One entry can stand for many sign-ins that were only counted.
        "SELECT a.action, sum(CASE WHEN a.action = 'sign_in.failures_counted' THEN (a.detail::jsonb->>'count')::bigint ELSE 1 END)::bigint FROM audit_log a
         WHERE a.chain = $1 AND a.at_ms >= $2 AND a.at_ms < $3 AND EXISTS (SELECT 1 FROM unnest($4::text[]) p WHERE starts_with(a.action, p)) GROUP BY 1 ORDER BY 1",
    )
    .bind(chain_id(area.department))
    .bind(area.from.unix_timestamp() * 1000)
    .bind(area.to.unix_timestamp() * 1000)
    .bind(WATCHED.map(str::to_owned).to_vec())
    .fetch_all(&mut *conn)
    .await?;
    let count = |p: &str| totals.iter().filter(|r| r.0.starts_with(p)).map(|r| r.1).sum::<i64>();
    let failed = count("sign_in.failed") + count("sign_in.code_failed") + count("sign_in.failures_counted");
    s.fact("Failed sign-ins", "Log masuk gagal", "int", failed);
    s.fact("Emergency access opened", "Akses kecemasan dibuka", "int", count("break_glass.opened"));
    s.fact("Changes to access", "Perubahan akses", "int", count("grant."));
    s.table(
        ("By kind of event", "Mengikut jenis peristiwa"),
        None,
        &[("action", "Event", "Peristiwa", "action"), ("count", "Count", "Bilangan", "int")],
        totals.iter().map(|r| cells![r.0, r.1]).collect(),
    );
    let coded = s.coded;
    s.list(
        ("Events, newest first", "Peristiwa, terbaharu dahulu"),
        Some(("At most 5000. The audit log holds every entry.", "Paling banyak 5000. Log audit menyimpan setiap catatan.")),
        &[
            ("at", "When", "Bila", "datetime"),
            ("who", "Who", "Siapa", "actor"),
            ("action", "Event", "Peristiwa", "action"),
            ("object", "About", "Mengenai", "object"),
            ("object_id", "ID", "ID", "text"),
            ("detail", "Detail", "Butiran", "detail"),
        ],
        rows.iter().map(|r| cells![ms_to_text(r.0), r.1, r.2, r.6.as_ref().filter(|_| !coded).or(r.3.as_ref()), r.4, r.5]).collect(),
    );
    s.means(
        ("Failed sign-ins", "Log masuk gagal"),
        (
            "Wrong passwords and wrong codes. They appear in the log of the whole system only.",
            "Kata laluan dan kod yang salah. Ia muncul dalam log seluruh sistem sahaja.",
        ),
    );
    Ok(())
}
