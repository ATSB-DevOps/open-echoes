//! Settings a platform or department admin can change.

use crate::authz::Classification;
use crate::crypto::place;
use crate::error::{AppError, Result};
use crate::state::AppState;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct DepartmentSettings {
    pub ai_enabled: bool,
    #[serde(default = "on")]
    pub mask_before_ai: bool,
    #[serde(default = "on")]
    pub describe_pictures: bool,
    #[serde(default = "english")]
    pub picture_language: String,
    pub max_ai_classification: Classification,
    #[serde(default = "internal")]
    pub max_local_ai_classification: Classification,
    pub second_opinion: bool,
    pub retention_days: Option<i32>,
    pub allow_self_certify: bool,
    pub daily_cost_cap_usd: Option<f64>,
    pub url_import_hosts: Vec<String>,
    /// The level that is already chosen when someone adds a file. Null: the person has to choose.
    #[serde(default)]
    pub default_classification: Option<Classification>,
}
fn internal() -> Classification {
    Classification::Internal
}
fn on() -> bool {
    true
}
fn english() -> String {
    "en".into()
}
impl Default for DepartmentSettings {
    fn default() -> Self {
        Self {
            ai_enabled: true,
            mask_before_ai: true,
            describe_pictures: true,
            picture_language: english(),
            max_ai_classification: Classification::Internal,
            max_local_ai_classification: Classification::Internal,
            second_opinion: false,
            retention_days: None,
            allow_self_certify: false,
            daily_cost_cap_usd: Some(20.0),
            url_import_hosts: vec![],
            default_classification: None,
        }
    }
}
impl DepartmentSettings {
    pub fn check(&mut self) -> Result<()> {
        if !matches!(self.picture_language.as_str(), "en" | "ms") {
            return Err(AppError::invalid("Choose English or Malay for pictures."));
        }
        if self.retention_days.is_some_and(|d| !(1..=36_500).contains(&d)) {
            return Err(AppError::invalid("Retention must be between 1 and 36500 days."));
        }
        if self.daily_cost_cap_usd.is_some_and(|c| !c.is_finite() || !(0.0..=100_000.0).contains(&c)) {
            return Err(AppError::invalid("The daily limit must be between 0 and 100000 US dollars."));
        }
        self.url_import_hosts = clean_hosts(&self.url_import_hosts)?;
        Ok(())
    }
}

/// Host names, lower case, without a scheme, port or path.
pub fn clean_hosts(hosts: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = hosts.iter().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect();
    let ok = |h: &String| h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if out.len() > 200 || !out.iter().all(ok) {
        return Err(AppError::invalid("List host names only, such as example.gov.my."));
    }
    out.sort();
    out.dedup();
    Ok(out)
}

pub async fn department(conn: &mut PgConnection, id: Uuid) -> Result<DepartmentSettings> {
    let v: Value = sqlx::query_scalar("SELECT settings FROM departments WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or_else(AppError::not_found)?;
    Ok(serde_json::from_value(v)?)
}

/// The installation's AI and webhook settings. What an admin set in the app wins over the environment.
pub struct AiSettings {
    pub key: Option<String>,
    pub key_from_environment: bool,
    pub tier: String,
    pub tier_from_environment: bool,
    pub enabled: bool,
    pub webhooks_enabled: bool,
    pub webhook_hosts: Vec<String>,
}
#[derive(Serialize, Deserialize, Default)]
pub struct StoredAi {
    pub tier: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default)]
    pub webhooks_enabled: bool,
    #[serde(default)]
    pub webhook_hosts: Vec<String>,
}

impl AiSettings {
    pub async fn load(conn: &mut PgConnection, state: &AppState) -> Result<Self> {
        let row: Option<(Option<Value>, Option<Vec<u8>>)> =
            sqlx::query_as("SELECT value, sealed FROM settings WHERE key = 'ai'").fetch_optional(conn).await?;
        let (value, sealed) = row.unwrap_or_default();
        let stored: StoredAi = value.map(serde_json::from_value).transpose()?.unwrap_or_default();
        let own = state.master.platform.open_opt(place("settings", "sealed", "ai", None), sealed.as_deref())?;
        Ok(Self {
            key_from_environment: own.is_none() && state.cfg.gemini_api_key.is_some(),
            key: own.or_else(|| state.cfg.gemini_api_key.clone()),
            tier_from_environment: stored.tier.is_none(),
            tier: stored.tier.unwrap_or_else(|| state.cfg.gemini_tier.clone()),
            enabled: stored.enabled.unwrap_or(true),
            webhooks_enabled: stored.webhooks_enabled,
            webhook_hosts: stored.webhook_hosts,
        })
    }
}
