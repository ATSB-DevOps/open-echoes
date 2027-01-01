//! Shared state of the API process.

use crate::blob::BlobStore;
use crate::broker::places::Places;
use crate::config::Config;
use crate::crypto::{MasterKey, SigningKey, place};
use crate::db::LiveEvent;
use crate::limits::Limits;
use crate::metrics::Metrics;
use anyhow::{Context, bail};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, broadcast, mpsc};
use uuid::Uuid;

pub struct SystemEvent {
    pub level: &'static str,
    pub component: &'static str,
    pub event: &'static str,
    pub ids: Value,
    pub message: String,
}

pub struct Inner {
    pub cfg: Config,
    pub db: PgPool,
    pub master: MasterKey,
    pub signing: SigningKey,
    pub blobs: BlobStore,
    /// For the model provider and OIDC. Honours the system proxy, never follows redirects.
    pub http: reqwest::Client,
    pub events: broadcast::Sender<LiveEvent>,
    pub metrics: Metrics,
    /// The disk was too full at the last look (metrics::storage_ready).
    pub tight: std::sync::atomic::AtomicBool,
    pub limits: Limits,
    /// Machines that pass on visitors' addresses without being trusted to.
    pub forwarded: Mutex<crate::forwarded::Notices>,
    /// (who, item part) to the last time a view was audited.
    pub viewed: Mutex<HashMap<(Uuid, String), Instant>>,
    /// Password hashing is memory-hard on purpose, so only a few run at once.
    pub hashing: Semaphore,
    /// Calls to Google at the same time, for all workers together.
    pub places: Places,
    endpoints: Mutex<HashMap<String, Arc<Places>>>,
    pub oidc: crate::auth::oidc::Known,
    pub mail_wake: tokio::sync::Notify,
    pub join_wake: tokio::sync::Notify,
    /// Open event streams of each person.
    pub streams: Mutex<HashMap<Uuid, usize>>,
    pub started: Instant,
    system: mpsc::UnboundedSender<SystemEvent>,
}

#[derive(Clone)]
pub struct AppState(Arc<Inner>);
impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn endpoint_places(&self, url: &str) -> Arc<Places> {
        self.endpoints.lock().unwrap().entry(url.to_owned()).or_insert_with(|| Arc::new(Places::new(self.cfg.google_parallel))).clone()
    }
    pub async fn new(cfg: Config) -> anyhow::Result<Self> {
        // Every TLS client in the process uses ring; a second call finds it installed.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        if let Some(url) = &cfg.database_owner_url {
            crate::db::migrate(url).await?;
        }
        let db = crate::db::connect(&cfg.database_url).await?;
        crate::db::require_current(&db).await?;
        let master = MasterKey::new(cfg.master_key);
        let signing = load_signing_key(&db, &master).await?;
        let blobs = BlobStore::open(&cfg.data_dir).await.map_err(|e| anyhow::anyhow!("ECHOES_DATA_DIR: {:?}", e.source))?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Echoes")
            .build()?;
        let (system, receiver) = mpsc::unbounded_channel();
        let places = Places::new(cfg.google_parallel);
        let state = Self(Arc::new(Inner {
            cfg,
            db: db.clone(),
            master,
            signing,
            blobs,
            http,
            events: broadcast::channel(1024).0,
            metrics: Metrics::default(),
            tight: Default::default(),
            limits: Limits::default(),
            forwarded: Mutex::default(),
            viewed: Mutex::new(HashMap::new()),
            hashing: Semaphore::new(4),
            places,
            endpoints: Default::default(),
            oidc: Default::default(),
            mail_wake: tokio::sync::Notify::new(),
            join_wake: tokio::sync::Notify::new(),
            streams: Mutex::default(),
            started: Instant::now(),
            system,
        }));
        tokio::spawn(write_system_events(db, receiver));
        Ok(state)
    }

    /// Writes to the operational log. `message` must not contain content.
    pub fn system_event(&self, level: &'static str, component: &'static str, event: &'static str, ids: Value, message: impl Into<String>) {
        let message = message.into();
        match level {
            "error" => tracing::error!(component, event, %ids, "{message}"),
            "warn" => tracing::warn!(component, event, %ids, "{message}"),
            _ => tracing::info!(component, event, %ids, "{message}"),
        }
        let _ = self.system.send(SystemEvent { level, component, event, ids, message });
    }

    pub fn forget_views(&self, who: Uuid) {
        if let Ok(mut seen) = self.viewed.lock() {
            seen.retain(|(w, _), _| *w != who);
        }
    }
    /// True when this view has not been audited in the last five minutes.
    pub fn first_view(&self, who: Uuid, part: String) -> bool {
        let Ok(mut seen) = self.viewed.lock() else {
            return true;
        };
        if seen.len() > 50_000 {
            seen.retain(|_, t| t.elapsed() < Duration::from_secs(300));
            // Auditing a view twice is better than holding on to more.
            if seen.len() > 50_000 {
                seen.clear();
            }
        }
        match seen.get(&(who, part.clone())) {
            Some(t) if t.elapsed() < Duration::from_secs(300) => false,
            _ => {
                seen.insert((who, part), Instant::now());
                true
            }
        }
    }
}

async fn write_system_events(db: PgPool, mut receiver: mpsc::UnboundedReceiver<SystemEvent>) {
    while let Some(e) = receiver.recv().await {
        let result = sqlx::query("INSERT INTO system_events (id, level, component, event, ids, message) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(Uuid::new_v4())
            .bind(e.level)
            .bind(e.component)
            .bind(e.event)
            .bind(e.ids)
            .bind(e.message.chars().take(500).collect::<String>())
            .execute(&db)
            .await;
        if let Err(error) = result {
            tracing::error!(%error, "could not store a system event");
        }
    }
}

/// Checkpoints are under row-level security, so every department has to be named to see them.
async fn signed_before(db: &PgPool) -> anyhow::Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT set_config('app.platform', 'on', true), set_config('app.departments', coalesce((SELECT string_agg(id::text, ',') FROM departments), ''), true)")
        .execute(&mut *tx)
        .await?;
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM audit_checkpoints)").fetch_one(&mut *tx).await?)
}

/// Opens the installation's signing key, or makes one on first start. A wrong master key fails here.
async fn load_signing_key(db: &PgPool, master: &MasterKey) -> anyhow::Result<SigningKey> {
    let spot = || place("settings", "sealed", "signing_key", None);
    let plain = |e: crate::error::AppError| e.source.unwrap_or_else(|| anyhow::anyhow!(e.message));
    let read = || async {
        sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT sealed FROM settings WHERE key = 'signing_key'").fetch_optional(db).await
    };
    if let Some(sealed) = read().await?.flatten() {
        let Ok(bytes) = master.platform.open(spot(), &sealed) else {
            let mut conn = db.acquire().await?;
            bail!("ECHOES_MASTER_KEY is not the key of this database{}", crate::master_key::hint(&mut conn, master).await);
        };
        return SigningKey::from_pkcs8(&bytes).map_err(plain);
    }
    if signed_before(db).await? {
        bail!(
            "the signing key is missing from the database, although audit logs here were signed with it. A new key would hide that. Restore the row 'signing_key' of the table settings from a backup"
        );
    }
    let (key, bytes) = SigningKey::generate().map_err(plain)?;
    let inserted = sqlx::query("INSERT INTO settings (key, sealed, value) VALUES ('signing_key', $1, $2) ON CONFLICT DO NOTHING")
        .bind(master.platform.seal(spot(), &bytes).map_err(plain)?)
        .bind(json!({"public_key": key.public_key(), "fingerprint": key.fingerprint()}))
        .execute(db)
        .await?;
    if inserted.rows_affected() == 1 {
        return Ok(key);
    }
    let sealed = read().await?.flatten().context("signing key is missing")?;
    SigningKey::from_pkcs8(&master.platform.open(spot(), &sealed).map_err(plain)?).map_err(plain)
}
