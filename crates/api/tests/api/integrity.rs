//! Every kind of record, changed, taken away and added past Echoes, and what each of those who judge it says to that. What they
//! should say is written down in integrity.txt, which follows CONTRACT section 34 and not the program. What they did say goes
//! to integrity.result.txt, in the same form and with every sentence.

use crate::common::*;
use crate::marks::Case;
use crate::packs::{ask, deliver};
use crate::records::{LOG_FAILED, NOT_ALL, RECORD_FAILED, Said, page, python, without_findings};
use echoes_api::content::ItemKey;
use echoes_api::crypto::canonical;
use serde_json::{Value, json};
use std::fmt::Write;

const TABLE: &str = include_str!("integrity.txt");
const RESULT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/api/integrity.result.txt");
const KINDS: [&str; 16] = [
    "statements",
    "blocks",
    "revisions",
    "certifications",
    "reopenings",
    "signatures",
    "read-backs",
    "handovers",
    "originals",
    "disposals",
    "packs",
    "custody",
    "speakers",
    "translations",
    "templates",
    "people",
];
const NOBODY: &str = "00000000-0000-4000-8000-000000000000";

struct Row {
    kind: String,
    change: String,
    want: Vec<String>,
    says: String,
    /// The tables that are put back, and what is done.
    done: String,
}
fn rows() -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    for line in TABLE.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        if let Some(done) = line.strip_prefix("    ") {
            out.last_mut().unwrap().done = done.trim().to_owned();
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        assert!(words.len() >= 9, "{line}: seven answers are needed");
        let own = |from: usize, to: usize| words[from..to].iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let says = words[9..].join(" ");
        out.push(Row { kind: words[0].into(), change: words[1].into(), want: own(2, 9), says, done: String::new() });
    }
    out
}
fn line(kind: &str, change: &str, answers: &[String], says: &str) -> String {
    let widths = [8, 6, 8, 6, 9, 9, 8];
    let cells: String = answers.iter().zip(widths).map(|(a, w)| format!("{a:<w$}")).collect();
    format!("{kind:<16}{change:<9}{cells}{says}").trim_end().to_owned()
}

/// The case of marks.rs, with a translation and a second item that was disposed of. Names stand for ids and sealed texts.
struct Scene {
    c: Case,
    names: Vec<(String, String)>,
}
impl Scene {
    async fn new() -> Self {
        let c = Case::new().await;
        let (site, admin, operator) = (&c.site, &c.a.admin, &c.a.operator);
        let ask = json!({"kind": "translation", "language": "en"});
        let translation = operator.post(&format!("/items/{}/renditions", c.item), ask).await.ok()["id"].as_str().unwrap().to_owned();
        let work = site.claim(&["translate"]).await.unwrap();
        let lines: Vec<Value> =
            work.context["segments"].as_array().unwrap().iter().map(|s| json!({"segment_id": s["id"], "text": "in March"})).collect();
        assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
        let disposed = site.recording(operator, &c.a.workspace, "Two", "internal").await;
        let path = format!("/items/{disposed}");
        admin.patch(&path, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
        let step = site.step_up(admin).await;
        admin.post(&format!("{path}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();

        let case = json!({"department_id": c.a.department, "name": "Another case", "kind": "case"});
        let case = admin.post("/workspaces", case).await.ok()["id"].as_str().unwrap().to_owned();
        let one = async |sql: &str| site.text(sql).await;
        let locked = &c.locked;
        let of = |table: &str, more: &str| format!("SELECT id::text FROM {table} WHERE statement_id = '{locked}'{more}");
        let segment = one("SELECT id::text FROM segments WHERE revision = 2").await;
        let signature = one(&of("signatures", " AND signer_role = 'witness'")).await;
        let readback = one(&of("readbacks", "")).await;
        let mut names = vec![
            ("item", c.item.clone()),
            ("locked", locked.clone()),
            ("draft", c.draft.clone()),
            ("viewer", c.a.viewer.id.clone()),
            ("nobody", NOBODY.into()),
            ("case", case),
            ("translation", translation.clone()),
            ("disposed", disposed),
            ("segment", segment.clone()),
            ("signature", signature.clone()),
            ("readback", readback.clone()),
            ("second", one("SELECT id::text FROM users WHERE display_name = 'second'").await),
            ("old", one("SELECT id::text FROM certifications WHERE reopened_at IS NOT NULL").await),
            ("now", one("SELECT id::text FROM certifications WHERE reopened_at IS NULL").await),
            ("original", one(&format!("SELECT original_blob_id::text FROM items WHERE id = '{}'", c.item)).await),
            ("template", one(&format!("SELECT template_id::text FROM statements WHERE id = '{locked}'")).await),
        ];
        // Somebody who had the key of the item as well could write these. Without it a changed text cannot even be opened.
        let mut conn = site.db.acquire().await.unwrap();
        let key = ItemKey::by_id(&mut conn, &site.state, c.a.department.parse().unwrap(), c.item.parse().unwrap()).await.unwrap();
        let hex = |sealed: Vec<u8>| format!("\\x{}", data_encoding::HEXLOWER.encode(&sealed));
        let sealed = async |table: &str, column: &str, id: &str| -> Vec<u8> {
            let sql = format!("SELECT {column}_sealed FROM {table} WHERE {id}");
            sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(&site.db).await.unwrap()
        };
        let version = format!("{locked}:2");
        let at = format!("statement_id = '{locked}' AND version = 2");
        let content: Value =
            key.open_json("statement_versions", "content", &version, &sealed("statement_versions", "content", &at).await).unwrap();
        let mut changed = content.clone();
        changed["blocks"][0]["answer"] = "In April.".into();
        let mut less = content.clone();
        less["blocks"] = json!([]);
        let mut more = content.clone();
        let mut block = content["blocks"][0].clone();
        block["id"] = "b2".into();
        more["blocks"].as_array_mut().unwrap().push(block);
        for (name, v) in [("changed", changed), ("less", less), ("more", more)] {
            let (content, sha): (&'static str, &'static str) = (format!("content_{name}").leak(), format!("sha_{name}").leak());
            names.push((content, hex(key.seal_json("statement_versions", "content", &version, &v).unwrap())));
            names.push((sha, sha256(canonical(&v).as_bytes())));
        }
        let at = format!("statement_id = '{}' AND version = 1", c.draft);
        let first = sealed("statement_versions", "content", &at).await;
        let v: Value = key.open_json("statement_versions", "content", format!("{}:1", c.draft), &first).unwrap();
        names.push(("content_of_nobody", hex(key.seal_json("statement_versions", "content", format!("{NOBODY}:1"), &v).unwrap())));
        for (name, table, id) in [("signature_of_nobody", "signatures", &signature), ("readback_of_nobody", "readbacks", &readback)] {
            let v: Value = key.open_json(table, "detail", id, &sealed(table, "detail", &format!("id = '{id}'")).await).unwrap();
            names.push((name, hex(key.seal_json(table, "detail", NOBODY, &v).unwrap())));
        }
        let text = |row: String| hex(key.seal("segment_revisions", "text", row, "pada bulan Jun lalu").unwrap());
        names.push(("text_changed", text(format!("{segment}:1"))));
        names.push(("text_more", text(format!("{segment}:3"))));
        names.push(("words_more", hex(key.seal("segment_revisions", "words", format!("{segment}:3"), "[]").unwrap())));
        let line = key.seal("rendition_segments", "machine", format!("{translation}:{segment}"), "in June").unwrap();
        names.push(("line_changed", hex(line)));
        drop(conn);
        Self { names: names.into_iter().map(|(n, v)| (n.to_owned(), v)).collect(), c }
    }
    fn filled(&self, text: &str) -> String {
        self.names.iter().fold(text.to_owned(), |t, (name, v)| t.replace(&format!("{{{name}}}"), v))
    }
    fn name(&self, name: &str) -> &str {
        &self.names.iter().find(|n| n.0 == name).unwrap().1
    }
    /// Without ids, times and numbers that are others the next time.
    fn plain(&self, text: &str) -> String {
        let named = self.names.iter().fold(text.to_owned(), |t, (name, v)| t.replace(v, &format!("{{{name}}}")));
        let mut after_entry = false;
        let words = named.split(' ').map(|w| {
            let number = after_entry && w.bytes().all(|b| b.is_ascii_digit());
            after_entry = w == "entry";
            if number {
                "{n}"
            } else if w.starts_with("20") && w.contains('T') {
                "{time}"
            } else {
                w
            }
        });
        words.collect::<Vec<_>>().join(" ")
    }

    async fn paper(&self, item: &str, body: Value) -> String {
        let r = self.c.a.admin.post(&format!("/items/{item}/exports"), body).await;
        if r.status != 200 {
            assert!(r.status == 404 || r.status == 409, "{}", r.json());
            return "gone".into();
        }
        let job = r.json()["id"].as_str().unwrap().to_owned();
        let work = self.c.site.claim(&["export"]).await;
        let v = self.c.a.admin.get(&format!("/jobs/{job}")).await.ok();
        self.c.site.sql("UPDATE jobs SET status = 'cancelled' WHERE status IN ('queued', 'running')").await;
        match work {
            None => {
                assert_eq!((v["status"].as_str(), v["error"]["code"].as_str()), (Some("failed"), Some("record_differs")), "{v}");
                "refused".into()
            }
            Some(work) => {
                let logs = &work.context["audit_check"];
                let failed = ["department", "platform"].iter().any(|chain| logs[chain]["valid"] == false);
                if failed { "warns" } else { "made" }.into()
            }
        }
    }
    /// The seven answers, and every sentence.
    async fn answers(&self, kind: &str, change: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
        let (site, admin) = (&self.c.site, &self.c.a.admin);
        let (item, of_disposal) = (&self.c.item, kind == "disposals" && change != "added");
        let server: Vec<String>;
        let mut alone = vec![];
        let mut out: Vec<String> = vec![];
        if of_disposal {
            let v = admin.get(&format!("/items/{}", self.name("disposed"))).await.ok();
            server = v["disposal"]["problems"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_owned()).collect();
            out.extend([if v["disposal"]["valid"] == true { "silent" } else { "finds" }, "-", "-", "-", "-"].map(str::to_owned));
        } else {
            let job = ask(admin, item).await;
            let work = site.claim(&["export"]).await.expect("a contradiction must not stop the evidence");
            let check = |what: &Value| -> Vec<String> { serde_json::from_value(what["problems"].clone()).unwrap() };
            server = check(&work.context["record_check"]);
            let done = deliver(&work).await.0 == 204;
            let v = admin.get(&format!("/jobs/{job}")).await.ok();
            let logs = ["department", "platform"].iter().any(|chain| v["audit_check"][chain]["valid"] == false);
            out.push(
                if logs {
                    "log"
                } else if server.is_empty() {
                    "silent"
                } else {
                    "finds"
                }
                .into(),
            );
            if done && v["status"] == "done" {
                assert_eq!(check(&v["record_check"]), server);
                let pack = admin.get(&format!("/exports/{job}/file")).await.file();
                let said = |pack: &[u8]| -> (Said, Said) {
                    let zip = site.dir.path().join("integrity.zip");
                    std::fs::write(&zip, pack).unwrap();
                    (python(site, &zip), page(site, &zip))
                };
                let (a, b) = said(&pack);
                assert_eq!(a, b);
                out.push(code(&a));
                let (a, b) = said(&without_findings(site, &pack));
                out.extend([code(&a), code(&b)]);
                alone = a.problems;
                assert_eq!(alone, b.problems);
            } else {
                out.extend(["none", "-", "-"].map(str::to_owned));
            }
            site.sql("UPDATE jobs SET status = 'cancelled' WHERE status IN ('queued', 'running')").await;
            out.push(self.paper(item, json!({"format": "section90a_pdf"})).await);
        }
        let added = |usual: &str| if change == "added" { NOBODY.to_owned() } else { self.name(usual).to_owned() };
        out.push(match kind {
            "statements" => self.paper(item, json!({"format": "pdf", "statement_id": added("locked")})).await,
            "nothing" | "blocks" | "signatures" | "read-backs" | "handovers" => {
                self.paper(item, json!({"format": "pdf", "statement_id": self.c.locked})).await
            }
            "translations" => self.paper(item, json!({"format": "docx", "rendition_id": added("translation"), "allow_stale": true})).await,
            "disposals" if of_disposal => self.paper(self.name("disposed"), json!({"format": "disposal_certificate"})).await,
            _ => "-".into(),
        });
        let report = if kind == "disposals" { "retention_and_disposal" } else { "evidence_status" };
        let period = json!({"department_id": self.c.a.department, "format": "json", "from": "2026-12-01", "to": "2027-12-31"});
        while admin.post(&format!("/reports/{report}/run"), period.clone()).await.status == 429 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let run = admin.get("/reports/runs").await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
        let v = admin.get(&format!("/reports/runs/{run}/file")).await.json();
        let has = |title: &str| v["sections"].as_array().unwrap().iter().any(|s| s["title"] == title);
        let (named, log) = (has("CONTRADICTIONS WITH THE AUDIT LOG"), has("AN AUDIT LOG FAILED ITS CHECK"));
        out.push(
            if named {
                "named"
            } else if log {
                "warns"
            } else {
                "silent"
            }
            .into(),
        );
        (out, server, alone)
    }
    async fn row(&self, r: &Row) -> (Vec<String>, Vec<String>, Vec<String>) {
        let asked = async || self.answers(&r.kind, &r.change).await;
        if let Some(how) = r.done.strip_prefix("DISK ") {
            let path = self.c.site.blob_path(self.name("original"));
            let kept = std::fs::read(&path).unwrap();
            let more = self.c.site.blob_path(NOBODY);
            match how {
                "change" => {
                    let mut bytes = kept.clone();
                    *bytes.last_mut().unwrap() ^= 1;
                    std::fs::write(&path, bytes).unwrap();
                }
                "remove" => std::fs::remove_file(&path).unwrap(),
                "add" => {
                    std::fs::create_dir_all(more.parent().unwrap()).unwrap();
                    std::fs::write(&more, &kept).unwrap();
                }
                _ => panic!("{how}"),
            }
            let out = asked().await;
            let _ = std::fs::remove_file(&more);
            std::fs::write(&path, kept).unwrap();
            return out;
        }
        if r.done.is_empty() {
            return asked().await;
        }
        let (tables, sql) = r.done.split_once(": ").unwrap();
        let tables: Vec<&str> = tables.split(", ").collect();
        if let Some(action) = sql.strip_prefix("APPEND ") {
            return self
                .c
                .while_changed(&tables, &format!("UPDATE audit_log SET seq = seq WHERE action = '{action}' OR seq = 1"), async || {
                    let entry = echoes_api::audit::Entry {
                        department: self.c.a.department.parse().ok(),
                        actor: format!("user:{}", self.name("viewer")),
                        action: action.into(),
                        object_type: Some("item".into()),
                        object_id: Some(self.c.item.clone()),
                        detail: json!({}),
                        request_id: None,
                    };
                    echoes_api::audit::append(&mut self.c.site.db.acquire().await.unwrap(), &entry).await.unwrap();
                    asked().await
                })
                .await;
        }
        let mut changes = String::new();
        for statement in sql.split("; ") {
            changes.push_str(&copied(&self.c.site, &self.filled(statement)).await);
            changes.push(';');
        }
        self.c.while_changed(&tables, &changes, asked).await
    }
}
fn code(said: &Said) -> String {
    let code = match said.verdict.as_str() {
        LOG_FAILED | RECORD_FAILED | "Changed or damaged" => 1,
        NOT_ALL => 4,
        "Complete, unchanged and signed by this Echoes" => 0,
        v => panic!("{v}"),
    };
    code.to_string()
}
/// COPY table WHERE ... SET ...
async fn copied(site: &crate::common::Site, sql: &str) -> String {
    let Some(rest) = sql.strip_prefix("COPY ") else { return sql.to_owned() };
    let (table, rest) = rest.split_once(" WHERE ").unwrap();
    let (which, set) = rest.split_once(" SET ").unwrap();
    let columns = site.columns(table).await;
    format!(
        "CREATE TEMP TABLE one ON COMMIT DROP AS SELECT {columns} FROM {table} WHERE {which}; UPDATE one SET {set};
         INSERT INTO {table} ({columns}) SELECT {columns} FROM one; ALTER TABLE one RENAME TO one_{table}"
    )
}

#[tokio::test]
async fn everybody_says_what_the_table_says() {
    let rows = rows();
    for kind in KINDS {
        for change in ["changed", "missing", "added"] {
            assert!(rows.iter().any(|r| r.kind == kind && r.change == change), "{kind} {change} is not in the table");
        }
    }
    let s = Scene::new().await;
    let mut result =
        "# Written by tests/api/integrity.rs: what really came out. The columns are explained in integrity.txt. Below each line stands
# what was done, then what the server said, and what the checkers said by themselves where that is something else.\n\n"
            .to_owned();
    let mut wrong = vec![];
    for r in &rows {
        let (got, server, alone) = s.row(r).await;
        let (server, alone): (Vec<String>, Vec<String>) =
            (server.iter().map(|p| s.plain(p)).collect(), alone.iter().map(|p| s.plain(p)).collect());
        let first = server.iter().chain(&alone).find(|p| !r.says.is_empty() && p.starts_with(&r.says));
        let says = if first.is_some() { r.says.as_str() } else { "" };
        let (is, should) = (line(&r.kind, &r.change, &got, says), line(&r.kind, &r.change, &r.want, &r.says));
        writeln!(result, "{is}\n    {}", if r.done.is_empty() { "nothing was done" } else { &r.done }).unwrap();
        for p in &server {
            writeln!(result, "      server: {p}").unwrap();
        }
        for p in alone.iter().filter(|p| !server.contains(p)) {
            writeln!(result, "      checkers: {p}").unwrap();
        }
        if got[2] != "-" {
            for p in server.iter().filter(|p| !alone.contains(p)) {
                writeln!(result, "      only the server: {p}").unwrap();
            }
        }
        if is != should {
            wrong.push(format!("is     {is}\nshould {should}\n       {server:?} {alone:?}"));
        }
    }
    // Everything was put back.
    let after = s.answers("nothing", "-").await.0;
    assert_eq!(after, rows[0].want, "after all of it");
    if std::fs::write(RESULT, &result).is_err() {
        println!("{result}");
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}
