//! Every route asked by every kind of person, about objects of their own and of others. What they should get is written
//! down in access.txt, which follows CONTRACT.md and not the program.

use crate::common::*;
use crate::packs::{ask, deliver};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

const TABLE: &str = include_str!("access.txt");
const SCOPES: [&str; 7] =
    ["items:read", "items:write", "transcripts:read", "renditions:write", "exports:read", "reports:read", "audit:read"];
/// The people of the table, in the order of its columns.
const PEOPLE: [&str; 10] = ["none", "pv", "po", "pa", "dv", "do", "da", "wv", "wo", "wa"];
type Objects = HashMap<&'static str, String>;

struct Line {
    text: String,
    method: String,
    path: String,
    /// The object whose id an answer holds when the table says "l".
    subject: Option<String>,
    open: bool,
    handover: bool,
    key: String,
    cells: Vec<char>,
    other: Option<char>,
    body: String,
}
impl Line {
    fn parse(line: &str) -> Self {
        let (head, body) = line.split_once(" | ").unwrap_or((line, ""));
        let mut words = head.split_whitespace();
        let (method, asked) = (words.next().unwrap().to_owned(), words.next().unwrap());
        let (path, subject) = target(asked);
        let mut l = Line {
            text: head.split_whitespace().take(2).collect::<Vec<_>>().join(" "),
            method,
            path,
            subject,
            open: false,
            handover: false,
            key: "no".into(),
            cells: vec![],
            other: None,
            body: body.trim().to_owned(),
        };
        for (at, word) in words.enumerate() {
            match word {
                "open" => l.open = true,
                "handover" => l.handover = true,
                _ if word.starts_with("other=") => l.other = word.chars().last(),
                _ if at == 0 => l.key = word.to_owned(),
                _ => l.cells.extend(word.chars()),
            }
        }
        assert!(l.open || l.cells.len() == PEOPLE.len(), "{line}: ten answers are needed");
        l
    }
    fn names(&self) -> BTreeSet<String> {
        placeholders(&format!("{} {}", self.path, self.body)).into_iter().chain(self.subject.clone()).collect()
    }
}
/// The path without "for=", and the object that this names. Without it the first object in the path.
fn target(asked: &str) -> (String, Option<String>) {
    let Some(at) = asked.find("for=") else {
        return (asked.to_owned(), placeholders(asked).into_iter().next());
    };
    let subject = asked[at + 5..].trim_end_matches('}').to_owned();
    (asked[..at - 1].to_owned(), Some(subject))
}
fn placeholders(text: &str) -> Vec<String> {
    let inside = text.split('{').skip(1).filter_map(|rest| rest.split_once('}')).map(|(name, _)| name);
    inside
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.'))
        .map(str::to_owned)
        .collect()
}
fn lines() -> Vec<Line> {
    TABLE.lines().filter(|l| !l.trim().is_empty() && !l.starts_with(['#']) && !l.starts_with("mixed ")).map(Line::parse).collect()
}
fn filled(text: &str, find: impl Fn(&str) -> String) -> String {
    placeholders(text).iter().fold(text.to_owned(), |t, name| t.replace(&format!("{{{name}}}"), &find(name)))
}

async fn send(c: &Client, method: &str, path: &str, body: &str, objects: &Objects) -> Reply {
    let r = c.request(method, path);
    let r = match body {
        "" => r,
        "raw" => r.header("x-part-sha256", sha256(b"0123456789")).body("0123456789"),
        "form" => r.multipart(
            reqwest::multipart::Form::new()
                .text("workspace_id", objects["workspace"].clone())
                .text("classification", "internal")
                .part("file", reqwest::multipart::Part::bytes(b"RIFF".to_vec()).file_name("a.wav")),
        ),
        json => r.header("content-type", "application/json").body(json.to_owned()),
    };
    c.send(r).await
}
/// The answer in the letters of the table.
fn letter(r: &Reply, subject: Option<&String>) -> char {
    let code = r.json()["error"]["code"].as_str().unwrap_or("").to_owned();
    match (r.status, code.as_str()) {
        (401, "unauthenticated") => '1',
        (404, "not_found") => '4',
        // Asked only of those who may.
        (403, "step_up_required" | "invalid_code" | "wrong_password" | "host_not_allowed" | "policy_denied") => '+',
        (403, _) => '3',
        (200, _) if subject.is_some_and(|id| String::from_utf8_lossy(&r.body).contains(id.as_str())) => 'l',
        (200, _) if subject.is_some() => '-',
        (429 | 500.., _) => '!',
        _ => '+',
    }
}
fn fits(expected: char, got: char) -> bool {
    expected == got || (expected == '+' && matches!(got, 'l' | '-'))
}

/// One of everything in a workspace.
async fn objects(site: &Site, root: &Person, office: &Office, workspace: &str, tag: &str) -> Objects {
    let (admin, operator) = (&office.admin, &office.operator);
    let id = |v: Value| v["id"].as_str().unwrap_or_else(|| panic!("no id in {v}")).to_owned();
    let mut o: Objects =
        HashMap::from([("department", office.department.clone()), ("workspace", workspace.to_owned()), ("n", "0".to_owned())]);
    let (_, picture) = with_picture(site, operator, workspace, tag).await;
    o.insert("picture", picture);
    let data = format!("RIFF a recording {tag}");
    o.insert("sha256", sha256(data.as_bytes()));
    o.insert("png", crate::handover::PNG.to_owned());
    let item = id(operator.upload(workspace, &format!("Title {tag}"), "internal", data.as_bytes()).await.ok());
    site.transcribed_with(&item, json!([{"code": "media_damaged", "serious": true}])).await;
    o.insert("warning", site.text(&format!("SELECT id::text FROM item_warnings WHERE item_id = '{item}'")).await);
    let segments = operator.get(&format!("/items/{item}/segments")).await.ok()["items"].clone();
    let segment = id(segments[0].clone());

    let made = id(operator.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok());
    let work = site.claim(&["translate"]).await.unwrap();
    let ask_model = json!({"purpose": "translate", "input": {"target_language": "en", "segments": [{"id": "s1", "text": "bayar invois"}]}});
    let call = work.call("generate", ask_model).await;
    assert_eq!(call.0, 200, "{}", call.1);
    let lines: Vec<Value> = segments
        .as_array()
        .unwrap()
        .iter()
        .map(|s| json!({"segment_id": s["id"], "text": "when", "model_call_id": call.1["model_call_id"]}))
        .collect();
    let done = work.result(json!({"segments": lines})).await;
    assert_eq!(done.0, 204, "{}", done.1);
    let translated = uuid::Uuid::new_v4().to_string();
    site.sql(&format!(
        "INSERT INTO renditions (id, department_id, item_id, kind, language, status, source_version, blob_id, created_by)
         SELECT '{translated}', r.department_id, r.item_id, 'translated_file', 'en', 'done', r.source_version, i.playback_blob_id, r.created_by
         FROM renditions r JOIN items i ON i.id = r.item_id WHERE r.id = '{made}'"
    ))
    .await;
    o.extend([("line", segment.clone()), ("rendition", made), ("translated", translated)]);

    let new = json!({"department_id": office.department, "name": format!("Form {tag}"), "language": "en", "style": "qa", "header_fields": [{"key": "place", "label": "Place", "required": true}], "opening": "", "closing": ""});
    let template = id(admin.post("/templates", new).await.ok());
    let make = json!({"template_id": template, "language": "en"});
    let statement = id(operator.post(&format!("/items/{item}/statements"), make.clone()).await.ok());
    let draft = id(operator.post(&format!("/items/{item}/statements"), make).await.ok());
    let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}]);
    let path = format!("/statements/{statement}");
    operator.put(&path, json!({"header": {"place": "here"}, "blocks": blocks, "expected_version": 1})).await.ok();
    operator.post(&format!("{path}/submit"), json!({"expected_version": 2})).await.ok();
    let read = json!({"expected_version": 2, "language": "ms", "method": "self_read", "corrections": [], "confirmed": true});
    operator.post(&format!("{path}/readback"), read).await.ok();
    o.extend([("template", template), ("statement", statement), ("draft", draft), ("segment", segment)]);

    let export = id(admin.post(&format!("/items/{item}/exports"), json!({"format": "docx"})).await.ok());
    let work = site.claim(&["export"]).await.unwrap();
    let blob = work.blob("export", b"PK").await;
    assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    let pack = ask(admin, &item).await;
    let packed = deliver(&site.claim(&["export"]).await.unwrap()).await;
    assert_eq!(packed.0, 204, "{}", packed.1);
    let start = json!({"workspace_id": workspace, "filename": "a.wav", "size": 10, "classification": "internal"});
    let upload = id(operator.post("/uploads", start).await.ok());
    o.extend([("export", export), ("pack", pack), ("upload", upload), ("item", item)]);
    let new = json!({"workspace_id": workspace, "name": "x", "classification": "internal", "files": [{"filename": "a.wav", "size": 10}]});
    let batch = id(operator.post("/batches", new).await.ok());
    o.insert("batchfile", id(operator.get(&format!("/batches/{batch}/files")).await.ok()["items"][0].clone()));
    o.insert("batch", batch);

    let member = site.person(root, &format!("member-{tag}")).await;
    let d = &office.department;
    let grant = json!({"user_id": member.id, "scope": "department", "scope_id": d, "role": "viewer"});
    o.insert("grant", id(admin.post("/grants", grant).await.ok()));
    o.insert("session", site.text(&format!("SELECT id::text FROM sessions WHERE user_id = '{}'", member.id)).await);
    o.insert("member", member.id.clone());
    let rule = json!({"group": format!("group-{tag}"), "scope": "department", "scope_id": d, "role": "viewer"});
    o.insert("rule", id(root.post("/oidc-rules", rule).await.ok()));
    let hook = json!({"department_id": d, "url": "https://hooks.example.com/x", "events": ["item.certified"]});
    o.insert("hook", id(admin.post("/webhooks", hook).await.ok()));
    let term = json!({"department_id": d, "term": format!("invois {tag}"), "language": "ms"});
    o.insert("term", id(operator.post("/glossary", term).await.ok()));
    let account = id(root.post("/service-accounts", json!({"name": format!("System {tag}"), "description": "test"})).await.ok());
    admin.post("/grants", json!({"user_id": account, "scope": "department", "scope_id": d, "role": "viewer"})).await.ok();
    admin.post("/reports/usage_and_cost/run", json!({"department_id": d, "format": "csv"})).await.ok();
    o.insert("run", id(admin.get("/reports/runs").await.ok()["items"][0].clone()));
    let schedule = json!({"kind": "usage_and_cost", "params": {"department_id": d}, "cadence": "weekly", "format": "csv"});
    o.insert("schedule", id(admin.post("/reports/schedules", schedule).await.ok()));

    // What needs a mishap or a second person.
    let keeper = site.text("SELECT id::text FROM users WHERE email = 'keeper@echoes.test'").await;
    for (name, sql) in [
        (
            "key",
            "INSERT INTO service_keys (id, user_id, name, prefix, key_hash, scopes, expires_at) VALUES ('{id}', '{account}', 'k', 'ech_x', decode(md5('{id}'), 'hex'), '{items:read}', now() + interval '1 day')",
        ),
        (
            "alert",
            "INSERT INTO alerts (id, department_id, kind, dedupe, severity, message) VALUES ('{id}', '{department}', 'queue_stalled', '{id}', 'warning', 'x')",
        ),
        (
            "restoration",
            "INSERT INTO access_suspensions (id, user_id, department_id, reason, reset_by) VALUES ('{id}', '{member}', '{department}', 'mfa_reset', '{keeper}')",
        ),
        (
            "proposal",
            "INSERT INTO admin_proposals (id, department_id, user_id, reason, proposed_by) SELECT '{id}', '{department}', '{member}', 'x', '{keeper}' WHERE NOT EXISTS (SELECT 1 FROM admin_proposals WHERE department_id = '{department}')",
        ),
        (
            "glass",
            "INSERT INTO break_glass (id, user_id, department_id, reason, expires_at) VALUES ('{id}', '{keeper}', '{department}', 'The officer on duty cannot be reached', now() + interval '1 hour')",
        ),
        (
            "offer",
            "INSERT INTO access_offers (id, email, scope, department_id, role, offered_by, expires_at, waits_since)
             SELECT '{id}', email, 'department', '{department}', 'viewer', '{keeper}', now() + interval '1 day', now() FROM users WHERE id = '{keeper}'",
        ),
    ] {
        let new = uuid::Uuid::new_v4().to_string();
        let sql = sql
            .replace("{id}", &new)
            .replace("{account}", &account)
            .replace("{department}", d)
            .replace("{member}", &member.id)
            .replace("{keeper}", &keeper);
        site.sql(&sql).await;
        o.insert(name, new);
    }
    o.insert("account", account);
    o
}

/// Copies of all tables, to undo what an allowed request did.
struct Kept(Vec<(String, String)>);
impl Kept {
    async fn new(site: &Site) -> Self {
        let sql = "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE' AND table_name <> '_sqlx_migrations'";
        let names: Vec<String> = sqlx::query_scalar(sql).fetch_all(&site.db).await.unwrap();
        let mut all = vec![];
        for t in names {
            let columns = site.columns(&t).await;
            all.push((t, columns));
        }
        let copies: String = all.iter().map(|(t, c)| format!("CREATE TABLE kept.{t} AS SELECT {c} FROM public.{t};")).collect();
        site.sql(&format!("CREATE SCHEMA kept; {copies}")).await;
        Self(all)
    }
    async fn put_back(&self, site: &Site) {
        let all: String = self
            .0
            .iter()
            .map(|(t, c)| format!("DELETE FROM public.{t}; INSERT INTO public.{t} ({c}) OVERRIDING SYSTEM VALUE SELECT * FROM kept.{t};"))
            .collect();
        site.sql(&format!("BEGIN; SET LOCAL session_replication_role = replica; {all} COMMIT")).await;
    }
}

struct Asked<'a> {
    site: &'a Site,
    kept: Kept,
    /// Of the own workspace, of another one of the department, of another department.
    sets: [Objects; 3],
    /// The e-mail addresses that each person may see: those of the people whose access they manage, and their own.
    addresses: HashMap<String, BTreeSet<String>>,
    wrong: Vec<String>,
    answers: usize,
}
impl Asked<'_> {
    async fn ask(&mut self, who: &str, c: &Client, line: &Line, set: usize) -> (char, Reply) {
        let objects = &self.sets[set];
        let find = |name: &str| objects.get(name).unwrap_or_else(|| panic!("{}: no {name}", line.text)).clone();
        let (path, body) = (filled(&line.path, find), filled(&line.body, find));
        let r = send(c, &line.method, &path, &body, objects).await;
        self.answers += 1;
        // The description of the interface is the same for everybody and says nothing about the installation.
        let kept = r.header("cache-control").contains("no-store") || line.path == "/openapi.json";
        assert!(kept, "{who} {}: an answer that may be kept", line.text);
        if line.method != "GET" && r.status < 400 {
            self.kept.put_back(self.site).await;
        }
        (letter(&r, line.subject.as_ref().and_then(|s| objects.get(s.as_str()))), r)
    }
    async fn expect(&mut self, who: &str, c: &Client, line: &Line, set: usize, expected: char) {
        let (got, r) = self.ask(who, c, line, set).await;
        let text = String::from_utf8_lossy(&r.body).into_owned();
        for found in text.split(|c: char| !c.is_ascii_alphanumeric() && !"@.-_".contains(c)).filter(|w| w.ends_with("@echoes.test")) {
            // Most of it is hidden, or it is the one that Echoes itself writes from, or that of somebody who was just given access.
            if found.starts_with('@') || found == "echoes@echoes.test" || (line.method == "POST" && line.path == "/grants") {
                continue;
            }
            if !line.body.contains(found) && !self.addresses.get(who).is_some_and(|known| known.contains(found)) {
                self.wrong.push(format!("{} asked by {who}: holds the address {found}", line.text));
            }
        }
        let same_for_none = expected == '4' && got == '3' && {
            let body = filled(&line.body, |_| uuid::Uuid::new_v4().to_string());
            let none = send(c, &line.method, &filled(&line.path, |_| uuid::Uuid::new_v4().to_string()), &body, &self.sets[set]).await;
            (none.status, &none.json()["error"]["code"]) == (r.status, &r.json()["error"]["code"])
        };
        if !fits(expected, got) && !same_for_none {
            let whose = ["own", "other workspace", "other department"][set];
            let said = String::from_utf8_lossy(&r.body).chars().take(160).collect::<String>();
            self.wrong.push(format!(
                "{} {} asked by {who} about {whose}: expected {expected}, got {got} ({} {said})",
                line.text, line.body, r.status
            ));
        }
    }
}

const OF_WORKSPACE: [&str; 18] = [
    "workspace",
    "item",
    "segment",
    "picture",
    "rendition",
    "translated",
    "line",
    "statement",
    "draft",
    "warning",
    "upload",
    "batch",
    "batchfile",
    "export",
    "pack",
    "sha256",
    "n",
    "session",
];
/// What somebody gets who has access to the objects of the first set only.
fn elsewhere(line: &Line, own: char) -> char {
    match (placeholders(&format!("{} {}", line.path, line.body)).is_empty(), own) {
        (true, 'l') => '-',
        (true, _) => own,
        (false, _) => line.other.unwrap_or(line.cells[0]),
    }
}

#[tokio::test]
async fn everybody_gets_what_the_contract_says_on_every_route() {
    let site = Site::new().await;
    let root = site.setup().await;
    root.patch("/settings/ai", json!({"webhooks_enabled": true, "webhook_hosts": ["hooks.example.com"]})).await.ok();
    site.person(&root, "keeper").await;
    let (a, b) = (site.office(&root, "Alpha").await, site.office(&root, "Beta").await);
    let second = json!({"department_id": a.department, "name": "Second case", "kind": "case"});
    let second = a.admin.post("/workspaces", second).await.ok()["id"].as_str().unwrap().to_owned();
    let sets = [
        objects(&site, &root, &a, &a.workspace, "one").await,
        objects(&site, &root, &a, &second, "two").await,
        objects(&site, &root, &b, &b.workspace, "three").await,
    ];
    // Another platform administrator than the one who set all this up and is administrator of nothing else.
    let mut people = vec![];
    for name in PEOPLE {
        let person = match name {
            "do" => site.sign_in(&a.operator.email, PASSWORD).await,
            "da" => site.sign_in(&a.admin.email, PASSWORD).await,
            _ => site.person(&root, name).await,
        };
        let role = match name.chars().last() {
            Some('v') => "viewer",
            Some('o') => "operator",
            _ => "admin",
        };
        let grant = match name.chars().next() {
            Some('p') => Some((&root, json!({"user_id": person.id, "scope": "platform", "role": role}))),
            Some('d') if name == "dv" => {
                Some((&a.admin, json!({"user_id": person.id, "scope": "department", "scope_id": a.department, "role": role})))
            }
            Some('w') => Some((&a.admin, json!({"user_id": person.id, "scope": "workspace", "scope_id": a.workspace, "role": role}))),
            _ => None,
        };
        if let Some((by, grant)) = grant {
            by.post("/grants", grant).await.ok();
        }
        people.push((name, person));
    }
    let gone = site.admin_of(&root, &a, "gone").await;
    gone.get(&format!("/items/{}", sets[0]["item"])).await.ok();
    let given = site.text(&format!("SELECT id::text FROM grants WHERE user_id = '{}'", gone.id)).await;
    assert!(a.admin.delete(&format!("/grants/{given}")).await.status < 300);
    let witness = site.person(&root, "officer").await;
    a.admin.post("/grants", json!({"user_id": witness.id, "scope": "department", "scope_id": a.department, "role": "operator"})).await.ok();
    witness.post("/me/handover", json!({"statement_id": sets[0]["statement"], "expected_version": 2, "role": "witness"})).await.ok();
    let key = crate::integration::system(&site, &root, &a, "admin", json!(["items:read"]), json!({})).await;

    // The stream of events never ends, so it stands apart. First, before the key has used up its requests.
    let line = lines().into_iter().find(|l| l.path == "/events").unwrap();
    let stream = async |c: &Client| c.request("GET", "/events").send().await.unwrap().status().as_u16();
    for (at, (name, person)) in people.iter().enumerate() {
        assert_eq!((stream(person).await, line.cells[at]), (200, '+'), "{name}");
    }
    assert_eq!((stream(&site.browser()).await, stream(&witness).await, stream(&key.client).await), (401, 403, 403));

    // Long enough an administrator to be the second person.
    site.sql(&format!("UPDATE grants SET created_at = now() - interval '5 days' WHERE user_id = '{}'", people[3].1.id)).await;
    let kept = Kept::new(&site).await;
    let mut addresses = HashMap::new();
    for (name, person) in &people {
        let managed = match *name {
            "pa" => "true".to_owned(),
            "da" => format!(
                "id IN (SELECT user_id FROM grants WHERE department_id = '{0}') OR email IN (SELECT email FROM access_offers WHERE department_id = '{0}')",
                a.department
            ),
            "wa" => format!("id IN (SELECT user_id FROM grants WHERE workspace_id = '{}')", a.workspace),
            _ => "false".to_owned(),
        };
        let sql = format!("SELECT email FROM users WHERE id = '{}' OR {managed}", person.id);
        let all: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_all(&site.db).await.unwrap();
        addresses.insert((*name).to_owned(), all.into_iter().collect());
    }
    addresses.insert("somebody whose access was taken away".into(), BTreeSet::from([gone.email.clone()]));
    let mut asked = Asked { site: &site, kept, sets, addresses, wrong: vec![], answers: 0 };
    for line in lines() {
        if line.path == "/events" {
            continue;
        }
        let nobody = site.browser();
        if line.open {
            let (_, first) = asked.ask("nobody", &nobody, &line, 0).await;
            let first = (first.status, first.json()["error"]["code"].clone());
            for (name, person) in &people {
                let (_, r) = asked.ask(name, person, &line, 0).await;
                let got = (r.status, r.json()["error"]["code"].clone());
                if got != first {
                    asked.wrong.push(format!("{}: {name} gets {got:?}, a stranger {first:?}", line.text));
                }
            }
            continue;
        }
        let names = line.names();
        let sets: Vec<usize> = match () {
            () if names.is_empty() => vec![0],
            () if names.iter().any(|n| OF_WORKSPACE.contains(&n.as_str())) => vec![0, 1, 2],
            () => vec![0, 2],
        };
        for set in sets {
            asked.expect("nobody", &nobody, &line, set, '1').await;
            for (at, (name, person)) in people.iter().enumerate() {
                let own = line.cells[at];
                let has = match name.chars().next() {
                    Some('w') => set == 0 || (set == 1 && line.path.contains("department_id={department}")),
                    Some('d') => set < 2,
                    _ => true,
                };
                let expected = match has {
                    // The department is theirs, an object of its other workspace is not.
                    true if set == 1 && name.starts_with('w') && own == 'l' => '-',
                    true => own,
                    false => elsewhere(&line, own),
                };
                asked.expect(name, person, &line, set, expected).await;
            }
            asked.expect("somebody whose access was taken away", &gone, &line, set, line.cells[0]).await;
            let (got, r) = asked.ask("witness", &witness, &line, set).await;
            let allowed = line.handover && set == 0;
            if allowed != (got != '3') || (!allowed && r.json()["error"]["code"] != "handed_over") {
                asked.wrong.push(format!("{}: the witness gets {} {}", line.text, r.status, r.json()));
            }
            // The key.
            let (scope, follows) = line.key.split_once('=').unwrap_or((&line.key, ""));
            let admin = follows.chars().next().unwrap_or(line.cells[6]);
            let own = if set == 2 { elsewhere(&line, admin) } else { admin };
            let given = |scopes: Vec<&str>| {
                // A new id, too, so that the limit for one key does not stop the test.
                format!(
                    "UPDATE service_keys SET id = gen_random_uuid(), scopes = '{{{}}}' WHERE user_id = '{}'",
                    scopes.join(","),
                    key.account
                )
            };
            let others: Vec<&str> = SCOPES.into_iter().filter(|s| *s != scope).collect();
            site.sql(&given(others)).await;
            asked.expect("a key without the scope", &key.client, &line, set, '3').await;
            if scope != "no" {
                site.sql(&given(vec![scope])).await;
                asked.expect("a key with the scope", &key.client, &line, set, own).await;
            }
        }
    }
    let admin = &people[6].1;
    for text in TABLE.lines().filter_map(|l| l.strip_prefix("mixed ")) {
        let (head, body) = text.split_once(" | ").unwrap_or((text, ""));
        let [expected, method, path] = head.split_whitespace().collect::<Vec<_>>()[..] else { panic!("{text}") };
        let find = |name: &str| match name.split_once('.') {
            Some(("second", name)) => asked.sets[1][name].clone(),
            Some(("other", name)) => asked.sets[2][name].clone(),
            _ => asked.sets[0][name].clone(),
        };
        let (path, subject) = target(path);
        let r = send(admin, method, &filled(&path, find), &filled(body, find), &asked.sets[0]).await;
        let got = letter(&r, subject.map(|s| find(&s)).as_ref()).to_string();
        if got != expected && r.status.to_string() != expected {
            asked.wrong.push(format!("mixed {method} {path} {body}: expected {expected}, got {} {}", r.status, r.json()));
        }
        if method != "GET" && r.status < 400 {
            asked.kept.put_back(&site).await;
        }
    }
    eprintln!("{} answers compared", asked.answers);
    assert!(asked.wrong.is_empty(), "{} answers differ from the table:\n{}", asked.wrong.len(), asked.wrong.join("\n"));
}

/// Whether a path of the table is meant by a path of the OpenAPI document.
fn same(template: &str, path: &str) -> bool {
    let (t, p): (Vec<&str>, Vec<&str>) = (template.split('/').collect(), path.split('?').next().unwrap().split('/').collect());
    t.len() == p.len() && t.iter().zip(&p).all(|(t, p)| t == p || t.starts_with('{'))
}

#[tokio::test]
async fn no_route_is_without_an_expectation() {
    let site = Site::new().await;
    let document = site.browser().get("/openapi.json").await.ok();
    let mut routes: Vec<(String, String)> = vec![];
    for (path, methods) in document["paths"].as_object().unwrap() {
        routes.extend(methods.as_object().unwrap().keys().map(|m| (m.to_uppercase(), path.trim_start_matches("/api/v1").to_owned())));
    }
    for l in include_str!("routes.txt").lines().filter(|l| !l.trim().is_empty()) {
        let (methods, path) = l.split_once(' ').unwrap();
        routes.extend(methods.split('/').map(|m| (m.to_owned(), path.trim().to_owned())));
    }
    let lines = lines();
    // The most exact one: /items/url is not about an item with the id "url".
    let mut used = BTreeSet::new();
    for l in &lines {
        let mut fitting: Vec<&(String, String)> = routes.iter().filter(|(m, t)| *m == l.method && same(t, &l.path)).collect();
        fitting.sort_by_key(|(_, t)| t.matches('{').count());
        used.insert(fitting.first().unwrap_or_else(|| panic!("{} is no route", l.text)).to_owned());
    }
    let plain = |t: &str| t.split('/').map(|p| if p.starts_with('{') { "{}" } else { p }).collect::<Vec<_>>().join("/");
    let used: BTreeSet<(String, String)> = used.into_iter().map(|(m, t)| (m.clone(), plain(t))).collect();
    let missing: Vec<_> = routes.iter().filter(|(m, t)| !used.contains(&(m.clone(), plain(t)))).collect();
    assert!(missing.is_empty(), "not in tests/api/access.txt: {missing:?}");
}

/// Another website must not be able to change anything in the name of somebody who is signed in.
#[tokio::test]
async fn every_change_needs_our_header_and_our_origin() {
    let site = Site::new().await;
    let root = site.setup().await;
    let http = reqwest::Client::new();
    let cookie = root.client.cookie.clone().unwrap();
    let mut seen = 0;
    for l in lines().iter().filter(|l| l.method != "GET") {
        let path = filled(&l.path, |_| "00000000-0000-0000-0000-000000000001".to_owned());
        let ask = async |ours: bool, origin: Option<&str>| {
            let mut r = http.request(l.method.parse().unwrap(), format!("{}{path}", root.client.base)).header("cookie", &cookie);
            if let Some(origin) = origin {
                r = r.header("origin", origin);
            }
            if ours {
                r = r.header("x-echoes", "1");
            }
            let r = r.header("content-type", "application/json").body("{}").send().await.unwrap();
            assert!(r.headers()["cache-control"].to_str().unwrap().contains("no-store"), "{}", l.text);
            (r.status().as_u16(), r.json::<Value>().await.unwrap_or_default()["error"]["code"].as_str().unwrap_or("").to_owned())
        };
        let own = site.state.cfg.public_url.trim_end_matches('/').to_owned();
        let answers = [
            ask(false, Some(&own)).await,
            ask(false, None).await,
            ask(true, Some("https://elsewhere.example")).await,
            ask(true, Some("null")).await,
        ];
        // It comes from the provider, which signs what it sends. See section 26.
        if l.path == "/auth/oidc/backchannel-logout" {
            assert!(answers.iter().all(|a| a.1 != "csrf"), "{answers:?}");
            continue;
        }
        for a in answers {
            assert_eq!(a, (403, "csrf".to_owned()), "{}", l.text);
        }
        seen += 1;
    }
    assert!(seen > 80, "{seen}");
    // Origin is compared when it is sent. Not everything between a browser and Echoes passes it on.
    let r = http.patch(format!("{}/me", root.client.base)).header("cookie", &cookie).header("x-echoes", "1");
    let r = r.header("content-type", "application/json").body("{}").send().await.unwrap();
    assert_eq!(r.status(), 200);
}
