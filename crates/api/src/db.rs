//! Database access. Every request runs in one transaction whose row-level security context names the
//! departments it may touch. Audit entries, live events and file deletions are collected on the
//! transaction and take effect only when it commits.

use crate::audit::{self, Entry};
use crate::error::Result;
use crate::record;
use crate::state::AppState;
use anyhow::{Context, bail};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};
use std::ops::{Deref, DerefMut};
use std::str::FromStr;
use std::time::Duration;
use uuid::Uuid;

/// Which rows a transaction can see.
pub enum Scope {
    Departments(Vec<Uuid>),
    /// The named departments, and rows that belong to the platform itself.
    WithPlatform(Vec<Uuid>),
    /// Everything. Only for the job queue, background work and platform-wide counts.
    System,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiveEvent {
    Job {
        id: Uuid,
    },
    /// `by` is the person who changed something on the item, so that their own page need not load it again.
    Item {
        id: Uuid,
        by: Option<Uuid>,
    },
    Statement {
        id: Uuid,
    },
    Alert {
        id: Uuid,
        department_id: Option<Uuid>,
    },
}

pub struct Tx {
    inner: Transaction<'static, Postgres>,
    state: AppState,
    actor: String,
    key_id: Option<Uuid>,
    /// Departments the caller sees only through break-glass; their entries say so.
    break_glass: Vec<Uuid>,
    request_id: Option<String>,
    audits: Vec<Entry>,
    events: Vec<LiveEvent>,
    unlink: Vec<Uuid>,
    mail: bool,
    /// Items that this transaction changes. See `records`.
    pub watched: Vec<crate::records::Watched>,
}

impl Deref for Tx {
    type Target = PgConnection;
    fn deref(&self) -> &PgConnection {
        &self.inner
    }
}
impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut PgConnection {
        &mut self.inner
    }
}

async fn set_scope(conn: &mut PgConnection, departments: &str, platform: bool) -> Result<()> {
    sqlx::query("SELECT set_config('app.departments', $1, true), set_config('app.platform', $2, true)")
        .bind(departments)
        .bind(if platform { "on" } else { "" })
        .execute(conn)
        .await?;
    Ok(())
}

/// Reads who has access where, for this one person, whichever departments the transaction works for. Ends when it is dropped.
/// The rows of anybody else stay as they were: closed, unless their department is open.
pub async fn as_person(conn: &mut PgConnection, person: Uuid) -> Result<Transaction<'_, Postgres>> {
    let mut inner = conn.begin().await?;
    sqlx::query("SELECT set_config('app.person', $1, true)").bind(person.to_string()).execute(&mut *inner).await?;
    Ok(inner)
}
/// The platform's way to the tables that say who has access: all departments, for reading. Ends when it is dropped. Only for
/// questions about people that no single department can answer, never for something that is shown as it is.
pub async fn whole_access(conn: &mut PgConnection) -> Result<Transaction<'_, Postgres>> {
    let mut inner = conn.begin().await?;
    sqlx::query(WHOLE_ACCESS).execute(&mut *inner).await?;
    Ok(inner)
}
const WHOLE_ACCESS: &str = "SELECT set_config('app.access', 'whole', true)";

fn join(ids: &[Uuid]) -> String {
    ids.iter().map(Uuid::to_string).collect::<Vec<_>>().join(",")
}

impl Tx {
    pub async fn begin(state: &AppState, scope: Scope, actor: impl Into<String>) -> Result<Self> {
        let mut inner = state.db.begin().await?;
        match scope {
            Scope::Departments(ids) => set_scope(&mut inner, &join(&ids), false).await?,
            Scope::WithPlatform(ids) => set_scope(&mut inner, &join(&ids), true).await?,
            Scope::System => {
                let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM departments").fetch_all(&mut *inner).await?;
                set_scope(&mut inner, &join(&ids), true).await?;
            }
        }
        Ok(Self {
            inner,
            state: state.clone(),
            actor: actor.into(),
            key_id: None,
            break_glass: vec![],
            request_id: None,
            audits: vec![],
            events: vec![],
            unlink: vec![],
            mail: false,
            watched: vec![],
        })
    }
    pub async fn system(state: &AppState) -> Result<Self> {
        Self::begin(state, Scope::System, "system").await
    }
    pub fn with_request(mut self, request_id: &str, key_id: Option<Uuid>, break_glass: Vec<Uuid>) -> Self {
        self.break_glass = break_glass;
        self.request_id = Some(request_id.to_owned());
        self.key_id = key_id;
        self
    }

    /// Records an audit entry. `department` picks the chain; None is the platform chain.
    /// Never put content, titles or file names in `detail`.
    pub fn audit(
        &mut self,
        department: Option<Uuid>,
        action: &'static str,
        object: (&'static str, impl ToString),
        mut detail: serde_json::Value,
    ) {
        if let (Some(key), Some(map)) = (self.key_id, detail.as_object_mut()) {
            map.insert("key_id".into(), key.to_string().into());
        }
        if department.is_some_and(|d| self.break_glass.contains(&d))
            && let Some(map) = detail.as_object_mut()
        {
            map.insert("break_glass".into(), true.into());
        }
        self.audits.push(Entry {
            department,
            actor: self.actor.clone(),
            action: action.to_owned(),
            object_type: Some(object.0.to_owned()),
            object_id: Some(object.1.to_string()),
            detail,
            request_id: self.request_id.clone(),
        });
    }
    /// The same way for changes, until the end of the transaction. After the caller's right to them has been checked.
    pub async fn manage_access(&mut self) -> Result<()> {
        sqlx::query(WHOLE_ACCESS).execute(&mut *self.inner).await?;
        Ok(())
    }
    pub fn state(&self) -> AppState {
        self.state.clone()
    }
    /// Adds marks of records to the last entry about an item, or makes an entry for them. See `records`.
    pub fn record(&mut self, department: Uuid, item: Uuid, changed: serde_json::Map<String, serde_json::Value>) {
        let id = Some(item.to_string());
        let about = |e: &Entry| e.object_type.as_deref() == Some("item") && e.object_id == id && e.department == Some(department);
        if !self.audits.iter().any(about) {
            self.audit(Some(department), "item.changed", ("item", item), serde_json::json!({}));
        }
        if let Some(entry) = self.audits.iter_mut().rfind(|e| about(e)) {
            match entry.detail[record::FIELD]["marks"].as_object_mut() {
                Some(marks) => marks.extend(changed),
                None => entry.detail[record::FIELD] = record::entry(changed),
            }
        }
    }
    pub fn emit(&mut self, event: LiveEvent) {
        if !self.events.contains(&event) {
            self.events.push(event);
        }
    }
    pub fn wake_mail(&mut self) {
        self.mail = true;
    }
    /// Removes the file of a blob once the transaction has committed.
    pub fn unlink_after_commit(&mut self, blob: Uuid) {
        self.unlink.push(blob);
    }

    /// Signs the head of a chain. A department's new checkpoint is repeated in the platform chain, so that nobody
    /// can shorten the department's chain without breaking the platform's.
    pub async fn checkpoint(&mut self, department: Option<Uuid>) -> Result<Option<audit::Checkpoint>> {
        let state = self.state.clone();
        let Some((point, new)) = audit::checkpoint(&mut self.inner, &state.signing, department).await? else {
            return Ok(None);
        };
        if let Some(d) = department.filter(|_| new) {
            let mut detail = serde_json::json!({"number": point.number, "seq": point.seq, "entry_hash": point.entry_hash, "checkpoint_hash": point.hash()});
            // Only the server's own work sees the platform's chain here.
            if let Some(platform) = audit::mark(&mut self.inner, audit::chain_id(None)).await? {
                detail[audit::PLATFORM_POINTS] = platform.checkpoints.into();
                let last = audit::last_checkpoint(&mut self.inner, audit::chain_id(None)).await?;
                if let Some(last) = last.filter(|l| l.number == Some(platform.checkpoints)) {
                    detail[audit::PLATFORM_HASH] = last.hash().into();
                }
            }
            self.audit(None, audit::ANCHOR, ("department", d), detail);
        }
        Ok(Some(point))
    }

    pub async fn commit(mut self) -> Result<()> {
        // While the item is still held and its department still visible.
        crate::records::settle(&mut self).await?;
        // Chains are locked last and in a fixed order, so two requests cannot wait for each other. The platform's comes
        // after the departments', because a checkpoint holds a department's chain before this point.
        self.audits.sort_by_key(|e| (e.department.is_none(), e.department));
        let mut current = None;
        for entry in std::mem::take(&mut self.audits) {
            if current != Some(entry.department) {
                current = Some(entry.department);
                let departments = entry.department.map(|d| d.to_string()).unwrap_or_default();
                set_scope(&mut self.inner, &departments, entry.department.is_none()).await?;
            }
            audit::append(&mut self.inner, &entry).await?;
        }
        self.inner.commit().await?;
        if !self.unlink.is_empty()
            && let Err(e) = crate::blob::remove_files(&self.state, &self.unlink).await
        {
            tracing::warn!(cause = ?e.source, "files will be removed later");
        }
        if self.mail {
            self.state.mail_wake.notify_one();
        }
        for event in self.events {
            let _ = self.state.events.send(event);
        }
        Ok(())
    }
}

static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Applies migrations as the owner role, then closes that connection.
pub async fn migrate(owner_url: &str) -> anyhow::Result<()> {
    let options = PgConnectOptions::from_str(owner_url).context("DATABASE_OWNER_URL is not valid")?;
    let mut conn = PgConnection::connect_with(&options).await.context("cannot connect as the owner role")?;
    MIGRATIONS.run(&mut conn).await.context("migrations failed")?;
    conn.close().await?;
    Ok(())
}

/// The database must have exactly the migrations this program was built with. The API itself cannot apply them.
pub async fn require_current(pool: &PgPool) -> anyhow::Result<()> {
    const HOW: &str = "Run \"echoes-api migrate\" with DATABASE_OWNER_URL set, or give the API that variable";
    let applied: Vec<(i64, bool, Vec<u8>)> = sqlx::query_as("SELECT version, success, checksum FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .with_context(|| format!("the database is not set up for this version. {HOW}"))?;
    for m in MIGRATIONS.iter() {
        if !applied.iter().any(|(v, done, sum)| *v == m.version && *done && sum[..] == m.checksum[..]) {
            bail!("the database lacks change {} ({}). {HOW}", m.version, m.description);
        }
    }
    if let Some((newer, ..)) = applied.iter().find(|(v, ..)| !MIGRATIONS.iter().any(|m| m.version == *v)) {
        bail!("the database has change {newer}, which this version of Echoes does not know. Install the newer version");
    }
    Ok(())
}

pub async fn connect(url: &str) -> anyhow::Result<PgPool> {
    let options = PgConnectOptions::from_str(url)
        .context("DATABASE_URL is not valid")?
        .application_name("echoes-api")
        // Every query here is short. Compiling one costs far more than it saves, up to a second when PostgreSQL guesses too high.
        .options([("jit", "off"), ("statement_timeout", "60000"), ("idle_in_transaction_session_timeout", "60000")]);
    let pool = PgPoolOptions::new()
        .max_connections(24)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .context("cannot connect to the database")?;
    refuse_unsafe_role(&pool).await?;
    Ok(pool)
}

/// The API must not run with a role that row-level security does not bind.
async fn refuse_unsafe_role(pool: &PgPool) -> anyhow::Result<()> {
    let (superuser, bypass, owns, member): (bool, bool, i64, bool) = sqlx::query_as(
        "SELECT r.rolsuper, r.rolbypassrls,
                (SELECT count(*) FROM pg_class c WHERE c.relowner = r.oid AND c.relkind = 'r'),
                EXISTS (SELECT 1 FROM pg_auth_members m JOIN pg_roles g ON g.oid = m.roleid
                        WHERE m.member = r.oid AND (g.rolsuper OR g.rolbypassrls OR g.rolname = 'echoes_owner'))
         FROM pg_roles r WHERE r.rolname = current_user",
    )
    .fetch_one(pool)
    .await?;
    if superuser || bypass || owns > 0 || member {
        bail!("DATABASE_URL uses a role that can bypass row-level security. Use echoes_app.");
    }
    // A table without a policy for this role is shut to everybody. That would be noticed only where somebody misses something.
    let faulty: Vec<(String, bool)> = sqlx::query_as(
        "SELECT name, forced FROM (SELECT c.relname::text AS name, c.relrowsecurity AND c.relforcerowsecurity AS forced,
                EXISTS (SELECT 1 FROM pg_policy p JOIN pg_roles r ON r.rolname = current_user
                        WHERE p.polrelid = c.oid AND p.polpermissive AND (0 = ANY(p.polroles) OR r.oid = ANY(p.polroles))) AS has_policy,
                EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'department_id' AND NOT a.attisdropped) AS of_departments
           FROM pg_class c WHERE c.relkind IN ('r', 'p') AND c.relnamespace = 'public'::regnamespace) t
         WHERE (of_departments OR forced) AND NOT (forced AND has_policy) ORDER BY name",
    )
    .fetch_all(pool)
    .await?;
    if !faulty.is_empty() {
        let each = faulty.iter().map(|(name, forced)| format!("{name} ({})", if *forced { "no policy" } else { "not enabled and forced" }));
        bail!("tables with data of departments are not protected by row-level security: {}", each.collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// Keep the filter, title and candidate lines at the same instant. Audit separately,
/// so concurrent audit writers need no retries at repeatable read.
pub async fn search_snapshot(state: &AppState, departments: &[Uuid]) -> Result<Transaction<'static, Postgres>> {
    let mut tx = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY").execute(&mut *tx).await?;
    set_scope(&mut tx, &join(departments), false).await?;
    Ok(tx)
}
