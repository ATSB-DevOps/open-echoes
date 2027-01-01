//! All configuration comes from the environment. Secrets may also come from a file (NAME_FILE).

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use ipnet::IpNet;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

pub const GOOGLE_HOST: &str = "generativelanguage.googleapis.com";

#[derive(Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// Origin used instead of the issuer's for server-to-server calls.
    pub backchannel: Option<String>,
    pub mfa_acr: Vec<String>,
    pub mfa_amr: Vec<String>,
    pub link_by_email: bool,
}

#[derive(Clone)]
pub enum MailTransport {
    Postmark {
        token: String,
        stream: String,
        base: String,
    },
    /// `security` is starttls, tls, or none for a server on this machine.
    Smtp {
        host: String,
        port: u16,
        username: Option<String>,
        password: Option<String>,
        security: String,
    },
}
#[derive(Clone)]
pub struct MailConfig {
    pub transport: MailTransport,
    pub from: String,
    pub reply_to: Option<String>,
    /// Entered in the app. Such a server is held to the usual mail ports and to addresses outside this machine; what the
    /// environment says is the decision of whoever runs the server.
    pub entered: bool,
}
pub const POSTMARK: &str = "https://api.postmarkapp.com";

impl MailTransport {
    pub fn smtp(
        host: String,
        port: Option<u16>,
        username: Option<String>,
        password: Option<String>,
        security: Option<String>,
    ) -> Result<Self> {
        let security = security.unwrap_or_else(|| "starttls".into());
        let local = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        match security.as_str() {
            "tls" | "starttls" => {}
            "none" if local => {}
            _ => bail!("SMTP security must be starttls or tls"),
        }
        let port = port.unwrap_or(if security == "tls" { 465 } else { 587 });
        Ok(Self::Smtp { host, port, username, password, security })
    }
}

fn mail(get: Lookup) -> Result<Option<MailConfig>> {
    // A half-filled .env must not keep the whole system from starting: mail is then off, as if not set.
    let missing = |name: &str| {
        tracing::warn!(name, "e-mail is off because this setting is missing");
        Ok(None)
    };
    let transport = match plain(get, "MAIL_PROVIDER").as_deref() {
        None | Some("none") => return Ok(None),
        Some("postmark") => MailTransport::Postmark {
            token: match secret(get, "POSTMARK_SERVER_TOKEN")? {
                Some(token) => token,
                None => return missing("POSTMARK_SERVER_TOKEN"),
            },
            stream: plain(get, "POSTMARK_MESSAGE_STREAM").unwrap_or_else(|| "outbound".into()),
            base: plain(get, "POSTMARK_API_BASE").unwrap_or_else(|| POSTMARK.into()).trim_end_matches('/').to_owned(),
        },
        Some("smtp") => MailTransport::smtp(
            match plain(get, "SMTP_HOST") {
                Some(host) => host,
                None => return missing("SMTP_HOST"),
            },
            plain(get, "SMTP_PORT").map(|p| p.parse()).transpose().context("SMTP_PORT is not a port")?,
            plain(get, "SMTP_USERNAME"),
            secret(get, "SMTP_PASSWORD")?,
            plain(get, "SMTP_SECURITY"),
        )?,
        Some(_) => bail!("MAIL_PROVIDER must be none, postmark or smtp"),
    };
    let Some(from) = plain(get, "MAIL_FROM") else { return missing("MAIL_FROM") };
    Ok(Some(MailConfig { transport, from, reply_to: plain(get, "MAIL_REPLY_TO"), entered: false }))
}

#[derive(Clone)]
pub struct Config {
    pub mail: Option<MailConfig>,
    pub bind: SocketAddr,
    pub internal_bind: SocketAddr,
    pub database_url: String,
    pub database_owner_url: Option<String>,
    pub master_key: [u8; 32],
    pub worker_secret: String,
    pub pii_secret: Option<String>,
    pub pii_url: String,
    pub data_dir: PathBuf,
    /// Where the signed heads of the audit logs are kept: a folder outside the database, best on another machine.
    pub heads_dir: Option<PathBuf>,
    pub heads_to: Option<String>,
    pub web_dir: Option<PathBuf>,
    pub public_url: String,
    pub max_upload_bytes: u64,
    pub gemini_api_key: Option<String>,
    /// Declared tier of the key: paid, or free (whose content Google may use).
    pub gemini_tier: String,
    pub local_ai_hosts: Vec<String>,
    pub google_base: String,
    /// Calls to Google at the same time, for all workers together.
    pub google_parallel: usize,
    pub model_transcribe: String,
    pub model_text: String,
    pub oidc: Option<OidcConfig>,
    pub setup_token: Option<String>,
    pub metrics_token: Option<String>,
    pub trusted_proxies: Vec<IpNet>,
    /// Lets the test suite import from a server on this machine. Not reachable from the environment.
    pub test_allow_local_import: bool,
    /// Free and total bytes that the test suite pretends to have. Not reachable from the environment.
    pub test_disk_space: std::sync::Arc<std::sync::Mutex<Option<(u64, u64)>>>,
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn plain(get: Lookup, name: &str) -> Option<String> {
    get(name).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn secret(get: Lookup, name: &str) -> Result<Option<String>> {
    if let Some(value) = plain(get, name) {
        return Ok(Some(value));
    }
    let Some(path) = plain(get, &format!("{name}_FILE")) else {
        return Ok(None);
    };
    let value = std::fs::read_to_string(&path).with_context(|| format!("cannot read {name}_FILE"))?;
    let value = value.trim_end_matches(['\r', '\n']).to_owned();
    Ok((!value.is_empty()).then_some(value))
}

fn list(value: Option<String>) -> Vec<String> {
    value.map(|v| v.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

pub fn master_key(text: &str) -> Option<[u8; 32]> {
    base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?.try_into().ok()
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::load(&|name| std::env::var(name).ok())
    }

    /// The one setting that `echoes-api migrate` needs.
    pub fn owner_url() -> Result<Option<String>> {
        secret(&|name| std::env::var(name).ok(), "DATABASE_OWNER_URL")
    }

    pub fn load(get: Lookup) -> Result<Self> {
        let need = |name: &str| -> Result<String> { secret(get, name)?.ok_or_else(|| anyhow!("{name} (or {name}_FILE) is not set")) };
        let master = master_key(&need("ECHOES_MASTER_KEY")?).ok_or_else(|| anyhow!("ECHOES_MASTER_KEY must be 32 bytes in base64"))?;
        let worker_secret = need("ECHOES_WORKER_SECRET")?;
        if worker_secret.len() < 24 {
            bail!("ECHOES_WORKER_SECRET must have at least 24 characters");
        }
        let oidc = match plain(get, "OIDC_ISSUER") {
            None => None,
            Some(issuer) => {
                let acr = list(plain(get, "OIDC_MFA_ACR"));
                let mut amr = list(plain(get, "OIDC_MFA_AMR"));
                if acr.is_empty() && amr.is_empty() {
                    amr.push("mfa".into());
                }
                Some(OidcConfig {
                    issuer,
                    client_id: plain(get, "OIDC_CLIENT_ID").context("OIDC_CLIENT_ID is not set")?,
                    client_secret: need("OIDC_CLIENT_SECRET")?,
                    backchannel: plain(get, "OIDC_BACKCHANNEL_URL").map(|u| u.trim_end_matches('/').to_owned()),
                    mfa_acr: acr,
                    mfa_amr: amr,
                    link_by_email: plain(get, "OIDC_LINK_BY_EMAIL").is_some_and(|v| v.eq_ignore_ascii_case("true")),
                })
            }
        };
        let address = |name: &str, default: &str| -> Result<SocketAddr> {
            plain(get, name).unwrap_or_else(|| default.into()).parse().with_context(|| format!("{name} is not an address"))
        };
        let public_url = plain(get, "ECHOES_PUBLIC_URL").unwrap_or_else(|| "http://localhost:8400".into());
        let parsed = reqwest::Url::parse(&public_url).context("ECHOES_PUBLIC_URL is not a URL")?;
        Ok(Self {
            mail: mail(get)?,
            bind: address("ECHOES_BIND", "0.0.0.0:8400")?,
            internal_bind: address("ECHOES_INTERNAL_BIND", "127.0.0.1:8401")?,
            database_url: need("DATABASE_URL")?,
            database_owner_url: secret(get, "DATABASE_OWNER_URL")?,
            master_key: master,
            worker_secret,
            pii_secret: secret(get, "ECHOES_PII_SECRET")?,
            pii_url: plain(get, "ECHOES_PII_URL").unwrap_or_else(|| "http://127.0.0.1:8402".into()).trim_end_matches('/').to_owned(),
            data_dir: plain(get, "ECHOES_DATA_DIR").unwrap_or_else(|| "./data".into()).into(),
            heads_dir: plain(get, "ECHOES_HEADS_DIR").map(Into::into),
            heads_to: plain(get, "AUDIT_HEADS_TO").filter(|to| {
                let ok = to.parse::<lettre::Address>().is_ok();
                if !ok {
                    tracing::warn!("AUDIT_HEADS_TO is not an e-mail address, so the audit heads are not mailed");
                }
                ok
            }),
            web_dir: plain(get, "ECHOES_WEB_DIR").map(Into::into),
            public_url: parsed.origin().ascii_serialization(),
            max_upload_bytes: plain(get, "ECHOES_MAX_UPLOAD_MB")
                .map(|v| v.parse::<u64>())
                .transpose()
                .context("ECHOES_MAX_UPLOAD_MB is not a number")?
                .unwrap_or(2048)
                .saturating_mul(1024 * 1024),
            gemini_api_key: secret(get, "GEMINI_API_KEY")?,
            gemini_tier: match plain(get, "GEMINI_KEY_TIER").as_deref() {
                Some("paid") => "paid".into(),
                // Undeclared counts as free, the stricter of the two.
                None | Some("free") => "free".into(),
                Some(_) => bail!("GEMINI_KEY_TIER must be paid or free"),
            },
            local_ai_hosts: list(plain(get, "ECHOES_LOCAL_AI_HOSTS").map(|s| s.to_ascii_lowercase())),
            google_base: plain(get, "GOOGLE_API_BASE").unwrap_or_else(|| format!("https://{GOOGLE_HOST}")).trim_end_matches('/').to_owned(),
            google_parallel: match plain(get, "ECHOES_GOOGLE_PARALLEL").map(|v| v.parse()) {
                None => 4,
                Some(Ok(n @ 1..=64)) => n,
                Some(_) => bail!("ECHOES_GOOGLE_PARALLEL must be a number from 1 to 64"),
            },
            model_transcribe: plain(get, "ECHOES_MODEL_TRANSCRIBE").unwrap_or_else(|| "gemini-transcribe-1".into()),
            model_text: plain(get, "ECHOES_MODEL_TEXT").unwrap_or_else(|| "gemini-helium".into()),
            oidc,
            setup_token: secret(get, "ECHOES_SETUP_TOKEN")?,
            metrics_token: secret(get, "ECHOES_METRICS_TOKEN")?,
            trusted_proxies: list(plain(get, "ECHOES_TRUSTED_PROXIES"))
                .iter()
                .map(|c| parse_net(c))
                .collect::<Result<_>>()
                .context("ECHOES_TRUSTED_PROXIES")?,
            test_allow_local_import: false,
            test_disk_space: Default::default(),
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.starts_with("https://")
    }
    pub fn provider_host(&self) -> String {
        reqwest::Url::parse(&self.google_base).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| "unknown".into())
    }
    pub fn is_google(&self) -> bool {
        self.google_base.starts_with("https://") && self.provider_host() == GOOGLE_HOST
    }
}

/// A network in CIDR form, or a single address.
pub fn parse_net(text: &str) -> Result<IpNet> {
    if let Ok(net) = text.parse::<IpNet>() {
        return Ok(net);
    }
    text.parse::<IpAddr>().map(IpNet::from).map_err(|_| anyhow!("{text} is not an address or CIDR range"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> Result<Config> {
        let mut map: HashMap<String, String> = [
            ("ECHOES_MASTER_KEY", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
            ("ECHOES_WORKER_SECRET", "0123456789012345678901234567"),
            ("DATABASE_URL", "postgres://x"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        for (k, v) in pairs {
            map.insert(k.to_string(), v.to_string());
        }
        Config::load(&|n| map.get(n).cloned())
    }

    #[test]
    fn refuses_a_bad_master_key() {
        assert!(load(&[("ECHOES_MASTER_KEY", "short")]).is_err());
        assert!(load(&[("ECHOES_MASTER_KEY", "")]).is_err());
        assert!(load(&[]).is_ok());
    }

    #[test]
    fn empty_means_not_set_and_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k");
        std::fs::write(&path, "from-file\n").unwrap();
        let c = load(&[("GEMINI_API_KEY", ""), ("GEMINI_API_KEY_FILE", path.to_str().unwrap()), ("OIDC_ISSUER", "")]).unwrap();
        assert_eq!(c.gemini_api_key.as_deref(), Some("from-file"));
        assert!(c.oidc.is_none());
        assert!(c.is_google());
    }

    #[test]
    fn mfa_rule_defaults_to_amr_mfa() {
        let c = load(&[("OIDC_ISSUER", "https://sso/x/"), ("OIDC_CLIENT_ID", "e"), ("OIDC_CLIENT_SECRET", "s")]).unwrap();
        let o = c.oidc.unwrap();
        assert_eq!(o.mfa_amr, ["mfa"]);
        assert!(!o.link_by_email);
    }

    #[test]
    fn plain_smtp_only_on_this_machine() {
        let base = [("MAIL_PROVIDER", "smtp"), ("MAIL_FROM", "a@b.my"), ("SMTP_SECURITY", "none")];
        let with = |host| load(&[&base[..], &[("SMTP_HOST", host)]].concat());
        assert!(with("127.0.0.1").is_ok());
        assert!(with("mail.example.com").is_err());
        assert!(load(&[("MAIL_PROVIDER", "postmark"), ("MAIL_FROM", "a@b.my")]).unwrap().mail.is_none());
        assert!(load(&[("MAIL_PROVIDER", "pigeon")]).is_err());
    }
}
