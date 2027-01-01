//! Whose turn it is. A lane is what waits for one person or one batch. This looks at the lanes and at the first job of each,
//! never at all jobs, so that a claim costs the same however many wait. See CONTRACT section 40, "Who is next".

use crate::error::Result;
use crate::state::AppState;
use crate::util::start_of_today;
use sqlx::{FromRow, PgConnection};
use std::time::Duration;
use uuid::Uuid;

/// What a person asked for.
pub const ASKED: i16 = 0;
pub const URGENT: i16 = 1;
/// What Echoes starts by itself.
pub const ITSELF: i16 = 2;
pub const BATCH: i16 = 3;
pub const AUTO_PICTURES: i16 = 4;
/// A lane that is not served for this long moves up one step.
const STEP_SECONDS: f64 = 600.0;
/// While the provider refuses for longer than this, batches wait.
const PROVIDER_PAUSE: Duration = Duration::from_secs(60);

#[derive(FromRow)]
pub struct Lane {
    pub class: i16,
    batch_pictures: bool,
    /// The nil UUID stands for the platform.
    pub department: Uuid,
    pub lane: Uuid,
    pub destination: String,
    local: bool,
    /// The kind of the job that has been ready longest.
    pub kind: String,
    /// Seconds for which it could have been served and was not.
    pub waited: f64,
    /// Seconds since its department was served, whatever the class. None when it never was.
    department_served: Option<f64>,
    served: Option<f64>,
}
impl Lane {
    pub fn is_batch(&self) -> bool {
        matches!(self.class, URGENT | BATCH) || self.batch_pictures
    }
    fn step(&self) -> i64 {
        (self.class as i64 - (self.waited / STEP_SECONDS) as i64).max(0)
    }
}

/// The lanes that can be served now, the next one first.
pub async fn lanes(conn: &mut PgConnection, state: &AppState, kinds: &[String]) -> Result<Vec<Lane>> {
    let mut lanes: Vec<Lane> = sqlx::query_as(
        "WITH RECURSIVE l AS (
           (SELECT class, department_or_nil AS department, lane,coalesce(endpoint->>'url','') AS destination FROM jobs WHERE status = 'queued' ORDER BY 1, 2, 3, 4 LIMIT 1)
           UNION ALL
           SELECT n.* FROM l CROSS JOIN LATERAL (
             SELECT class, department_or_nil, lane,coalesce(endpoint->>'url','') FROM jobs
             WHERE status = 'queued' AND (class, department_or_nil, lane,coalesce(endpoint->>'url','')) > (l.class, l.department, l.lane,l.destination) ORDER BY 1, 2, 3, 4 LIMIT 1) n)
         SELECT l.class, l.department, l.lane,l.destination, h.kind, h.local,
                (l.class = $2 AND EXISTS (SELECT FROM batches WHERE id=l.lane)) AS batch_pictures, greatest(extract(epoch FROM now() - greatest(h.run_after, s.started_at))::float8, 0) AS waited,
                extract(epoch FROM now() - d.started_at)::float8 AS department_served, extract(epoch FROM now() - s.started_at)::float8 AS served
         FROM l CROSS JOIN LATERAL (
           SELECT k.kind, j.run_after, j.local FROM unnest($1::text[]) k (kind) CROSS JOIN LATERAL (
             SELECT run_after, coalesce((endpoint->>'local')::boolean, false) AS local FROM jobs WHERE status = 'queued' AND class = l.class AND department_or_nil = l.department
               AND lane = l.lane AND coalesce(endpoint->>'url','')=l.destination AND kind = k.kind AND run_after <= now() ORDER BY run_after LIMIT 1) j ORDER BY j.run_after LIMIT 1) h
         LEFT JOIN LATERAL (SELECT started_at FROM jobs WHERE class = l.class AND department_or_nil = l.department
               AND lane = l.lane AND started_at IS NOT NULL ORDER BY started_at DESC LIMIT 1) s ON true
         LEFT JOIN LATERAL (SELECT started_at FROM jobs WHERE department_or_nil = l.department
               AND started_at IS NOT NULL ORDER BY started_at DESC LIMIT 1) d ON true",
    )
    .bind(kinds)
    .bind(AUTO_PICTURES)
    .fetch_all(&mut *conn)
    .await?;
    if lanes.iter().any(Lane::is_batch) {
        let paid: Vec<_> = lanes.iter().filter(|l| l.is_batch() && !l.local).map(|l| l.department).collect();
        let capped = at_their_limit(conn, &paid).await?;
        lanes
            .retain(|l| !l.is_batch() || (provider_pause(state, &l.destination).is_none() && (l.local || !capped.contains(&l.department))));
    }
    // Longest ago first; never served is longer than any time.
    let ago = |served: Option<f64>| served.unwrap_or(f64::INFINITY);
    lanes.sort_by(|a, b| {
        a.step()
            .cmp(&b.step())
            .then(ago(b.department_served).total_cmp(&ago(a.department_served)))
            .then(ago(b.served).total_cmp(&ago(a.served)))
            .then(b.waited.total_cmp(&a.waited))
    });
    Ok(lanes)
}

/// Those of these departments that have reached their cost limit of today. The same rule as in the policy gate.
pub async fn at_their_limit(conn: &mut PgConnection, departments: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM departments d WHERE id = ANY($1) AND (settings->>'daily_cost_cap_usd')::float8 <=
           (SELECT coalesce(sum(cost_usd), 0) FROM model_call_log m WHERE m.department_id = d.id AND m.created_at >= $2)",
    )
    .bind(departments)
    .bind(start_of_today())
    .fetch_all(conn)
    .await?)
}

/// Whether the provider refuses for so long that batches wait.
pub fn provider_pause(state: &AppState, url: &str) -> Option<Duration> {
    let pause = if url.is_empty() { state.places.paused() } else { state.endpoint_places(url).paused() };
    (pause > PROVIDER_PAUSE).then_some(pause)
}
