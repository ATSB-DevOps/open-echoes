use anyhow::{Context, Result, bail};
use echoes_api::audit::Problem;
use echoes_api::config::Config;
use echoes_api::db::Tx;
use echoes_api::state::AppState;
use echoes_api::{audit, background, build_app, config, internal, master_key, operator};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

#[tokio::main]
async fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_env("ECHOES_LOG").unwrap_or_else(|_| "info,sqlx=warn".into());
    tracing_subscriber::fmt().json().with_env_filter(filter).with_writer(std::io::stderr).init();
    let result = match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve().await.map(|()| true),
        Some("migrate") => migrate().await.map(|()| true),
        Some("healthcheck") => healthcheck().await.map(|()| true),
        Some("verify-audit") => verify_audit(&std::env::args().skip(2).collect::<Vec<_>>()).await,
        Some("export-heads") => export_heads().await,
        Some("confirm-mail-settings") => confirm_mail_settings().await.map(|()| true),
        Some("approve-admin-proposal") => approve_admin_proposal(std::env::args().nth(2)).await,
        Some("rotate-master-key") => rotate_master_key(&std::env::args().skip(2).collect::<Vec<_>>()).await.map(|()| true),
        Some(other) => Err(anyhow::anyhow!(
            "unknown command {other}. Use serve, migrate, healthcheck, verify-audit, export-heads, confirm-mail-settings, approve-admin-proposal or rotate-master-key."
        )),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            // Settings are named in these messages, their values are not.
            eprintln!("echoes-api: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Applies the database changes and exits. Needs nothing but the owner's login.
async fn migrate() -> Result<()> {
    let url = Config::owner_url()?.context("DATABASE_OWNER_URL (or DATABASE_OWNER_URL_FILE) is not set")?;
    echoes_api::db::migrate(&url).await?;
    println!("the database is up to date");
    Ok(())
}

async fn serve() -> Result<()> {
    let cfg = Config::from_env()?;
    let (bind, internal_bind) = (cfg.bind, cfg.internal_bind);
    // Before a key is read, so that the master key cannot change underneath.
    let running = master_key::running(&cfg.database_url).await?;
    let state = AppState::new(cfg).await?;
    // Before anything else goes into the logs. Without the entry there would be no trace, so then it does not start.
    if operator::note_restore(&state).await.map_err(failed)? {
        tracing::warn!("this installation was restored from a backup");
    }
    let public = TcpListener::bind(bind).await.with_context(|| format!("cannot listen on {bind}"))?;
    let private = TcpListener::bind(internal_bind).await.with_context(|| format!("cannot listen on {internal_bind}"))?;
    background::start(&state);
    let key_changed = master_key::watch(state.clone(), running);
    tracing::info!(%bind, %internal_bind, version = env!("CARGO_PKG_VERSION"), "Echoes is running");

    let (stop, stopped) = watch::channel(false);
    let wait = |mut stopped: watch::Receiver<bool>| async move {
        let _ = stopped.wait_for(|s| *s).await;
    };
    let app = build_app(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let workers = internal::router(state).into_make_service_with_connect_info::<SocketAddr>();
    let servers = async {
        tokio::try_join!(
            axum::serve(public, app).with_graceful_shutdown(wait(stopped.clone())).into_future(),
            axum::serve(private, workers).with_graceful_shutdown(wait(stopped.clone())).into_future(),
        )
    };
    tokio::pin!(servers);
    tokio::select! {
        result = &mut servers => { result?; }
        cause = key_changed => return Err(cause),
        () = signal() => {
            tracing::info!("stopping");
            let _ = stop.send(true);
            // Event streams never end by themselves, so waiting has a limit.
            let _ = tokio::time::timeout(Duration::from_secs(8), servers).await;
        }
    }
    Ok(())
}

async fn signal() {
    let mut terminate = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return std::future::pending().await,
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

/// Seals with a new master key what the old one sealed. The keys come from files, so that they are in no list of processes.
async fn rotate_master_key(files: &[String]) -> Result<()> {
    let [old, new] = files else { bail!("use rotate-master-key OLD_KEY_FILE NEW_KEY_FILE, with the server stopped") };
    let read = |path: &String| -> Result<[u8; 32]> {
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
        config::master_key(&text).with_context(|| format!("{path} does not hold a key: 32 bytes in base64"))
    };
    let done = master_key::change(Config::from_env()?, read(old)?, read(new)?).await?;
    if done.changed {
        println!("the master key is changed. From now on only the key in {new} fits (id {}).", done.key);
    } else {
        println!("nothing to do: the key in {new} is already the one that fits (id {}).", done.key);
    }
    println!("opened with it: {} sealed values and the keys of {} items", done.values, done.items);
    println!("the signing key of the audit logs is the same as before: {}", done.fingerprint);
    println!("Backups made before still need the old key. Keep it as long as you keep them.");
    Ok(())
}

/// Asks the running process over its own port. The image has no curl.
async fn healthcheck() -> Result<()> {
    let bind = std::env::var("ECHOES_BIND").ok().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "0.0.0.0:8400".into());
    let mut address: SocketAddr = bind.trim().parse().context("ECHOES_BIND is not an address")?;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() { Ipv4Addr::LOCALHOST.into() } else { Ipv6Addr::LOCALHOST.into() });
    }
    let ask = async {
        let mut stream = TcpStream::connect(address).await?;
        stream.write_all(b"GET /readyz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await?;
        let mut answer = String::new();
        stream.take(4096).read_to_string(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let answer = tokio::time::timeout(Duration::from_secs(4), ask).await.context("no answer in time")??;
    if !answer.starts_with("HTTP/1.1 200") {
        bail!("not ready");
    }
    Ok(())
}

fn failed(e: echoes_api::error::AppError) -> anyhow::Error {
    match e.source {
        Some(cause) => anyhow::anyhow!("{}: {cause:?}", e.code),
        None => anyhow::anyhow!("{}", e.message),
    }
}

/// Saves the signed heads of the audit logs as they are now, beside the daily ones. True when at least one way worked.
async fn export_heads() -> Result<bool> {
    let state = AppState::new(Config::from_env()?).await?;
    let saved = operator::export_heads(&state).await.map_err(failed)?;
    if saved.folder.is_none() && saved.mail.is_none() {
        bail!("neither ECHOES_HEADS_DIR nor AUDIT_HEADS_TO is set");
    }
    if saved.nothing {
        bail!("no audit log has an entry yet, so there is nothing to save. Set Echoes up first");
    }
    let mut any = false;
    for (what, done, result) in
        [("folder", "a new file is written", saved.folder), ("mail", "a message is in the queue of the running server", saved.mail)]
    {
        let Some(result) = result else { continue };
        any |= matches!(result, Ok(true));
        println!(
            "{what}: {}",
            result.map_or_else(|e| format!("FAILED. {e}"), |new| if new { done.into() } else { "nothing new was saved".into() })
        );
    }
    println!("key fingerprint: {}", state.signing.fingerprint());
    Ok(any)
}
/// For an installation without a second platform administrator.
async fn confirm_mail_settings() -> Result<()> {
    let state = AppState::new(Config::from_env()?).await?;
    let done = operator::confirm_mail(&state).await.map_err(failed)?;
    println!("{}", if done { "the e-mail settings are confirmed" } else { "there is nothing to confirm" });
    Ok(())
}
async fn approve_admin_proposal(id: Option<String>) -> Result<bool> {
    let id = id.context("use approve-admin-proposal <id>, with the id that the Departments page shows")?;
    let id = id.parse().context("that is not the id of a proposal")?;
    let state = AppState::new(Config::from_env()?).await?;
    let applied = operator::approve_proposal(&state, id).await.map_err(failed)? == "applied";
    println!("{}", if applied { "the department has its administrator" } else { "the proposal no longer applied and was closed" });
    Ok(applied)
}

/// Walks every audit chain, and compares them with a saved file of heads if one is given. True when nothing is missing or changed.
async fn verify_audit(options: &[String]) -> Result<bool> {
    let saved: Option<serde_json::Value> = match options {
        [] => None,
        [flag, path] if flag == "--against" => {
            let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
            Some(serde_json::from_str(&text).with_context(|| format!("{path} is not a file of audit heads"))?)
        }
        _ => bail!("use verify-audit, or verify-audit --against heads.json"),
    };
    let state = AppState::new(Config::from_env()?).await?;
    if saved.as_ref().is_some_and(|s| audit::covers_nothing(&state.signing, s)) {
        bail!("this file of audit heads was saved before there was anything in the logs. It proves nothing. Use a later one");
    }
    let mut tx = Tx::system(&state).await.map_err(failed)?;
    let chains = audit::all_chains(&mut tx).await.map_err(failed)?;
    drop(tx);
    let mut whole = true;
    for (department, name) in chains {
        let result = audit::verify_and_store(&state, department).await.map_err(failed)?;
        whole &= result.valid;
        let verdict = match (result.problem.map(Problem::words), result.broken_at) {
            (None, _) => "complete and unchanged".into(),
            (Some(words), Some(seq)) => format!("BROKEN at entry {seq} ({words})"),
            (Some(words), None) => format!("BROKEN ({words})"),
        };
        println!("{verdict}: {name}, {} entries, {} checkpoints", result.entries, result.checkpoints);
    }
    for item in echoes_api::records::check_masks(&state).await.map_err(failed)? {
        println!("BROKEN masking history for item {item}");
        whole = false;
    }
    for item in echoes_api::records::check_pictures(&state).await.map_err(failed)? {
        println!("BROKEN picture evidence for item {item}");
        whole = false;
    }
    if let Some(saved) = saved {
        let mut tx = Tx::system(&state).await.map_err(failed)?;
        let problems = audit::compare(&mut tx, &state.signing, &saved).await.map_err(failed)?;
        for p in &problems {
            println!("DIFFERS from the saved file: {p}");
        }
        if problems.is_empty() {
            println!("everything in the saved file is still there");
        }
        whole &= problems.is_empty();
    }
    Ok(whole)
}
