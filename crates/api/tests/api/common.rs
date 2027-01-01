//! A running Echoes for each test: its own database, its own data folder, and stand-ins for Google,
//! Postmark and a web site. Every JSON answer is checked against the OpenAPI document.
//!
//! Needs a PostgreSQL superuser: ECHOES_TEST_PG, or the container that the README describes.

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use echoes_api::config::Config;
use echoes_api::state::AppState;
use echoes_api::{auth, build_app, internal, mail};
use serde_json::{Value, json};
use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, ConnectOptions, PgPool};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use uuid::Uuid;

pub const PASSWORD: &str = "correct horse battery";
pub const WORKER_SECRET: &str = "worker-secret-for-tests-only";
pub const SETUP_TOKEN: &str = "setup-token-for-tests";

/// Without a separately supplied test service, keep one finder for this test process.
/// The last writer closes on exit and the listener cleans up its temporary model.
fn test_finder() -> &'static (String, String, std::process::ChildStdin) {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    static FINDER: OnceLock<(String, String, std::process::ChildStdin)> = OnceLock::new();
    FINDER.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pii");
        let mut process = Command::new(dir.join(".venv/bin/python"))
            .current_dir(dir)
            .env("OMP_NUM_THREADS", "4")
            .args(["-B", "tests/listener.py"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("prepare the pii virtual environment");
        let mut pipe = process.stdin.take().unwrap();
        let token = Uuid::new_v4().to_string();
        writeln!(pipe, "{token}").unwrap();
        let url = BufReader::new(process.stdout.take().unwrap()).lines().next().expect("finder did not start").unwrap();
        std::thread::spawn(move || process.wait());
        assert!(url.starts_with("http://127.0.0.1:"));
        (url, token, pipe)
    })
}

fn server_url() -> String {
    std::env::var("ECHOES_TEST_PG").expect("set ECHOES_TEST_PG=postgres://postgres:PASSWORD@127.0.0.1:55499/postgres")
}
fn with(url: &str, user: Option<(&str, &str)>, database: &str) -> String {
    let mut u = reqwest::Url::parse(url).unwrap();
    if let Some((name, password)) = user {
        u.set_username(name).unwrap();
        u.set_password(Some(password)).unwrap();
    }
    u.set_path(database);
    u.to_string()
}

/// What every database of these tests bears as its comment, followed by the number of the run. Only that makes it ours to drop.
pub const OURS: &str = "made by the tests of Echoes, run ";
/// This run. The connection holds a lock on its number for as long as the process lives, so other runs can tell.
struct Run {
    number: i64,
    _alive: sqlx::PgConnection,
}
impl Run {
    fn name(&self, what: &str) -> String {
        format!("echoes_suite_{:016x}_{what}", self.number)
    }
}
static RUN: tokio::sync::Mutex<Option<Run>> = tokio::sync::Mutex::const_new(None);

async fn run(conn: &mut sqlx::PgConnection, sql: String) -> sqlx::Result<()> {
    sqlx::raw_sql(AssertSqlSafe(sql)).execute(conn).await.map(|_| ())
}
/// Drops what earlier runs left behind: databases that say so themselves and whose run has ended.
pub async fn clean_up(conn: &mut sqlx::PgConnection) {
    let marked: Vec<(String, String)> = sqlx::query_as(
        "SELECT datname::text, shobj_description(oid, 'pg_database') FROM pg_database
         WHERE datname LIKE 'echoes\\_suite\\_%' AND shobj_description(oid, 'pg_database') LIKE $1 || '%'",
    )
    .bind(OURS)
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    for (name, comment) in marked {
        let Ok(number) = comment[OURS.len()..].parse::<i64>() else { continue };
        if sqlx::query_scalar("SELECT pg_try_advisory_lock($1)").bind(number).fetch_one(&mut *conn).await.unwrap() {
            let _ = run(conn, format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)")).await;
            sqlx::query("SELECT pg_advisory_unlock($1)").bind(number).execute(&mut *conn).await.unwrap();
        }
    }
}
/// An empty database as deploy/postgres/10-roles.sh makes it. Returns (owner url, superuser url).
pub async fn empty_database() -> (String, String) {
    database().await;
    let server = server_url();
    let mut conn = PgConnectOptions::from_str(&server).unwrap().connect().await.unwrap();
    let current = RUN.lock().await;
    let own = current.as_ref().unwrap();
    let name = own.name(&Uuid::new_v4().simple().to_string());
    create(&mut conn, &name, own.number, "").await;
    run(&mut conn, format!("GRANT CONNECT ON DATABASE {name} TO echoes_app")).await.unwrap();
    (with(&server, Some(("echoes_owner", "owner-for-tests")), &name), with(&server, None, &name))
}
async fn create(conn: &mut sqlx::PgConnection, name: &str, number: i64, more: &str) {
    run(conn, format!("CREATE DATABASE {name} OWNER echoes_owner {more}")).await.unwrap();
    run(conn, format!("COMMENT ON DATABASE {name} IS '{OURS}{number}'; REVOKE ALL ON DATABASE {name} FROM PUBLIC")).await.unwrap();
}

/// Creates the roles and a migrated template once, then copies it. Returns (app url, owner url, superuser url).
async fn database() -> (String, String, String) {
    let server = server_url();
    let options = PgConnectOptions::from_str(&server).unwrap();
    let mut conn = options.connect().await.expect("the test database answers");
    let owner = ("echoes_owner", "owner-for-tests");
    let app = ("echoes_app", "app-for-tests");
    let mut current = RUN.lock().await;
    if current.is_none() {
        for (name, password) in [owner, app] {
            let _ = run(&mut conn, format!("CREATE ROLE {name} LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB")).await;
            run(&mut conn, format!("ALTER ROLE {name} PASSWORD '{password}'")).await.unwrap();
        }
        let number = (Uuid::new_v4().as_u128() >> 65) as i64;
        let mut alive = options.connect().await.unwrap();
        sqlx::query("SELECT pg_advisory_lock($1)").bind(number).execute(&mut alive).await.unwrap();
        clean_up(&mut conn).await;
        let new = Run { number, _alive: alive };
        create(&mut conn, &new.name("template"), number, "").await;
        echoes_api::db::migrate(&with(&server, Some(owner), &new.name("template"))).await.unwrap();
        *current = Some(new);
    }
    let own = current.as_ref().unwrap();
    let name = own.name(&Uuid::new_v4().simple().to_string());
    create(&mut conn, &name, own.number, &format!("TEMPLATE {}", own.name("template"))).await;
    run(&mut conn, format!("GRANT CONNECT ON DATABASE {name} TO echoes_app")).await.unwrap();
    (with(&server, Some(app), &name), with(&server, Some(owner), &name), with(&server, None, &name))
}

#[derive(Clone)]
pub struct Seen {
    pub path: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}
impl Seen {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
}
/// A server that remembers what it was sent and answers what it was told to.
#[derive(Clone, Default)]
pub struct Fake {
    pub seen: Arc<Mutex<Vec<Seen>>>,
    answers: Arc<Mutex<VecDeque<(u16, Value)>>>,
    pause_ms: Arc<AtomicU64>,
    pub url: String,
}
impl Fake {
    async fn start(default: fn(&Seen) -> Response) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Fake { url: format!("http://{}", listener.local_addr().unwrap()), ..Default::default() };
        let handler = move |State(fake): State<Fake>, request: Request| async move {
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, 100_000_000).await.unwrap();
            let seen = Seen { path: parts.uri.path().to_owned(), headers: parts.headers, body };
            fake.seen.lock().unwrap().push(seen.clone());
            tokio::time::sleep(std::time::Duration::from_millis(fake.pause_ms.load(Ordering::Relaxed))).await;
            let next = fake.answers.lock().unwrap().pop_front();
            match next {
                Some((status, v)) => (StatusCode::from_u16(status).unwrap(), axum::Json(v)).into_response(),
                None => default(&seen),
            }
        };
        let app = axum::Router::new().fallback(handler).with_state(fake.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        fake
    }
    pub fn answer(&self, status: u16, body: Value) {
        self.answers.lock().unwrap().push_back((status, body));
    }
    /// Takes this long to answer from now on.
    pub fn pause(&self, ms: u64) {
        self.pause_ms.store(ms, Ordering::Relaxed);
    }
    pub fn all(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    pub fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

/// Google's answer with this text.
pub fn google_text(text: &str) -> Value {
    json!({"status": "completed", "usage": {"total_input_tokens": 100, "total_output_tokens": 20, "total_thought_tokens": 0},
        "steps": [{"type": "model_output", "content": [{"type": "text", "text": text}]}]})
}
fn google_default(seen: &Seen) -> Response {
    let body = seen.json();
    if !body["generation_config"]["transcription_config"].is_null() {
        let word = |t: &str, s: &str, e: &str| json!({"type": "word_info", "text": t, "speaker": "spk:0", "language_code": "ms-MY", "start_offset": s, "end_offset": e});
        let mut v = google_text("selamat pagi");
        v["steps"][0]["content"][0]["annotations"] = json!([word("selamat", "0.1s", "0.4s"), word("pagi", "0.5s", "0.9s")]);
        return axum::Json(v).into_response();
    }
    let input: Value = serde_json::from_str(body["input"][0]["text"].as_str().unwrap_or("")).unwrap_or_default();
    let props = &body["response_format"]["schema"]["properties"];
    let ids = || input["segments"].as_array().into_iter().flatten().map(|s| s["id"].clone());
    let answer = if props["description"].is_object() {
        json!({"kind":"content","title":"A vehicle","description":"A blue van."})
    } else if props["segments"].is_object() {
        json!({"segments": ids().map(|id| json!({"id": id, "text": "translated"})).collect::<Vec<_>>()})
    } else if props["entries"].is_object() {
        json!({"entries": [{"start": "00:00", "end": "00:02", "speaker": "A", "language": "ta", "text": "vanakkam"}]})
    } else {
        json!({"points": [{"text": "point", "segment_ids": ids().take(1).collect::<Vec<_>>()}]})
    };
    axum::Json(google_text(&answer.to_string())).into_response()
}

/// Just enough of a mail server to read what is sent through it.
pub struct Smtp {
    pub port: u16,
    pub log: Arc<Mutex<String>>,
}
impl Smtp {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let smtp = Smtp { port: listener.local_addr().unwrap().port(), log: Default::default() };
        let log = smtp.log.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = Self::talk(stream, &log).await;
            }
        });
        smtp
    }
    async fn talk(stream: tokio::net::TcpStream, log: &Mutex<String>) -> std::io::Result<()> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"220 test\r\n").await?;
        let mut data = false;
        while let Some(line) = lines.next_line().await? {
            log.lock().unwrap().push_str(&format!("{line}\n"));
            let answer: &[u8] = if data {
                if line != "." {
                    continue;
                }
                data = false;
                b"250 queued\r\n"
            } else if line.starts_with("EHLO") {
                b"250-test\r\n250 AUTH PLAIN LOGIN\r\n"
            } else if line.starts_with("AUTH") {
                b"235 fine\r\n"
            } else if line == "DATA" {
                data = true;
                b"354 go on\r\n"
            } else if line == "QUIT" {
                return write.write_all(b"221 bye\r\n").await;
            } else {
                b"250 fine\r\n"
            };
            write.write_all(answer).await?;
        }
        Ok(())
    }
    /// The last message to this address, with folded lines joined again.
    pub fn last(&self, to: &str) -> String {
        let log = self.log.lock().unwrap();
        let from = log.rfind(&format!("RCPT TO:<{to}>")).unwrap_or(log.len());
        log[from..].replace("=\n", "").replace("=3D", "=")
    }
    /// The code in the last message to this address.
    pub fn code(&self, to: &str) -> String {
        let text = self.last(to);
        let code = text.lines().find(|l| l.len() == 6 && l.bytes().all(|b| b.is_ascii_digit()));
        code.unwrap_or_else(|| panic!("no code in\n{text}")).to_owned()
    }
}

pub struct Site {
    pub state: AppState,
    pub base: String,
    pub internal: String,
    /// The database as superuser, to look behind the scenes and to tamper.
    pub db: PgPool,
    pub app_url: String,
    pub google: Fake,
    pub mail: Fake,
    pub dir: tempfile::TempDir,
    pub vars: HashMap<String, String>,
    document: Arc<Value>,
    routes: Arc<Vec<(String, String, Vec<String>)>>,
}

static NEXT_IP: AtomicU32 = AtomicU32::new(1);

impl Site {
    pub async fn new() -> Self {
        Self::with(&[]).await
    }
    /// An installation with these variables on top of the usual ones. An empty value removes one.
    pub async fn with(vars: &[(&str, &str)]) -> Self {
        let (app_url, owner_url, admin_url) = database().await;
        let google = Fake::start(google_default).await;
        let mail = Fake::start(|_| axum::Json(json!({"ErrorCode": 0, "MessageID": "pm-1", "Message": "OK"})).into_response()).await;
        let dir = tempfile::tempdir().unwrap();
        let web = dir.path().join("web");
        std::fs::create_dir_all(web.join("assets")).unwrap();
        std::fs::write(web.join("index.html"), "<!doctype html><title>Echoes</title>").unwrap();
        std::fs::write(web.join("assets/app-1.js"), "1").unwrap();
        let text = |p: &std::path::Path| p.to_str().unwrap().to_owned();
        let mut map: HashMap<String, String> = [
            ("DATABASE_URL", app_url.clone()),
            ("DATABASE_OWNER_URL", owner_url),
            ("ECHOES_MASTER_KEY", "MDEyMzQ1Njc4OTAxMjM0NTY3ODkwMTIzNDU2Nzg5MDE=".into()),
            ("ECHOES_WORKER_SECRET", WORKER_SECRET.into()),
            ("ECHOES_SETUP_TOKEN", SETUP_TOKEN.into()),
            ("ECHOES_METRICS_TOKEN", "metrics-token-for-tests".into()),
            ("ECHOES_DATA_DIR", text(&dir.path().join("data"))),
            ("ECHOES_WEB_DIR", text(&web)),
            ("ECHOES_PUBLIC_URL", "https://echoes.test".into()),
            ("ECHOES_TRUSTED_PROXIES", "127.0.0.1/32".into()),
            ("GOOGLE_API_BASE", google.url.clone()),
            ("GEMINI_API_KEY", "google-key-for-tests".into()),
            ("GEMINI_KEY_TIER", "paid".into()),
            ("MAIL_PROVIDER", "postmark".into()),
            ("MAIL_FROM", "Echoes <echoes@echoes.test>".into()),
            ("POSTMARK_SERVER_TOKEN", "postmark-token-for-tests".into()),
            ("POSTMARK_API_BASE", mail.url.clone()),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into();
        for name in ["ECHOES_PII_URL", "ECHOES_PII_SECRET_FILE"] {
            if let Ok(value) = std::env::var(name) {
                map.insert(name.into(), value);
            }
        }
        if !map.contains_key("ECHOES_PII_SECRET_FILE") {
            let (url, token, _) = test_finder();
            map.insert("ECHOES_PII_URL".into(), url.clone());
            map.insert("ECHOES_PII_SECRET".into(), token.clone());
        }
        for (k, v) in vars {
            map.insert(k.to_string(), v.to_string());
        }
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        let mut cfg = Config::load(&|name| map.get(name).cloned()).unwrap();
        // Everything these tests talk to is on this machine. TEST_STRICT keeps the rules about addresses as they are in use.
        cfg.test_allow_local_import = !map.contains_key("TEST_STRICT");
        let state = AppState::new(cfg).await.unwrap();
        let serve = async |app: axum::Router| {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await });
            url
        };
        let base = serve(build_app(state.clone())).await;
        let internal = serve(internal::router(state.clone())).await;
        let document = Arc::new(echoes_api::routes::all().1);
        let mut routes = vec![];
        for (path, ops) in document["paths"].as_object().unwrap() {
            for method in ops.as_object().unwrap().keys() {
                routes.push((method.to_uppercase(), path.clone(), path.split('/').map(str::to_owned).collect()));
            }
        }
        // Fixed words before parameters, so that /reports/runs is not taken for /reports/{kind}.
        routes.sort_by_key(|r: &(String, String, Vec<String>)| r.1.matches('{').count());
        let db = PgPool::connect(&admin_url).await.unwrap();
        Self { state, base, internal, db, app_url, google, mail, dir, vars: map, document, routes: Arc::new(routes) }
    }

    /// A browser that is not signed in, at an address of its own. It opens a connection for each request: one that a broken
    /// download has closed must not be used for the next.
    pub fn browser(&self) -> Client {
        let n = NEXT_IP.fetch_add(1, Ordering::Relaxed);
        Client {
            http: reqwest::Client::builder().pool_max_idle_per_host(0).redirect(reqwest::redirect::Policy::none()).build().unwrap(),
            base: format!("{}/api/v1", self.base),
            cookie: None,
            device: None,
            bearer: None,
            ip: format!("10.{}.{}.{}", n >> 16 & 255, n >> 8 & 255, n & 255),
            document: self.document.clone(),
            routes: self.routes.clone(),
            db: self.db.clone(),
        }
    }
    pub async fn send_mail(&self) {
        mail::send_due(&self.state).await.unwrap();
    }
    /// The last message to this address.
    pub fn last_mail(&self, to: &str) -> Value {
        self.mail.all().iter().rev().map(Seen::json).find(|m| m["To"] == to).unwrap_or_default()
    }
    /// The token of an invitation: from the answer when it was shown, otherwise from the mail.
    pub async fn invited(&self, answer: &Value, email: &str) -> String {
        self.send_mail().await;
        let shown = answer["invite_url"].as_str().map(str::to_owned);
        let text = shown.unwrap_or_else(|| self.last_mail(email)["TextBody"].as_str().unwrap().to_owned());
        text.split_once("/invite#").expect("an invitation").1.split_whitespace().next().unwrap().to_owned()
    }
    pub async fn code_for(&self, email: &str) -> String {
        self.send_mail().await;
        self.last_mail(email)["TextBody"].as_str().unwrap().split('\n').next().unwrap().to_owned()
    }
    /// First start: the first administrator, signed in.
    pub async fn setup(&self) -> Person {
        let mut client = self.browser();
        let email = "root@echoes.test";
        let v = client
            .post("/setup", json!({"setup_token": SETUP_TOKEN, "organisation": "Test Office", "email": email, "display_name": "Root", "password": PASSWORD}))
            .await
            .ok();
        assert_eq!(v["next"], "email_code");
        let code = self.code_for(email).await;
        client.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
        Person::of(client, email).await
    }
    /// A new person who has accepted an invitation and signed in.
    pub async fn person(&self, root: &Person, name: &str) -> Person {
        let email = format!("{name}@echoes.test");
        let user = root.post("/users", json!({"email": email, "display_name": name})).await.ok();
        let link = root.post(&format!("/users/{}/invite", user["id"].as_str().unwrap()), json!({})).await.ok();
        let mut client = self.browser();
        let token = self.invited(&link, &email).await;
        let v = client.post("/auth/invite/accept", json!({"token": token, "password": PASSWORD})).await.ok();
        let code = self.code_for(&email).await;
        client.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
        Person::of(client, &email).await
    }
    /// Signs an existing account in with its password and an e-mailed code.
    pub async fn sign_in(&self, email: &str, password: &str) -> Person {
        let mut client = self.browser();
        let v = client.post("/auth/login", json!({"email": email, "password": password})).await.ok();
        let code = self.code_for(email).await;
        client.sign_in(json!({"ticket": v["ticket"], "code": code})).await;
        Person::of(client, email).await
    }
    pub async fn step_up(&self, person: &Person) -> Value {
        let v = person.post("/auth/step-up", json!({})).await.ok();
        // The one-minute wait between codes is tested on its own.
        let code = self.code_for(&person.email).await;
        json!({"ticket": v["ticket"], "code": code})
    }
    pub async fn sql(&self, sql: &str) -> u64 {
        sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&self.db).await.unwrap().rows_affected()
    }
    /// The columns of a table that can be written.
    pub async fn columns(&self, table: &str) -> String {
        self.text(&format!("SELECT string_agg(quote_ident(attname), ', ' ORDER BY attnum) FROM pg_attribute WHERE attrelid = 'public.{table}'::regclass AND attnum > 0 AND NOT attisdropped AND attgenerated = ''")).await
    }
    /// Changes evidence as someone who controls the database server could.
    pub async fn tamper(&self, sql: &str) {
        let mut conn = self.db.acquire().await.unwrap();
        sqlx::raw_sql("SET session_replication_role = replica").execute(&mut *conn).await.unwrap();
        assert!(sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *conn).await.unwrap().rows_affected() > 0, "{sql}");
        sqlx::raw_sql("SET session_replication_role = DEFAULT").execute(&mut *conn).await.unwrap();
    }
    pub async fn text(&self, sql: &str) -> String {
        sqlx::query_scalar(AssertSqlSafe(sql.to_owned())).fetch_one(&self.db).await.unwrap()
    }
    /// Runs the program itself with the settings of this installation.
    pub async fn program(&self, args: &[&str], without: &[&str]) -> (bool, String) {
        let vars = self.vars.iter().filter(|(k, v)| !v.is_empty() && !without.contains(&k.as_str()));
        let out = tokio::process::Command::new(env!("CARGO_BIN_EXE_echoes-api")).args(args).env_clear().envs(vars).output().await.unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
    pub async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(sql.to_owned())).fetch_one(&self.db).await.unwrap()
    }
    pub fn blob_path(&self, id: &str) -> std::path::PathBuf {
        self.state.blobs.path(id.parse().unwrap())
    }

    /// A department with one workspace, an administrator, an operator and a viewer.
    pub async fn office(&self, root: &Person, name: &str) -> Office {
        let d = root.post("/departments", json!({"name": name})).await.ok();
        let department = d["id"].as_str().unwrap().to_owned();
        let mut people = vec![];
        for role in ["admin", "operator", "viewer"] {
            let p = self.person(root, &format!("{role}-{}", name.to_lowercase())).await;
            // The platform names only the first administrator; from then on the department gives its own access.
            let by = people.first().unwrap_or(root);
            by.post("/grants", json!({"user_id": p.id, "scope": "department", "scope_id": department, "role": role})).await.ok();
            people.push(p);
        }
        let viewer = people.pop().unwrap();
        let operator = people.pop().unwrap();
        let admin = people.pop().unwrap();
        let w = admin.post("/workspaces", json!({"department_id": department, "name": format!("{name} cases"), "kind": "case"})).await.ok();
        Office { department, workspace: w["id"].as_str().unwrap().to_owned(), admin, operator, viewer }
    }

    /// One more administrator of a department.
    pub async fn admin_of(&self, root: &Person, office: &Office, name: &str) -> Person {
        let p = self.person(root, name).await;
        let grant = json!({"user_id": p.id, "scope": "department", "scope_id": office.department, "role": "admin"});
        office.admin.post("/grants", grant).await.ok();
        p
    }

    // The worker's side.
    pub async fn claim(&self, kinds: &[&str]) -> Option<Work> {
        let http = reqwest::Client::new();
        let r = http
            .post(format!("{}/internal/jobs/claim", self.internal))
            .bearer_auth(WORKER_SECRET)
            .json(&json!({"worker_id": "w1", "kinds": kinds}))
            .send()
            .await
            .unwrap();
        if r.status() == 204 {
            return None;
        }
        assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
        let v: Value = r.json().await.unwrap();
        Some(Work {
            http,
            base: self.internal.clone(),
            token: v["token"].as_str().unwrap().into(),
            job: v["job"].clone(),
            context: v["context"].clone(),
        })
    }
    /// Adds a recording and plays the worker until its text is ready.
    pub async fn recording(&self, by: &Person, workspace: &str, title: &str, classification: &str) -> String {
        let item = by.upload(workspace, title, classification, b"RIFFdata of a recording").await.ok();
        let id = item["id"].as_str().unwrap().to_owned();
        self.transcribed(&id).await;
        id
    }
    pub async fn transcribed(&self, item: &str) {
        self.transcribed_with(item, json!([])).await;
    }
    pub async fn transcribed_with(&self, item: &str, warnings: Value) {
        let work = self.claim(&["ingest_media"]).await.expect("a job is waiting");
        assert_eq!(work.context["item"]["id"], item);
        let call =
            work.transcribe(json!({"start_ms": 0, "duration_ms": 4000, "language_hints": [], "diarize": true, "pass": "primary"})).await;
        assert_eq!(call.0, 200, "{}", call.1);
        let playback = work.blob("playback", b"playback bytes").await;
        let words =
            |list: &[(&str, i64)]| list.iter().map(|(t, s)| json!({"t": t, "s": s, "e": s + 300, "d": *t == "invois"})).collect::<Vec<_>>();
        let segment = |start: i64, speaker: &str, text: &str| {
            let w: Vec<(&str, i64)> = text.split(' ').enumerate().map(|(i, t)| (t, start + i as i64 * 400)).collect();
            json!({"start_ms": start, "end_ms": start + 1900, "speaker": speaker, "language": "ms", "text": text, "words": words(&w), "flags": [], "model_call_id": call.1["model_call_id"]})
        };
        let result = json!({"duration_ms": 4000, "playback_blob_id": playback, "peaks": [0.1, 0.9], "step_ms": 50, "languages": ["ms"], "warnings": warnings,
            "segments": [segment(0, "Speaker 1", "bila anda bayar invois"), segment(2000, "Speaker 2", "pada bulan Mac lalu")]});
        assert_eq!(work.result(result).await.0, 204);
    }
}
pub struct Office {
    pub department: String,
    pub workspace: String,
    pub admin: Person,
    pub operator: Person,
    pub viewer: Person,
}

pub struct Work {
    http: reqwest::Client,
    base: String,
    pub token: String,
    pub job: Value,
    pub context: Value,
}
impl Work {
    async fn answer(r: reqwest::RequestBuilder) -> (u16, Value) {
        let r = r.send().await.unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or_default())
    }
    pub async fn call(&self, path: &str, body: Value) -> (u16, Value) {
        Self::answer(self.http.post(format!("{}/internal/job/{path}", self.base)).bearer_auth(&self.token).json(&body)).await
    }
    pub async fn result(&self, body: Value) -> (u16, Value) {
        self.call("result", body).await
    }
    pub async fn blob(&self, kind: &str, data: &[u8]) -> Value {
        let mime = if kind == "playback" { "audio/mp4" } else { "application/octet-stream" };
        let (status, v) = self.blob_as(kind, mime, data).await;
        assert_eq!(status, 200, "{v}");
        v["id"].clone()
    }
    pub async fn blob_as(&self, kind: &str, mime: &str, data: &[u8]) -> (u16, Value) {
        let url = format!("{}/internal/job/blobs?kind={kind}&name=file.bin&mime={mime}", self.base);
        Self::answer(self.http.post(url).bearer_auth(&self.token).body(data.to_vec())).await
    }
    pub async fn fetch(&self, id: &str) -> (u16, Bytes) {
        let r = self.http.get(format!("{}/internal/job/blobs/{id}", self.base)).bearer_auth(&self.token).send().await.unwrap();
        (r.status().as_u16(), r.bytes().await.unwrap())
    }
    pub async fn transcribe(&self, meta: Value) -> (u16, Value) {
        let form = reqwest::multipart::Form::new()
            .text("meta", meta.to_string())
            .part("audio", reqwest::multipart::Part::bytes(b"fLaC audio".to_vec()));
        Self::answer(self.http.post(format!("{}/internal/job/transcribe", self.base)).bearer_auth(&self.token).multipart(form)).await
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
    what: String,
}
impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    #[track_caller]
    pub fn ok(self) -> Value {
        assert!((200..300).contains(&self.status), "{} answered {}: {}", self.what, self.status, String::from_utf8_lossy(&self.body));
        self.json()
    }
    /// The bytes of a file. An answer that says why there is none is not a file.
    #[track_caller]
    pub fn file(self) -> Vec<u8> {
        assert_eq!(self.status, 200, "{} answered: {}", self.what, String::from_utf8_lossy(&self.body));
        self.body.to_vec()
    }
    #[track_caller]
    pub fn refused(self, status: u16, code: &str) {
        let v = self.json();
        assert_eq!((self.status, v["error"]["code"].as_str().unwrap_or("")), (status, code), "{}: {v}", self.what);
        assert_eq!(v["error"]["request_id"].as_str(), self.headers.get("x-request-id").and_then(|h| h.to_str().ok()));
    }
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
    }
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    pub base: String,
    pub cookie: Option<String>,
    /// What says that somebody has signed in with this browser before.
    pub device: Option<String>,
    pub bearer: Option<String>,
    pub ip: String,
    document: Arc<Value>,
    routes: Arc<Vec<(String, String, Vec<String>)>>,
    db: PgPool,
}
impl Client {
    /// Adds what a page that has just read everything would send about the things that a request refers to. A test about that
    /// writes the names itself, or uses as_it_is.
    async fn seen(&self, method: &str, path: &str, mut body: Value) -> Value {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let read = async |sql: &str, id: &str| -> Value {
            let Ok(id) = id.parse::<Uuid>() else { return Value::Null };
            sqlx::query_scalar(AssertSqlSafe(sql.to_owned())).bind(id).fetch_optional(&self.db).await.unwrap().flatten().unwrap_or_default()
        };
        let revision = "SELECT to_jsonb(revision) FROM segments WHERE id = $1";
        let speakers = async |item: &str| match item.parse() {
            Ok(id) => echoes_api::content::seen::speakers(&mut self.db.acquire().await.unwrap(), id).await.unwrap(),
            Err(_) => HashMap::new(),
        };
        if let ("PUT", ["items", item, "speakers"], Some(list)) = (method, &parts[..], body.as_array_mut()) {
            let numbers = speakers(item).await;
            for s in list.iter_mut().filter(|s| s["expected_revision"].is_null()) {
                s["expected_revision"] = numbers.get(s["label"].as_str().unwrap_or("")).copied().unwrap_or(0).into();
            }
            return body;
        }
        if !body.is_object() {
            return body;
        }
        let places = "SELECT jsonb_object_agg(s.id, s.revision) FROM statements t JOIN items i ON i.id = t.item_id JOIN segments s ON s.item_id = i.id
            AND s.generation = i.generation AND s.merged_into IS NULL WHERE t.id = $1";
        let signed = "SELECT to_jsonb((SELECT count(*) FROM signatures g WHERE g.statement_id = t.id AND g.version = t.version)) FROM statements t WHERE id = $1";
        let next = "SELECT to_jsonb(n) FROM segments s JOIN items i ON i.id = s.item_id JOIN segments n ON n.item_id = s.item_id AND n.generation = i.generation
            AND n.merged_into IS NULL AND n.idx > s.idx WHERE s.id = $1 ORDER BY n.idx LIMIT 1";
        let or = |v: Value, other: Value| if v.is_null() { other } else { v };
        let more: Vec<(&str, Value)> = match (method, &parts[..]) {
            ("PATCH", ["renditions", _, "segments", segment]) => {
                vec![("expected_source_revision", or(read(revision, segment).await, 1.into()))]
            }
            ("PATCH", ["segments", segment]) if body["speaker"].is_string() => {
                let item = read("SELECT to_jsonb(item_id) FROM segments WHERE id = $1", segment).await;
                let numbers = speakers(item.as_str().unwrap_or("")).await;
                vec![("expected_speaker_revision", numbers.get(body["speaker"].as_str().unwrap()).copied().unwrap_or(0).into())]
            }
            ("POST", ["segments", segment, "merge-next"]) => {
                let v = read(next, segment).await;
                vec![
                    ("next_id", or(v["id"].clone(), Uuid::nil().to_string().into())),
                    ("expected_next_revision", or(v["revision"].clone(), 1.into())),
                ]
            }
            ("PUT", ["statements", s]) | ("POST", ["statements", s, "confirm-speaker"]) => {
                vec![("seen_segments", or(read(places, s).await, json!({})))]
            }
            ("POST", ["statements", s, "lock"]) => vec![("expected_signatures", or(read(signed, s).await, 0.into()))],
            ("POST", ["statements", s, "return"]) => vec![
                ("expected_signatures", or(read(signed, s).await, 0.into())),
                ("expected_version", or(read("SELECT to_jsonb(version) FROM statements WHERE id = $1", s).await, 1.into())),
            ],
            ("POST", ["items", item, "certify"]) => {
                let answered =
                    "SELECT jsonb_agg(id) FROM item_warnings WHERE item_id = $1 AND rendition_id IS NULL AND acknowledged_at IS NOT NULL";
                vec![("warnings_read", or(read(answered, item).await, json!([])))]
            }
            ("POST", ["items", item, "reopen"]) => {
                let open = read("SELECT to_jsonb(id) FROM certifications WHERE item_id = $1 AND reopened_at IS NULL", item).await;
                vec![("expected_certification_id", or(open, Uuid::nil().to_string().into()))]
            }
            ("POST", ["items", item, "dispose"]) => {
                let id = read("SELECT to_jsonb(id) FROM items WHERE id = $1", item).await;
                let state = match id.as_str().and_then(|id| id.parse().ok()) {
                    Some(id) => echoes_api::content::seen::state(&mut self.db.acquire().await.unwrap(), id).await.unwrap(),
                    None => String::new(),
                };
                vec![("expected_state", state.into())]
            }
            _ => vec![],
        };
        for (name, value) in more {
            if body.get(name).is_none() {
                body[name] = value;
            }
        }
        body
    }
    /// Sends exactly this.
    pub async fn as_it_is(&self, method: &str, path: &str, body: Value) -> Reply {
        self.send(self.request(method, path).json(&body)).await
    }
    pub fn request(&self, method: &str, path: &str) -> reqwest::RequestBuilder {
        let url = if path.starts_with("//") {
            format!("{}{}", self.base.trim_end_matches("/api/v1"), &path[1..])
        } else {
            format!("{}{path}", self.base)
        };
        let mut r = self.http.request(method.parse().unwrap(), url).header("x-forwarded-for", &self.ip);
        let device = self.device.as_ref().filter(|_| path.starts_with("/auth/"));
        let cookies: Vec<&str> = self.cookie.iter().chain(device).map(String::as_str).collect();
        if !cookies.is_empty() {
            r = r.header("cookie", cookies.join("; "));
        }
        match &self.bearer {
            Some(b) => r.bearer_auth(b),
            None => r.header("x-echoes", "1"),
        }
    }
    pub async fn send(&self, r: reqwest::RequestBuilder) -> Reply {
        let request = r.build().unwrap();
        let (method, path) = (request.method().to_string(), request.url().path().to_owned());
        let r = self.http.execute(request).await.unwrap();
        let (status, headers) = (r.status().as_u16(), r.headers().clone());
        let body = r.bytes().await.unwrap_or_default();
        let reply = Reply { status, headers, body, what: format!("{method} {path}") };
        self.check(&method, &path, &reply);
        reply
    }
    pub async fn get(&self, path: &str) -> Reply {
        self.send(self.request("GET", path)).await
    }
    pub async fn post(&self, path: &str, body: Value) -> Reply {
        self.as_it_is("POST", path, self.seen("POST", path, body).await).await
    }
    pub async fn put(&self, path: &str, body: Value) -> Reply {
        self.as_it_is("PUT", path, self.seen("PUT", path, body).await).await
    }
    pub async fn patch(&self, path: &str, body: Value) -> Reply {
        self.as_it_is("PATCH", path, self.seen("PATCH", path, body).await).await
    }
    pub async fn delete(&self, path: &str) -> Reply {
        self.send(self.request("DELETE", path)).await
    }
    pub async fn sign_in(&mut self, body: Value) {
        let r = self.post("/auth/code", body).await;
        assert_eq!(r.status, 200, "{}", r.json());
        let set = r.header("set-cookie");
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("Secure"), "{set}");
        self.take_cookies(&r);
    }
    pub fn take_cookies(&mut self, r: &Reply) {
        for set in r.headers.get_all("set-cookie") {
            let one = set.to_str().unwrap().split(';').next().unwrap().to_owned();
            let kept = if one.starts_with("echoes_device=") { &mut self.device } else { &mut self.cookie };
            *kept = Some(one);
        }
    }
    pub async fn upload(&self, workspace: &str, title: &str, classification: &str, data: &[u8]) -> Reply {
        self.upload_as(workspace, title, classification, "interview.wav", data).await
    }
    pub async fn upload_as(&self, workspace: &str, title: &str, classification: &str, name: &str, data: &[u8]) -> Reply {
        let form = reqwest::multipart::Form::new()
            .text("workspace_id", workspace.to_owned())
            .text("title", title.to_owned())
            .text("classification", classification.to_owned())
            .part("file", reqwest::multipart::Part::bytes(data.to_vec()).file_name(name.to_owned()));
        self.send(self.request("POST", "/items").multipart(form)).await
    }

    /// Compares an answer with what the OpenAPI document promises, and notes that the route was used.
    fn check(&self, method: &str, path: &str, reply: &Reply) {
        if !path.starts_with("/api/v1/") {
            return;
        }
        let parts: Vec<&str> = path.split('/').collect();
        let known = self
            .routes
            .iter()
            .find(|(m, _, t)| m == method && t.len() == parts.len() && t.iter().zip(&parts).all(|(t, p)| t.starts_with('{') || t == p));
        let json = reply.header("content-type").starts_with("application/json");
        if reply.status >= 400 {
            assert!(json || reply.status == 416, "{method} {path} answered {} without JSON", reply.status);
            return;
        }
        let Some((_, template, _)) = known else { panic!("{method} {path} is not in the OpenAPI document") };
        let responses = &self.document["paths"][template][method.to_lowercase()]["responses"];
        let promised = &responses[reply.status.to_string()];
        if reply.status != 206 && reply.status != 302 && reply.status != 303 {
            assert!(promised.is_object(), "{method} {template} answered {}, which is not documented", reply.status);
        }
        let schema = &promised["content"]["application/json"]["schema"];
        if json && schema.is_object() {
            let mut problems = vec![];
            fits(&self.document, schema, &reply.json(), "", &mut problems);
            assert!(problems.is_empty(), "{method} {template} does not have the documented shape: {problems:?}\n{}", reply.json());
        }
        let file = concat!(env!("CARGO_TARGET_TMPDIR"), "/routes-used.txt");
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(file) {
            let _ = writeln!(f, "{method} {template}");
        }
    }
}

fn fits(document: &Value, schema: &Value, v: &Value, at: &str, problems: &mut Vec<String>) {
    if let Some(name) = schema["$ref"].as_str() {
        let name = name.rsplit('/').next().unwrap();
        return fits(document, &document["components"]["schemas"][name], v, at, problems);
    }
    if let Some(any) = schema["oneOf"].as_array() {
        let tried = any.iter().map(|s| {
            let mut found = vec![];
            fits(document, s, v, at, &mut found);
            found
        });
        // The one that comes closest says most about what is wrong.
        return problems.extend(tried.min_by_key(Vec::len).unwrap_or_default());
    }
    if let Some(any) = schema["anyOf"].as_array() {
        if v.is_null() {
            return;
        }
        return fits(document, &any[0], v, at, problems);
    }
    if let Some(list) = schema["enum"].as_array() {
        if !list.contains(v) {
            problems.push(format!("{at}: {v} is not one of {list:?}"));
        }
        return;
    }
    if !schema["const"].is_null() && schema["const"] != *v {
        problems.push(format!("{at}: {v} is not {}", schema["const"]));
    }
    let right = match schema["type"].as_str() {
        Some("object") => {
            for name in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if v.get(name).is_none() {
                    problems.push(format!("{at}.{name} is missing"));
                }
            }
            for (name, inner) in schema["properties"].as_object().into_iter().flatten() {
                if let Some(value) = v.get(name) {
                    fits(document, inner, value, &format!("{at}.{name}"), problems);
                }
            }
            v.is_object()
        }
        Some("array") => {
            for (i, value) in v.as_array().into_iter().flatten().enumerate() {
                fits(document, &schema["items"], value, &format!("{at}[{i}]"), problems);
            }
            v.is_array()
        }
        Some("string") => match schema["format"].as_str() {
            Some("uuid") => v.as_str().is_some_and(|s| s.parse::<Uuid>().is_ok()),
            Some("date-time") => {
                v.as_str().is_some_and(|s| time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).is_ok())
            }
            _ => v.is_string(),
        },
        Some("integer") => v.is_i64() || v.is_u64(),
        Some("number") => v.is_number(),
        Some("boolean") => v.is_boolean(),
        _ => true,
    };
    if !right {
        problems.push(format!("{at}: {v} is not {}", schema["type"]));
    }
}

#[derive(Clone)]
pub struct Person {
    pub client: Client,
    pub id: String,
    pub email: String,
}
impl std::ops::Deref for Person {
    type Target = Client;
    fn deref(&self) -> &Client {
        &self.client
    }
}
impl Person {
    /// Signs a statement. A witness or an interpreter gets the device first, and the officer takes it back afterwards.
    pub async fn sign(&self, statement: &str, version: i64, role: &str) {
        let handed_over = role != "officer";
        if handed_over {
            let start = json!({"statement_id": statement, "expected_version": version, "role": role});
            self.post("/me/handover", start).await.ok();
        }
        self.post(&format!("/statements/{statement}/sign"), crate::handover::signature(role, version)).await.ok();
        if handed_over {
            assert_eq!(self.post("/me/handover/end", json!({"password": PASSWORD})).await.status, 204);
        }
    }
    /// Certifies the transcript as it is now.
    pub async fn certify(&self, item: &str) -> Reply {
        let v = self.get(&format!("/items/{item}/segments")).await.ok();
        self.post(&format!("/items/{item}/certify"), certify_body(&v)).await
    }
    async fn of(client: Client, email: &str) -> Self {
        let me = client.get("/me").await.ok();
        Self { id: me["user"]["id"].as_str().unwrap().into(), email: email.into(), client }
    }
}

/// Certifies what was read, with every word still in dispute.
pub fn certify_body(read: &Value) -> Value {
    let words = read["items"].as_array().unwrap().iter().flat_map(|s| s["words"].as_array().unwrap());
    let marks = words.filter(|w| w["d"] == true).count();
    let mut body = json!({"expected_transcript_version": read["transcript_version"]});
    if marks > 0 {
        body["accept_open_marks"] = marks.into();
        body["note"] = "The words in dispute do not matter here".into();
    }
    body
}

/// What an authenticator app shows for this secret, `steps` half minutes from now.
pub fn totp(secret: &str, steps: i64) -> String {
    let raw = data_encoding::BASE32_NOPAD.decode(secret.replace(' ', "").as_bytes()).unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    auth::totp::code_at(&raw, auth::totp::step_at(now) + steps)
}
pub fn sha256(data: &[u8]) -> String {
    echoes_api::crypto::sha256_hex(data)
}

pub async fn with_picture(site: &Site, operator: &Person, workspace: &str, tag: &str) -> (String, String) {
    with_extra_pictures(site, operator, workspace, tag, vec![]).await
}

pub async fn with_extra_pictures(site: &Site, operator: &Person, workspace: &str, tag: &str, extra: Vec<Value>) -> (String, String) {
    let made = operator.upload_as(workspace, tag, "internal", "photo.png", format!("photo {tag}").as_bytes()).await.ok();
    let item = made["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["ingest_document"]).await.unwrap();
    assert_eq!(work.result(json!({"segments":[],"warnings":[{"code":"no_words_found","serious":true}]})).await.0, 204);
    let work = site.claim(&["describe_pictures"]).await.unwrap();
    assert_eq!(work.context["language"], "en");
    let call = work
        .call(
            "generate",
            json!({"purpose":"describe_picture","input":{"mime":"image/png","image_base64":crate::handover::PNG,"language":"en"}}),
        )
        .await;
    assert_eq!(call.0, 200, "{call:?}");
    let blob = work.blob_as("picture", "image/png", b"clean picture").await;
    assert_eq!(blob.0, 200, "{blob:?}");
    let mut entries = vec![
        json!({"places":["page1"],"blob_id":blob.1["id"],"model_call_id":call.1["model_call_id"],"outcome":"described","title":"A vehicle","description":"A blue van.","width":10,"height":10}),
    ];
    entries.extend(extra);
    let result = work.result(json!({"tiny":1,"pictures":entries})).await;
    assert_eq!(result.0, 204, "{result:?}");
    let set = operator.get(&format!("/items/{item}/pictures")).await.ok();
    assert_eq!(set["unreviewed"], 1);
    (item, set["items"][0]["id"].as_str().unwrap().to_owned())
}
