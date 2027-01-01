//! Request counters kept in memory, and the Prometheus text page on the internal port.

use crate::audit::chain_id;
use crate::db::Tx;
use crate::error::{AppError, Result};
use crate::measures::health;
use crate::state::AppState;
use axum::http::StatusCode;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

const BUCKETS: [f64; 8] = [0.01, 0.05, 0.1, 0.25, 1.0, 5.0, 30.0, 300.0];

#[derive(Default, Clone)]
struct Series {
    count: u64,
    seconds: f64,
    buckets: [u64; 8],
}
#[derive(Default)]
pub struct Metrics(Mutex<BTreeMap<(String, String, u16), Series>>);

impl Metrics {
    pub fn request(&self, method: &str, route: &str, status: u16, took: Duration) {
        let Ok(mut map) = self.0.lock() else { return };
        let s = map.entry((method.into(), route.into(), status)).or_default();
        let t = took.as_secs_f64();
        s.count += 1;
        s.seconds += t;
        for (i, limit) in BUCKETS.iter().enumerate() {
            s.buckets[i] += (t <= *limit) as u64;
        }
    }
    fn write(&self, out: &mut String) {
        let Ok(map) = self.0.lock() else { return };
        let name = "echoes_http_request_seconds";
        header(out, name, "histogram", "Time to answer requests.");
        for ((method, route, status), s) in map.iter() {
            let labels = format!("method=\"{method}\",route=\"{route}\",status=\"{status}\"");
            for (i, limit) in BUCKETS.iter().enumerate() {
                let _ = writeln!(out, "{name}_bucket{{{labels},le=\"{limit}\"}} {}", s.buckets[i]);
            }
            let _ = writeln!(out, "{name}_bucket{{{labels},le=\"+Inf\"}} {}", s.count);
            let _ = writeln!(out, "{name}_sum{{{labels}}} {}", s.seconds);
            let _ = writeln!(out, "{name}_count{{{labels}}} {}", s.count);
        }
    }
}

fn header(out: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} {kind}");
}
fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " ")
}

#[derive(sqlx::FromRow)]
struct Calls {
    model: String,
    purpose: String,
    status: String,
    calls: i64,
    input: i64,
    output: i64,
    cost: f64,
}

pub async fn page(state: &AppState) -> Result<String> {
    let mut out = String::new();
    state.metrics.write(&mut out);
    let mut tx = Tx::system(state).await?;

    header(&mut out, "echoes_jobs", "gauge", "Jobs by kind and status.");
    let jobs: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT kind, status, count(*) FROM jobs GROUP BY 1, 2 ORDER BY 1, 2").fetch_all(&mut *tx).await?;
    for (kind, status, n) in jobs {
        let _ = writeln!(out, "echoes_jobs{{kind=\"{kind}\",status=\"{status}\"}} {n}");
    }
    let (_, age) = health::queue(&mut tx, state).await?;
    header(
        &mut out,
        "echoes_queue_oldest_seconds",
        "gauge",
        "Longest time for which a person or a batch with waiting work was not served.",
    );
    let _ = writeln!(out, "echoes_queue_oldest_seconds {}", age.unwrap_or(0.0));

    let calls: Vec<Calls> = sqlx::query_as(
        "SELECT model, purpose, status, count(*) AS calls, coalesce(sum(input_tokens), 0)::bigint AS input,
                coalesce(sum(output_tokens), 0)::bigint AS output, coalesce(sum(cost_usd), 0) AS cost
         -- A counter must not fall, so calls that are under way are left out until they have an outcome or never will.
         FROM model_call_log WHERE status <> 'sent' OR created_at < now() - interval '10 minutes' GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
    )
    .fetch_all(&mut *tx)
    .await?;
    let series: [(&str, &str, fn(&Calls) -> f64); 4] = [
        ("echoes_model_calls_total", "Model calls by outcome.", |c| c.calls as f64),
        ("echoes_model_input_tokens_total", "Tokens sent to models.", |c| c.input as f64),
        ("echoes_model_output_tokens_total", "Tokens returned by models.", |c| c.output as f64),
        ("echoes_model_cost_usd_total", "Estimated cost of model calls.", |c| c.cost),
    ];
    for (name, help, value) in series {
        header(&mut out, name, "counter", help);
        for c in &calls {
            let (model, purpose, status) = (escape(&c.model), &c.purpose, &c.status);
            let _ = writeln!(out, "{name}{{model=\"{model}\",purpose=\"{purpose}\",outcome=\"{status}\"}} {}", value(c));
        }
    }

    let pii = crate::broker::masks::health(state).await;
    let _ = writeln!(out, "echoes_pii_up {}", u8::from(pii.is_some()));
    if let Some(h) = pii {
        let _ = writeln!(out, "echoes_pii_queue {}\nechoes_pii_last_seconds {}", h.queue, h.seconds);
    }
    header(&mut out, "echoes_worker_last_seen_seconds", "gauge", "Seconds since each worker was last heard from.");
    // One from a time that has not come yet was written by a wrong clock and says nothing about now.
    let workers: Vec<(String, f64)> = sqlx::query_as(
        "SELECT worker_id, greatest(extract(epoch FROM now() - last_seen)::float8, 0) FROM worker_heartbeats
         WHERE last_seen > now() - interval '1 day' AND last_seen <= now() + interval '5 minutes' ORDER BY 1",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (id, seconds) in workers {
        let _ = writeln!(out, "echoes_worker_last_seen_seconds{{worker=\"{}\"}} {seconds}", escape(&id));
    }

    let chains = health::chains(&mut tx).await?;
    drop(tx);
    header(
        &mut out,
        "echoes_audit_chain_valid",
        "gauge",
        "1 when the chain verified at its last check, else 0. Absent before the first check.",
    );
    for c in &chains {
        if let Some(valid) = c.valid {
            let _ = writeln!(out, "echoes_audit_chain_valid{{chain=\"{}\"}} {}", chain_id(c.department), valid as u8);
        }
    }
    header(&mut out, "echoes_audit_chain_overdue", "gauge", "1 when the chain was not checked for over two hours, or never, else 0.");
    for c in &chains {
        let _ = writeln!(out, "echoes_audit_chain_overdue{{chain=\"{}\"}} {}", chain_id(c.department), c.overdue as u8);
    }

    header(&mut out, "echoes_db_connections", "gauge", "Database connections of the API.");
    let _ = writeln!(out, "echoes_db_connections{{state=\"idle\"}} {}", state.db.num_idle());
    let _ = writeln!(out, "echoes_db_connections{{state=\"open\"}} {}", state.db.size());
    if let Some((free, total)) = disk_space(state) {
        header(&mut out, "echoes_storage_bytes", "gauge", "Space on the volume that holds the files.");
        let _ = writeln!(out, "echoes_storage_bytes{{state=\"free\"}} {free}\nechoes_storage_bytes{{state=\"total\"}} {total}");
    }
    Ok(out)
}

/// Refuses a new file of this size while there is still room for the database, running jobs and exports.
pub fn require_space(state: &AppState, size: u64) -> Result<()> {
    const LEAST: u64 = 2 * 1024 * 1024 * 1024;
    let Some((free, total)) = disk_space(state) else { return Ok(()) };
    if free.saturating_sub(size) >= LEAST.max(total / 20) {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "storage_full",
        "The server is almost out of space, so it takes no new files. Tell your administrator.",
    ))
}

const TIGHT: u64 = 512 * 1024 * 1024;
/// Whether files can be stored: a small one was written and removed a moment ago, and there is room to work. Long before the
/// room is gone, new uploads are refused (`require_space`) and an alert is open; what is stored can still be read then, so
/// that alone does not take Echoes off the air. Once it was too tight there has to be twice as much before it is fine again,
/// so that it does not go back and forth.
pub async fn storage_ready(state: &AppState) -> bool {
    let room = match disk_space(state) {
        None => false,
        Some((free, _)) => {
            let need = if state.tight.load(Ordering::Relaxed) { 2 * TIGHT } else { TIGHT };
            state.tight.store(free < need, Ordering::Relaxed);
            free >= need
        }
    };
    state.blobs.writable().await && room
}

/// Free and total bytes of the data volume.
pub fn disk_space(state: &AppState) -> Option<(u64, u64)> {
    if let Some(pretended) = state.cfg.test_disk_space.lock().ok().and_then(|p| *p) {
        return Some(pretended);
    }
    let path = std::ffi::CString::new(state.blobs.root().to_str()?).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: path is a valid C string and statvfs fills the struct when it returns 0.
    let stat = unsafe {
        if libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return None;
        }
        stat.assume_init()
    };
    Some((stat.f_bavail * stat.f_frsize, stat.f_blocks * stat.f_frsize))
}
