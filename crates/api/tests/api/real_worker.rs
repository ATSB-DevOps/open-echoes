//! One real job of every kind, done by the worker of this repository against this API and the stand-in for Google.
//! Runs where ECHOES_TEST_WORKER names a Python that has the packages of workers/ and of tools/google-stub:
//!   ECHOES_TEST_WORKER=$PWD/workers/.venv/bin/python cargo test --test api -- real_worker

use crate::common::*;
use echoes_api::content::ItemKey;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}
fn python(python: &str, folder: &str) -> Command {
    let mut c = Command::new(python);
    c.current_dir(repository().join(folder)).env("PYTHONDONTWRITEBYTECODE", "1").kill_on_drop(true);
    c
}
async fn stub(with: &str) -> (Child, String) {
    let mut c = python(with, "tools/google-stub");
    let mut child = c.args(["-m", "google_stub", "--port", "0"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let line = BufReader::new(child.stdout.take().unwrap()).lines().next_line().await.unwrap().expect("the stand-in starts");
    (child, line.split_whitespace().last().unwrap().to_owned())
}
fn worker(site: &Site, with: &str) -> Child {
    let work = site.dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    python(with, "workers")
        .args(["-m", "echoes_worker"])
        .env("ECHOES_INTERNAL_URL", &site.internal)
        .env("ECHOES_WORKER_SECRET", WORKER_SECRET)
        .env("ECHOES_WORK_DIR", &work)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}
/// Asks until it is done. A failed job ends the test with what it says.
async fn done(who: &Person, path: &str, wanted: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let v = who.get(path).await.ok();
        if v["status"] == wanted {
            return v;
        }
        assert!(v["status"] != "failed" && Instant::now() < end, "{path}: {v}");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
fn id(v: &Value) -> String {
    v["id"].as_str().unwrap_or_else(|| panic!("no id in {v}")).to_owned()
}

#[tokio::test]
async fn the_worker_does_a_job_of_every_kind() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let (_stub, google) = stub(&with).await;
    let site = Site::with(&[("GOOGLE_API_BASE", &google)]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let _worker = worker(&site, &with);

    // ingest_media
    let wav = site.dir.path().join("a.wav");
    let said = "Selamat pagi. Nama saya Ali bin Abu. Saya bayar invois itu pada bulan Mac.";
    assert!(std::process::Command::new("espeak-ng").args(["-v", "ms", "-w", wav.to_str().unwrap(), said]).status().unwrap().success());
    let sound = std::fs::read(&wav).unwrap();
    let item = format!("/items/{}", id(&a.operator.upload(&a.workspace, "Talk", "internal", &sound).await.ok()));
    done(&a.operator, &item, "needs_review").await;
    // ingest_document
    let text = "The account holds RM 1,200.00.\nIt was opened on 3 March 2024.\n";
    let notes = a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", text.as_bytes()).await.ok();
    let notes = format!("/items/{}", id(&notes));
    done(&a.operator, &notes, "needs_review").await;
    // A real clean copy, broker call and paper, including the unreviewed redaction.
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD.decode(crate::handover::PNG).unwrap();
    let photo = a.operator.upload_as(&a.workspace, "Photo", "internal", "photo.png", &png).await.ok();
    let photo = format!("/items/{}", id(&photo));
    let read = done(&a.operator, &photo, "needs_review").await;
    let job = read["jobs"].as_array().unwrap().iter().find(|j| j["kind"] == "describe_pictures").unwrap();
    done(&a.operator, &format!("/jobs/{}", id(job)), "done").await;
    let set = a.viewer.get(&format!("{photo}/pictures")).await.ok();
    assert_eq!(set["unreviewed"], 1, "{set}");
    assert_eq!(set["items"][0]["original_sha256"], sha256(&png));
    // ingest_web
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let page = format!("http://{}/", listener.local_addr().unwrap());
    let html = "<!doctype html><title>Notice</title><main><p>The fee is <del>RM 500</del> RM 50.</p><p>It is due on 1 May.</p></main>";
    let html = format!("{html}<img src='data:image/png;base64,{}'><img src='https://example.invalid/logo'>", crate::handover::PNG);
    let web = axum::Router::new().fallback(move || {
        let body = html.clone();
        async move { axum::response::Html(body) }
    });
    tokio::spawn(async move { axum::serve(listener, web).await });
    let hosts = json!({"settings": {"url_import_hosts": ["127.0.0.1"]}});
    a.admin.patch(&format!("/departments/{}", a.department), hosts).await.ok();
    let import = json!({"workspace_id": a.workspace, "url": page, "classification": "internal"});
    let web = format!("/items/{}", id(&a.operator.post("/items/url", import).await.ok()));
    let v = done(&a.operator, &web, "needs_review").await;
    let job = v["jobs"].as_array().unwrap().iter().find(|j| j["kind"] == "describe_pictures").unwrap();
    done(&a.operator, &format!("/jobs/{}", id(job)), "done").await;
    let found = a.viewer.get(&format!("{web}/pictures")).await.ok();
    assert_eq!(found["items"][0]["original_sha256"], sha256(&png));
    assert_eq!(found["items"][1]["reason"], "linked_only");
    let codes: Vec<&str> = v["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect();
    assert!(codes.iter().any(|c| ["struck_out", "tracked_changes"].contains(c)), "{codes:?}");

    // translate, summary, extraction, translate_file
    let mut renditions = vec![];
    for (of, kind) in [(&item, "translation"), (&item, "summary"), (&item, "extraction"), (&notes, "translated_file")] {
        let made = a.operator.post(&format!("{of}/renditions"), json!({"kind": kind, "language": "en"})).await.ok();
        let v = done(&a.operator, &format!("/renditions/{}", id(&made)), "done").await;
        assert!(kind != "translation" || v["numbers_differ"].is_array(), "{v}");
        if kind == "extraction" {
            let all = v["entities"].as_array().unwrap();
            assert!(!all.is_empty() && all.iter().all(|e| e["type"].is_string() && e["text"].is_string()), "{v}");
        }
        renditions.push((kind, id(&made)));
    }

    // statement_draft
    let templates = a.operator.get("/templates").await.ok()["items"].clone();
    let form = templates.as_array().unwrap().iter().find(|t| t["style"] == "qa" && t["language"] == "en").unwrap().clone();
    let new = json!({"template_id": form["id"], "language": "en", "ai_draft": true});
    let statement = format!("/statements/{}", id(&a.operator.post(&format!("{item}/statements"), new).await.ok()));
    let end = Instant::now() + Duration::from_secs(120);
    let mut v = a.operator.get(&statement).await.ok();
    while v["version"] == 1 {
        assert!(v["drafting"]["status"] != "failed" && Instant::now() < end, "{v}");
        tokio::time::sleep(Duration::from_millis(300)).await;
        v = a.operator.get(&statement).await.ok();
    }
    assert!(!v["blocks"].as_array().unwrap().is_empty(), "{v}");
    let header: serde_json::Map<String, Value> =
        form["header_fields"].as_array().unwrap().iter().map(|f| (f["key"].as_str().unwrap().to_owned(), "x".into())).collect();
    a.operator.put(&statement, json!({"header": header, "blocks": v["blocks"], "expected_version": v["version"]})).await.ok();
    let version = async || a.operator.get(&statement).await.ok()["version"].as_i64().unwrap();
    a.operator.post(&format!("{statement}/submit"), json!({"expected_version": version().await})).await.ok();
    let now = version().await;
    let read = json!({"expected_version": now, "language": "ms", "method": "officer_read", "confirmed": true, "corrections": []});
    a.operator.post(&format!("{statement}/readback"), read).await.ok();
    let now = version().await;
    let of = statement.trim_start_matches("/statements/");
    a.operator.post("/me/handover", json!({"statement_id": of, "expected_version": now, "role": "witness"})).await.ok();
    a.operator.post(&format!("{statement}/sign"), crate::handover::signature("witness", now)).await.ok();
    a.operator.post("/me/handover/end", json!({"password": PASSWORD})).await;
    a.operator.post(&format!("{statement}/sign"), crate::handover::signature("officer", now)).await.ok();
    a.admin.post(&format!("{statement}/lock"), json!({"expected_version": version().await})).await.ok();

    // export, in every format, and what the checkers say about the pack
    let export = async |of: &str, body: Value| {
        let job = id(&a.admin.post(&format!("{of}/exports"), body.clone()).await.ok());
        let v = done(&a.admin, &format!("/jobs/{job}"), "done").await;
        let file = a.admin.get(&format!("/exports/{job}/file")).await.body.to_vec();
        assert!(!file.is_empty(), "{body}");
        (v, file)
    };
    let (_, pack) = export(&photo, json!({"format":"evidence_pack"})).await;
    let files: std::collections::HashMap<_, _> = crate::records::members(&pack).into_iter().collect();
    assert!(files["pictures.pdf"].starts_with(b"%PDF"));
    let paper: Value = serde_json::from_slice(&files["pictures.json"]).unwrap();
    assert_eq!(paper["items"][0]["state"], "unreviewed");
    assert!(paper["items"][0]["description"].is_null());
    assert_eq!(sha256(&files["pictures/1.png"]), set["items"][0]["clean_sha256"]);
    for format in ["txt", "json", "srt", "vtt", "docx", "pdf", "section90a_pdf"] {
        export(&item, json!({"format": format})).await;
    }
    export(&item, json!({"format": "pdf", "statement_id": of})).await;
    let on_the_list = |file: &[u8]| {
        let v: Value = serde_json::from_slice(file).unwrap();
        assert_eq!(crate::fields::unlisted(&v), Vec::<String>::new());
        v
    };
    for (kind, r) in renditions.iter().filter(|r| r.0 != "translated_file") {
        let (job, file) = export(&item, json!({"format": "json", "rendition_id": r})).await;
        assert_eq!(job["result"]["name"], format!("{kind}.json"));
        let v = on_the_list(&file);
        assert!(*kind != "extraction" || v["rendition"]["entities"][0]["type"].is_string(), "{v}");
    }
    let (job, pack) = export(&item, json!({"format": "evidence_pack"})).await;
    assert_eq!((&job["audit_check"]["department"]["valid"], &job["record_check"]["problems"]), (&json!(true), &json!([])), "{job}");
    on_the_list(&crate::records::members(&pack).into_iter().find(|f| f.0 == "transcript.json").unwrap().1);
    let zip = site.dir.path().join("pack.zip");
    std::fs::write(&zip, &pack).unwrap();
    let checker = repository().join("crates/api/assets/verify.py");
    let key = site.state.signing.fingerprint();
    let checked = std::process::Command::new("python3").arg("-I").arg(checker).arg(&zip).arg(key).output().unwrap();
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stdout));

    // report
    for format in ["csv", "xlsx", "pdf"] {
        let run = json!({"department_id": a.department, "format": format});
        let job = a.admin.post("/reports/usage_and_cost/run", run).await.ok();
        done(&a.admin, &format!("/jobs/{}", id(&job)), "done").await;
    }

    // What is made from an old translation says so in its name, too.
    let first = a.admin.get(&format!("{item}/segments")).await.ok()["items"][0].clone();
    let body = json!({"text": "something else", "expected_revision": first["revision"]});
    a.admin.patch(&format!("/segments/{}", id(&first)), body).await.ok();
    for ((kind, r), format) in renditions.iter().filter(|r| r.0 != "translated_file").zip(["json", "txt", "pdf"]) {
        let (job, _) = export(&item, json!({"format": format, "rendition_id": r, "allow_stale": true})).await;
        assert_eq!(job["result"]["name"], format!("OUT-OF-DATE {kind}.{format}"));
        let sent = a.admin.get(&format!("/exports/{}/file", id(&job))).await;
        assert!(sent.header("content-disposition").contains("OUT-OF-DATE"), "{}", sent.header("content-disposition"));
    }

    // The certificate of a disposal.
    a.admin.patch(&notes, json!({"retention_until": "2020-01-01", "reason": "keeping time corrected"})).await.ok();
    let step = site.step_up(&a.admin).await;
    a.admin.post(&format!("{notes}/dispose"), json!({"reason": "keeping time is over", "step_up": step})).await.ok();
    export(&notes, json!({"format": "disposal_certificate"})).await;

    let kinds = site.text("SELECT string_agg(DISTINCT kind, ' ' ORDER BY kind) FROM jobs WHERE status = 'done'").await;
    let all = "describe_pictures export extraction ingest_document ingest_media ingest_web report statement_draft summary translate translate_file";
    assert_eq!(kinds, all);
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE attempt > 1").await, 0, "every one at the first try");
}

/// Earlier versions took every picture. One that cannot be shown must not hold up the evidence, and the paper says what it is.
#[tokio::test]
async fn a_bad_signature_picture_from_before_holds_up_no_paper() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let (second, statement) = crate::packs::signed_statement(&site, &root, &a, &item).await;
    // No picture at all, and nothing that could even be one.
    let bad = [("witness", "bm90IGEgcGljdHVyZQ==", sha256(b"not a picture")), ("officer", "%%%", sha256(b"%%%"))];
    let mut conn = site.db.acquire().await.unwrap();
    let key = ItemKey::by_id(&mut conn, &site.state, a.department.parse().unwrap(), item.parse().unwrap()).await.unwrap();
    for (role, picture, _) in &bad {
        let (id, sealed): (uuid::Uuid, Vec<u8>) = sqlx::query_as("SELECT id, detail_sealed FROM signatures WHERE signer_role = $1")
            .bind(role)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        let mut detail: Value = key.open_json("signatures", "detail", id, &sealed).unwrap();
        detail["image_png_base64"] = (*picture).into();
        let sealed = data_encoding::HEXLOWER.encode(&key.seal_json("signatures", "detail", id, &detail).unwrap());
        site.tamper(&format!("UPDATE signatures SET detail_sealed = '\\x{sealed}' WHERE id = '{id}'")).await;
    }
    drop(conn);
    // The log as that version wrote it, whole in itself: without marks of the records and without a hash of the picture.
    assert_eq!(site.count("SELECT count(*) FROM audit_checkpoints").await, 0);
    let of_department = format!("chain = '{}'", a.department);
    site.tamper(&format!("UPDATE audit_log SET detail = (detail::jsonb - 'records' - 'image_sha256')::text WHERE {of_department}")).await;
    crate::chain::write_again(&site, &of_department, |_| {}).await;
    second.post(&format!("/statements/{statement}/lock"), json!({"expected_version": 2})).await.ok();

    let _worker = worker(&site, &with);
    let script = site.dir.path().join("read.py");
    let read = "import io, sys, zipfile\nimport pypdfium2\ndata = open(sys.argv[1], 'rb').read()\npacked = zipfile.ZipFile(io.BytesIO(data)) if data[:2] == b'PK' else None\nfiles = [packed.read(n) for n in packed.namelist() if n.endswith('.pdf')] if packed else [data]\nfor f in files:\n    pdf = pypdfium2.PdfDocument(f)\n    print(' '.join(' '.join(p.get_textpage().get_text_bounded() for p in pdf).split()))\n";
    std::fs::write(&script, read).unwrap();
    for body in [json!({"format": "pdf", "statement_id": statement}), json!({"format": "evidence_pack"})] {
        let job = id(&a.admin.post(&format!("/items/{item}/exports"), body.clone()).await.ok());
        done(&a.admin, &format!("/jobs/{job}"), "done").await;
        let paper = site.dir.path().join("paper");
        std::fs::write(&paper, a.admin.get(&format!("/exports/{job}/file")).await.body).unwrap();
        let out = std::process::Command::new(&with).arg("-B").arg(&script).arg(&paper).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        // Long hashes are broken over lines.
        let close = text.replace(' ', "");
        for (role, _, sha) in &bad {
            let sentence = format!("Signature picture cannot be shown. SHA-256: {sha}").replace(' ', "");
            assert!(close.contains(&sentence), "{body} {role}: {text} {}", String::from_utf8_lossy(&out.stderr));
        }
        if body["format"] == "evidence_pack" {
            let (one, other) = (crate::records::python(&site, &paper), crate::records::page(&site, &paper));
            assert_eq!(one, other);
            assert_eq!((one.verdict.as_str(), one.problems.len()), (crate::records::NOT_ALL, 0), "{one:?}");
        }
    }
}

#[tokio::test]
async fn every_text_request_including_file_translations_is_protected() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let files = tempfile::tempdir().unwrap();
    let mut stub = python(&with, "tools/google-stub").arg("masked_case.py").arg(files.path()).stdout(Stdio::piped()).spawn().unwrap();
    let google = BufReader::new(stub.stdout.take().unwrap()).lines().next_line().await.unwrap().unwrap();
    let site = Site::with(&[("GOOGLE_API_BASE", &google)]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let _worker = worker(&site, &with);
    a.admin
        .post(
            &format!("/departments/{}/mask-rules", a.department),
            json!({"rules":{"always":{"Zahra Kassim":"name"},"never":[],"patterns":{}}}),
        )
        .await
        .ok();
    for extension in ["docx", "pptx", "xlsx", "html"] {
        let filename = format!("case.{extension}");
        let bytes = std::fs::read(files.path().join(&filename)).unwrap();
        let uploaded = a.operator.upload_as(&a.workspace, "Notes", "internal", &filename, &bytes).await.ok();
        let item = format!("/items/{}", id(&uploaded));
        done(&a.operator, &item, "needs_review").await;
        let kinds =
            if extension == "docx" { vec!["translation", "summary", "extraction", "translated_file"] } else { vec!["translated_file"] };
        for kind in kinds {
            // A matching rendition would let the file reuse the translation without making a call.
            let target = if kind == "translated_file" { "zh" } else { "ms" };
            let made = a.operator.post(&format!("{item}/renditions"), json!({"kind":kind,"language":target})).await.ok();
            done(&a.operator, &format!("/renditions/{}", id(&made)), "done").await;
            if kind == "translation" {
                let version = a.operator.get(&item).await.ok()["transcript_version"].clone();
                let list =
                    a.operator.post(&format!("{item}/masks"), json!({"expected_version":version,"rendition_id":id(&made)})).await.ok();
                assert!(!list["values"].as_array().unwrap().is_empty());
                let params = json!({"redacted":true,"format":"json","mask_version":list["version"],"rendition_id":id(&made)});
                let job = id(&a.operator.post(&format!("{item}/exports"), params).await.ok());
                done(&a.operator, &format!("/jobs/{job}"), "done").await;
                let file = a.operator.get(&format!("/exports/{job}/file")).await.file();
                let copy: Value = serde_json::from_slice(&file).unwrap();
                assert!(copy["notice"].as_str().unwrap().contains("Redacted copy"));
                for private in ["Zahra", "Kassim", "850215-14-5678", "017-5551234", "zk@example.org"] {
                    assert!(!copy.to_string().contains(private));
                }
            }
        }
        if extension == "docx" {
            let templates = a.operator.get("/templates").await.ok()["items"].clone();
            let form = templates.as_array().unwrap().iter().find(|t| t["style"] == "qa" && t["language"] == "en").unwrap();
            let made = a
                .operator
                .post(&format!("{item}/statements"), json!({"template_id":form["id"],"language":"en","ai_draft":true}))
                .await
                .ok();
            let end = Instant::now() + Duration::from_secs(120);
            loop {
                let v = a.operator.get(&format!("/statements/{}", id(&made))).await.ok();
                if v["version"] != 1 {
                    break;
                }
                assert!(Instant::now() < end && v["drafting"]["status"] != "failed");
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    }
    let checks = std::fs::read_to_string(files.path().join("results")).unwrap();
    assert_eq!(checks.lines().filter(|s| *s != "checked").count(), 0);
    assert!(checks.lines().count() >= 9, "only {} calls", checks.lines().count());
}

#[tokio::test]
async fn stored_copy_translations_are_byte_identical_with_and_without_masking() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let (_stub, google) = stub(&with).await;
    let site = Site::with(&[("GOOGLE_API_BASE", &google)]).await;
    reqwest::Client::new()
        .post(format!("{google}/_stub/faults"))
        .json(&json!({"fault":"copy","times":8}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let root = site.setup().await;
    let _worker = worker(&site, &with);
    let source = "Jasmin Malik 😀 saya I 我 நான் e\u{301} ⟦1⟧ שלום Jasmin Malik\n[PERSON_1A]";
    let mut results = vec![];
    for (department, enabled) in [("Alpha", true), ("Bravo", false)] {
        let a = site.office(&root, department).await;
        a.admin.patch(&format!("/departments/{}", a.department), json!({"settings":{"mask_before_ai":enabled}})).await.ok();
        let uploaded = a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", source.as_bytes()).await.ok();
        let item = format!("/items/{}", id(&uploaded));
        done(&a.operator, &item, "needs_review").await;
        for target in ["ms", "en", "zh", "ta"] {
            let made = a.operator.post(&format!("{item}/renditions"), json!({"kind":"translation","language":target})).await.ok();
            let result = done(&a.operator, &format!("/renditions/{}", id(&made)), "done").await;
            let text = result["segments"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n");
            assert!(text.as_bytes() == source.as_bytes());
            results.push(text);
        }
    }
    assert!(results[..4] == results[4..]);
}

#[tokio::test]
async fn the_six_reviewed_copies_do_not_carry_private_values_in_their_parts() {
    let Ok(with) = std::env::var("ECHOES_TEST_WORKER") else {
        eprintln!("skipped: ECHOES_TEST_WORKER is not set");
        return;
    };
    let (_stub, google) = stub(&with).await;
    let site = Site::with(&[("GOOGLE_API_BASE", &google)]).await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    a.admin
        .post(
            &format!("/departments/{}/mask-rules", a.department),
            json!({"rules":{"always":{"Farida Malik":"name"},"never":[],"patterns":{}}}),
        )
        .await
        .ok();
    let _worker = worker(&site, &with);
    let srt=b"1\n00:00:01,000 --> 00:00:03,000\nFarida Malik called 017-5551234.\n\n2\n00:00:04,000 --> 00:00:05,000\n900101-14-1234 and private@example.org\n";
    let sent = a.operator.upload_as(&a.workspace, "Sealedtitle", "internal", "Sealedfile.srt", srt).await.ok();
    let item = format!("/items/{}", id(&sent));
    let source = done(&a.operator, &item, "needs_review").await;
    let made = a.operator.post(&format!("{item}/renditions"), json!({"kind":"translation","language":"ms"})).await.ok();
    done(&a.operator, &format!("/renditions/{}", id(&made)), "done").await;
    let list = a
        .operator
        .post(&format!("{item}/masks"), json!({"expected_version":source["transcript_version"],"rendition_id":id(&made)}))
        .await
        .ok();
    let read = r#"from pathlib import Path
import runpy, sys
check = runpy.run_path("tests/test_redacted.py")["inspect_copy"]
for f in Path(sys.argv[1]).glob("copy.*"):
    check(f, f.suffix[1:], ["Farida", "Malik", "900101-14-1234", "017-5551234", "private@example.org", "Sealedtitle", "Sealedfile", sys.argv[2]], b"[Name 1]")
"#;
    for format in ["json", "txt", "srt", "vtt", "docx", "pdf"] {
        let params = json!({"format":format,"rendition_id":id(&made),"redacted":true,"mask_version":list["version"]});
        let job = id(&a.operator.post(&format!("{item}/exports"), params).await.ok());
        done(&a.operator, &format!("/jobs/{job}"), "done").await;
        let output = a.operator.get(&format!("/exports/{job}/file")).await;
        let name = output.headers["content-disposition"].to_str().unwrap();
        assert!(!name.contains("Sealed") && !name.contains(&id(&sent)));
        std::fs::write(site.dir.path().join(format!("copy.{format}")), output.file()).unwrap();
    }
    assert!(python(&with, "workers").args(["-B", "-c", read]).arg(site.dir.path()).arg(id(&sent)).status().await.unwrap().success());
}
