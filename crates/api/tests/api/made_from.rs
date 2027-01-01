//! Files say when something that they were made from has changed since, and what (D-10). Reports are found by their hash (D-11).

use crate::common::*;
use crate::older::Case;
use crate::packs;
use serde_json::{Value, json};

async fn export(site: &Site, who: &Person, item: &str, body: Value) -> String {
    let id = who.post(&format!("/items/{item}/exports"), body.clone()).await.ok()["id"].as_str().unwrap().to_owned();
    let work = site.claim(&["export"]).await.unwrap();
    let rendition = &work.context["rendition"];
    assert!(rendition.get("outdated").is_none() && rendition.get("differs").is_none(), "for the page, not for the paper: {rendition}");
    if body["format"] == "evidence_pack" {
        assert_eq!(packs::deliver(&work).await.0, 204);
    } else {
        let blob = work.blob("export", b"%PDF").await;
        assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
    }
    id
}

/// Has the item translated, one line for each segment.
async fn translated(site: &Site, who: &Person, item: &str, text: &str) -> String {
    let made = who.post(&format!("/items/{item}/renditions"), json!({"kind": "translation", "language": "en"})).await.ok();
    let work = site.claim(&["translate"]).await.unwrap();
    let lines: Vec<Value> =
        work.context["segments"].as_array().unwrap().iter().map(|s| json!({"segment_id": s["id"], "text": text})).collect();
    assert_eq!(work.result(json!({"segments": lines})).await.0, 204);
    made["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_corrected_translation_makes_the_file_before_it_an_old_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let v = a.operator.upload_as(&a.workspace, "Notes", "internal", "notes.txt", b"satu\ndua").await.ok();
    let item = v["id"].as_str().unwrap().to_owned();
    let line = |n: usize, text: &str| json!({"text": text, "language": "ms", "locator": format!("line {n}"), "words": [], "flags": []});
    let text = json!({"segments": [line(1, "satu"), line(2, "dua")], "languages": ["ms"],
        "warnings": [{"code": "chart_text_skipped", "serious": true, "params": {}}]});
    assert_eq!(site.claim(&["ingest_document"]).await.unwrap().result(text).await.0, 204);
    assert_eq!(site.claim(&["describe_pictures"]).await.unwrap().result(json!({"tiny":0,"pictures":[]})).await.0, 204);
    let segments = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"].clone();
    let segment = |n: usize| segments[n]["id"].as_str().unwrap().to_owned();
    let translation = translated(&site, &a.operator, &item, "one").await;
    let make = async || {
        let ask = json!({"kind": "translated_file", "language": "en"});
        let made = a.operator.post(&format!("/items/{item}/renditions"), ask).await.ok()["id"].as_str().unwrap().to_owned();
        let work = site.claim(&["translate_file"]).await.unwrap();
        let blob = work.blob("translated_file", b"one").await;
        assert_eq!(work.result(json!({"blob_id": blob})).await.0, 204);
        made
    };
    // The list of the item and the rendition itself say the same.
    let told = async |id: &str| {
        let v = a.viewer.get(&format!("/renditions/{id}")).await.ok();
        let all = a.viewer.get(&format!("/items/{item}")).await.ok()["renditions"].clone();
        let listed = all.as_array().unwrap().iter().find(|r| r["id"] == *id).unwrap().clone();
        let of = |v: &Value| json!([v["stale"], v["outdated"], v["differs"]]);
        assert_eq!(of(&v), of(&listed));
        of(&v)
    };
    let first = make().await;
    assert_eq!(told(&first).await, json!([false, false, []]));
    assert_eq!(told(&translation).await, json!([false, false, []]));

    let path = format!("/renditions/{translation}/segments/{}", segment(0));
    a.operator.patch(&path, json!({"text": "one, by hand", "expected_revision": 1})).await.ok();
    assert_eq!(told(&first).await, json!([true, true, ["corrections"]]));
    assert_eq!(told(&translation).await, json!([false, false, []]), "the translation is what was corrected");
    let file = format!("/renditions/{first}/file");
    a.viewer.get(&file).await.refused(409, "rendition_stale");
    let old = a.viewer.get(&format!("{file}?allow_stale=true")).await;
    assert_eq!((old.status, old.body.as_ref()), (200, &b"one"[..]));
    assert!(old.header("content-disposition").contains("OUT-OF-DATE"), "{}", old.header("content-disposition"));
    let log = site.text("SELECT detail FROM audit_log WHERE action = 'rendition.download' ORDER BY seq DESC LIMIT 1").await;
    let log: Value = serde_json::from_str(&log).unwrap();
    assert_eq!((&log["out_of_date"], &log["differs"]), (&json!(true), &json!(["corrections"])));
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE status IN ('queued', 'running')").await, 0, "nothing is made by itself");

    let second = make().await;
    assert_eq!(told(&second).await, json!([false, false, []]));
    assert_eq!(told(&first).await[1], true, "the earlier one stays old");
    a.viewer.get(&format!("/renditions/{second}/file")).await.file();
    // A translation made anew keeps the correction: the file can be older than it, but says nothing that a person put right.
    translated(&site, &a.operator, &item, "uno").await;
    assert_eq!(told(&second).await, json!([false, true, ["translation"]]));
    a.viewer.get(&format!("/renditions/{second}/file")).await.file();
    let third = make().await;
    let warning = a.viewer.get(&format!("/items/{item}")).await.ok()["warnings"][0]["id"].as_str().unwrap().to_owned();
    a.operator.post(&format!("/items/{item}/warnings/{warning}/acknowledge"), json!({"note": "Compared with the paper"})).await.ok();
    assert_eq!(told(&third).await, json!([false, true, ["notices"]]));
    a.operator.patch(&format!("/segments/{}", segment(1)), json!({"text": "dua lagi", "expected_revision": 1})).await.ok();
    assert_eq!(told(&third).await, json!([true, true, ["transcript", "notices"]]));
    assert_eq!(told(&translation).await, json!([true, true, ["transcript"]]));

    // From before this was noted: what is not known is not called current.
    let fourth = make().await;
    site.tamper("UPDATE jobs SET made_from = NULL").await;
    assert_eq!(told(&fourth).await, json!([false, null, []]));
    a.operator.patch(&format!("/segments/{}", segment(1)), json!({"text": "dua", "expected_revision": 2})).await.ok();
    assert_eq!(told(&fourth).await, json!([true, true, ["transcript"]]));
}

#[tokio::test]
async fn exports_say_what_has_changed_since_they_were_made() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    site.transcribed_with(&item, json!([{"code": "media_incomplete", "serious": true, "params": {}}])).await;
    let path = format!("/items/{item}");
    let segments = a.viewer.get(&format!("{path}/segments")).await.ok()["items"].clone();
    let segment = segments[0]["id"].as_str().unwrap();
    let translation = translated(&site, &a.operator, &item, "one").await;
    let templates = a.operator.get("/templates").await.ok()["items"].clone();
    let template = templates.as_array().unwrap().iter().find(|t| t["style"] == "qa").unwrap().clone();
    let ask = json!({"template_id": template["id"], "language": "en"});
    let statement = a.operator.post(&format!("{path}/statements"), ask).await.ok()["id"].as_str().unwrap().to_owned();
    let header: serde_json::Map<String, Value> =
        template["header_fields"].as_array().unwrap().iter().map(|f| (f["key"].as_str().unwrap().to_owned(), "x".into())).collect();
    let blocks = json!([{"id": "b1", "type": "qa", "question": "When?", "answer": "In March.", "segment_ids": [segment]}]);
    let saved = json!({"header": header, "blocks": blocks, "expected_version": 1});
    a.operator.put(&format!("/statements/{statement}"), saved).await.ok();

    let mut jobs = vec![];
    for body in [
        json!({"format": "docx"}),
        json!({"format": "pdf", "rendition_id": translation}),
        json!({"format": "pdf", "statement_id": statement}),
        json!({"format": "section90a_pdf"}),
        json!({"format": "evidence_pack"}),
    ] {
        jobs.push(export(&site, &a.operator, &item, body).await);
    }
    // Every name is in the order of the parts; the lists are compared as sets.
    let told = async || {
        let listed = a.viewer.get(&path).await.ok()["jobs"].clone();
        let mut out: Vec<Vec<String>> = vec![];
        for id in &jobs {
            let v = a.viewer.get(&format!("/jobs/{id}")).await.ok();
            let same = listed.as_array().unwrap().iter().find(|j| j["id"] == **id).unwrap();
            assert_eq!((&v["outdated"], &v["differs"]), (&same["outdated"], &same["differs"]));
            assert_eq!(v["outdated"], !v["differs"].as_array().unwrap().is_empty(), "{v}");
            let mut names: Vec<String> = serde_json::from_value(v["differs"].clone()).unwrap();
            names.sort();
            out.push(names);
        }
        out
    };
    let mut wanted: Vec<Vec<String>> = vec![vec![]; 5];
    assert_eq!(told().await, wanted, "making files makes none of them old");
    let mut now_differs = |of: &[usize], part: &str| {
        for n in of {
            wanted[*n].push(part.to_owned());
            wanted[*n].sort();
        }
        wanted.clone()
    };
    let [words, other, said, sheet, pack] = [0usize, 1, 2, 3, 4];

    let line = format!("/renditions/{translation}/segments/{segment}");
    a.operator.patch(&line, json!({"text": "one, by hand", "expected_revision": 1})).await.ok();
    assert_eq!(told().await, now_differs(&[other, pack], "corrections"));
    a.operator.patch(&path, json!({"title": "Another title"})).await.ok();
    assert_eq!(told().await, now_differs(&[words, other, said, sheet, pack], "particulars"));
    a.operator.put(&format!("{path}/speakers"), json!([{"label": "Speaker 1", "name": "Ali", "role": "witness"}])).await.ok();
    assert_eq!(told().await, now_differs(&[words, other, pack], "speakers"));
    let warning = a.viewer.get(&path).await.ok()["warnings"][0]["id"].as_str().unwrap().to_owned();
    a.operator.post(&format!("{path}/warnings/{warning}/acknowledge"), json!({"note": "Compared with the notes"})).await.ok();
    assert_eq!(told().await, now_differs(&[words, other, said, sheet, pack], "notices"));
    a.operator.post(&format!("/statements/{statement}/submit"), json!({"expected_version": 2})).await.ok();
    assert_eq!(told().await, now_differs(&[said, pack], "statement"));
    translated(&site, &a.operator, &item, "uno").await;
    assert_eq!(told().await, now_differs(&[pack], "translation"));
    a.operator.patch(&format!("/segments/{segment}"), json!({"text": "bila anda bayar", "expected_revision": 1})).await.ok();
    now_differs(&[words, other, sheet, pack], "transcript");
    assert_eq!(told().await, now_differs(&[sheet, pack], "evidence"));
    a.admin.certify(&item).await.ok();
    assert_eq!(told().await, now_differs(&[words, other, sheet, pack], "certification"));

    // The log says it with the download, which is not refused: an export stands for its moment.
    a.viewer.get(&format!("/exports/{}/file", jobs[said])).await.file();
    let log = site.text("SELECT detail FROM audit_log WHERE action = 'export.download' ORDER BY seq DESC LIMIT 1").await;
    assert_eq!(serde_json::from_str::<Value>(&log).unwrap()["differs"], json!(["particulars", "notices", "statement"]));
    // Only digests are kept, and nothing is made by itself.
    let kept = site.text("SELECT string_agg(made_from::text, ' ') FROM jobs").await;
    assert!(!kept.contains("title") && !kept.contains("Ali") && kept.contains("particulars"), "{kept}");
    assert_eq!(site.count("SELECT count(*) FROM jobs WHERE status IN ('queued', 'running')").await, 0);

    site.tamper("UPDATE jobs SET made_from = NULL").await;
    let v = a.viewer.get(&format!("/jobs/{}", jobs[words])).await.ok();
    assert_eq!((&v["outdated"], &v["differs"]), (&Value::Null, &json!([])));
}

/// A pack holds the translations as they are when it is put together, which can be after the worker began.
#[tokio::test]
async fn a_pack_is_compared_with_what_is_in_it() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let translation = translated(&site, &a.operator, &item, "one").await;
    let segment = a.viewer.get(&format!("/items/{item}/segments")).await.ok()["items"][0]["id"].as_str().unwrap().to_owned();
    let job = packs::ask(&a.operator, &item).await;
    let work = site.claim(&["export"]).await.unwrap();
    let line = format!("/renditions/{translation}/segments/{segment}");
    a.operator.patch(&line, json!({"text": "one, by hand", "expected_revision": 1})).await.ok();
    assert_eq!(packs::deliver(&work).await.0, 204);
    let v = a.operator.get(&format!("/jobs/{job}")).await.ok();
    assert_eq!((&v["outdated"], &v["differs"]), (&json!(false), &json!([])));
}

#[tokio::test]
async fn a_report_is_found_by_its_hash_by_those_who_may_have_it() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let b = site.office(&root, "Beta").await;
    let run = async |who: &Person, kind: &str| {
        let ask = json!({"department_id": a.department, "format": "csv"});
        who.post(&format!("/reports/{kind}/run"), ask).await.ok();
        let runs = who.get("/reports/runs").await.ok()["items"].clone();
        let run = runs.as_array().unwrap().iter().find(|r| r["kind"] == *kind).unwrap().clone();
        let file = who.get(&format!("/reports/runs/{}/file", run["id"].as_str().unwrap())).await.file();
        (run["id"].clone(), sha256(&file))
    };
    let look = async |who: &Person, sha: &str| who.post("/verify-file", json!({"sha256": sha, "size": 1})).await.ok();
    let (id, sha) = run(&a.operator, "usage_and_cost").await;
    for who in [&a.operator, &a.admin] {
        let v = look(who, &sha).await;
        assert_eq!((v["total"].as_i64(), v["matches"].as_array().unwrap().len()), (Some(1), 1), "{v}");
        let m = &v["matches"][0];
        assert_eq!(
            (&m["type"], &m["report_id"], &m["item_id"], &m["title"]),
            (&json!("report"), &id, &Value::Null, &json!("Use and cost"))
        );
        assert!(m["name"].as_str().unwrap().starts_with("usage_and_cost_"), "{m}");
        assert_eq!(v["searched"], json!(["originals", "exports", "translated_files", "reports"]));
    }
    // The list of reports does not show it to these either.
    for who in [&a.viewer, &b.admin] {
        assert_eq!(look(who, &sha).await["total"], 0);
    }
    // Who made it and has lost the role for it since does not find it.
    let (_, sha) = run(&a.operator, "access_review").await;
    assert_eq!(look(&a.operator, &sha).await["total"], 1);
    site.tamper(&format!("UPDATE grants SET role = 'viewer' WHERE user_id = '{}'", a.operator.id)).await;
    assert_eq!(look(&a.operator, &sha).await["total"], 0);
}

/// The parts of the transcript in a paper, each found by the line that translates it.
fn beside(context: &Value) -> Vec<String> {
    let source = context["segments"].as_array().unwrap();
    let of = |line: &Value| source.iter().find(|s| s["id"] == line["segment_id"]).expect("a line has its source")["text"].clone();
    context["rendition"]["segments"].as_array().unwrap().iter().map(|l| of(l).as_str().unwrap().to_owned()).collect()
}

/// B-37, B-38: what belongs to an earlier pass, or to one that is not known, can be read but does not leave Echoes.
#[tokio::test]
async fn what_belongs_to_an_earlier_pass_is_not_given_out() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    for recording in [true, false] {
        let mut c = match recording {
            true => plain(&site, &root, &a, "").await,
            false => Case::new(&site, &root, &a, "", false).await,
        };
        // An extraction that found nothing names no place that could tell its pass.
        let empty = a.operator.post(&c.path("/renditions"), json!({"kind": "extraction", "language": "en"})).await.ok();
        let work = site.claim(&["extraction"]).await.unwrap();
        let nothing = json!({"entities": [], "gaps": [], "empty_reason": "nothing_relevant"});
        assert_eq!(work.result(nothing).await.0, 204);
        c.renditions.push(empty["id"].as_str().unwrap().to_owned());
        c.renditions.push(c.render("summary").await);
        if !recording {
            c.renditions.push(c.translated_file().await);
        }
        let asked = async |refused: bool| {
            for (n, r) in c.renditions.iter().enumerate() {
                let v = a.viewer.get(&format!("/renditions/{r}")).await.ok();
                let listed = a.viewer.get(&c.path("")).await.ok()["renditions"].clone();
                let listed = listed.as_array().unwrap().iter().find(|x| x["id"] == **r).unwrap().clone();
                assert_eq!((&v["earlier"], &listed["earlier"]), (&json!(refused), &json!(refused)));
                assert!(!refused || v["stale"] == true, "{v}");
                let mut replies = vec![];
                if n == 3 {
                    replies.push(a.admin.get(&format!("/renditions/{r}/file?allow_stale=true")).await);
                } else {
                    for format in if recording && n == 0 {
                        &["docx", "pdf", "txt", "json", "srt", "vtt"][..]
                    } else {
                        &["docx", "pdf", "txt", "json"]
                    } {
                        let ask = json!({"format": format, "rendition_id": r, "allow_stale": true});
                        replies.push(a.admin.post(&c.path("/exports"), ask).await);
                    }
                }
                for reply in replies {
                    match refused {
                        true => {
                            assert_eq!(reply.json()["error"]["message"], "This belongs to an earlier transcript. Make a new one.");
                            reply.refused(409, "earlier_transcript");
                        }
                        false => assert_eq!(reply.status, 200),
                    }
                }
            }
        };
        asked(false).await;
        // Asked for before the new pass, handed out after it.
        site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
        let ask = json!({"format": "pdf", "rendition_id": c.renditions[0], "allow_stale": true});
        let waiting = a.admin.post(&c.path("/exports"), ask).await.ok()["id"].as_str().unwrap().to_owned();
        a.operator.post(&c.path("/reprocess"), json!({})).await.ok();
        c.read().await;
        assert!(site.claim(&["export"]).await.is_none());
        assert_eq!(a.admin.get(&format!("/jobs/{waiting}")).await.ok()["error"]["code"], "earlier_transcript");
        asked(true).await;
        // One from before the pass was noted, of which nobody can tell.
        let made = c.render("summary").await;
        a.admin.post(&c.path("/exports"), json!({"format": "pdf", "rendition_id": made})).await.ok();
        site.tamper(&format!("UPDATE renditions SET pass = NULL WHERE id = '{made}'")).await;
        c.renditions = vec![made];
        let ask = json!({"format": "pdf", "rendition_id": c.renditions[0], "allow_stale": true});
        a.admin.post(&c.path("/exports"), ask).await.refused(409, "earlier_transcript");
        site.sql("UPDATE jobs SET status = 'cancelled' WHERE status = 'queued'").await;
    }
}

/// B-31: a part that was joined to the one before it stays beside its line.
#[tokio::test]
async fn a_line_keeps_the_part_that_was_joined_to_another() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let c = plain(&site, &root, &a, "").await;
    c.part(0, "merge-next", json!({})).await.ok();
    a.admin.post(&c.path("/exports"), json!({"format": "pdf", "rendition_id": c.renditions[0], "allow_stale": true})).await.ok();
    let work = site.claim(&["export"]).await.unwrap();
    let found = beside(&work.context);
    assert_eq!(found.len(), 4);
    assert_eq!(found[1], "invois itu");
}
/// A recording with a translation.
async fn plain<'a>(site: &'a Site, root: &'a Person, a: &'a Office, template: &'a str) -> Case<'a> {
    let item = a.operator.upload(&a.workspace, "One", "internal", b"RIFF").await.ok()["id"].as_str().unwrap().to_owned();
    let mut c = Case { site, root, a, item, template, statement: String::new(), renditions: vec![], files: vec![], recording: true };
    c.read().await;
    c.renditions.push(c.render("translation").await);
    c
}

/// B-32: settling words where none are in dispute is no change.
#[tokio::test]
async fn keeping_words_that_nobody_disputes_changes_nothing() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let c = plain(&site, &root, &a, "").await;
    let before = (c.segments().await, a.admin.get(&c.path("")).await.ok()["transcript_version"].clone());
    let log = format!("SELECT count(*) FROM audit_log WHERE action = 'segment.accepted' AND object_id = '{}'", c.item);
    for body in [json!({"accept_words": true}), json!({"accept_words": true, "text": before.0[2]["text"]})] {
        let answer = c.change(2, body).await.ok();
        assert_eq!(answer["revision"], before.0[2]["revision"]);
    }
    assert_eq!((c.segments().await, a.admin.get(&c.path("")).await.ok()["transcript_version"].clone()), before);
    assert_eq!(site.count(&log).await, 0);
    assert_eq!(a.admin.get(&format!("/renditions/{}", c.renditions[0])).await.ok()["stale"], false);
    // Where something is in dispute it is one.
    c.change(0, json!({"accept_words": true})).await.ok();
    assert_eq!(site.count(&log).await, 1);
    assert_eq!(a.admin.get(&format!("/renditions/{}", c.renditions[0])).await.ok()["stale"], true);
}

/// B-36: a paper that holds no translation cannot be asked for with one.
#[tokio::test]
async fn a_translation_goes_only_into_papers_that_hold_one() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let new = json!({"department_id": a.department, "name": "Ours", "language": "en", "style": "qa",
        "header_fields": [{"key": "name", "label": "Name", "required": true}], "opening": "I say:", "closing": "That is all."});
    let template = a.admin.post("/templates", new).await.ok()["id"].as_str().unwrap().to_owned();
    let c = Case::new(&site, &root, &a, &template, true).await;
    let ask = async |body: Value| a.admin.post(&c.path("/exports"), body).await;
    let (translation, summary) = (&c.renditions[0], &c.renditions[1]);
    for format in ["section90a_pdf", "evidence_pack"] {
        ask(json!({"format": format, "rendition_id": translation})).await.refused(400, "invalid_request");
    }
    ask(json!({"format": "pdf", "rendition_id": translation, "statement_id": c.statement})).await.refused(400, "invalid_request");
    for format in ["srt", "vtt"] {
        ask(json!({"format": format, "rendition_id": summary})).await.refused(400, "invalid_request");
    }
    for format in ["docx", "pdf", "txt", "json", "srt", "vtt"] {
        ask(json!({"format": format, "rendition_id": translation})).await.ok();
    }
    for format in ["docx", "pdf", "txt", "json"] {
        ask(json!({"format": format, "rendition_id": summary})).await.ok();
    }
    ask(json!({"format": "pdf", "statement_id": c.statement})).await.ok();
    ask(json!({"format": "section90a_pdf"})).await.ok();
}

#[tokio::test]
async fn traditional_chinese_is_distinct_and_follows_the_source_revision() {
    let site = Site::new().await;
    let root = site.setup().await;
    let a = site.office(&root, "Alpha").await;
    let item = site.recording(&a.operator, &a.workspace, "One", "internal").await;
    let mut ids = vec![];
    for (code, line) in [("zh", "发票"), ("zh-Hant", "發票"), ("yue", "張單")] {
        let made = a.operator.post(&format!("/items/{item}/renditions"), json!({"kind":"translation","language":code})).await.ok();
        let work = site.claim(&["translate"]).await.unwrap();
        assert_eq!(work.context["target_language"], code);
        let lines: Vec<Value> =
            work.context["segments"].as_array().unwrap().iter().map(|s| json!({"segment_id":s["id"],"text":line})).collect();
        assert_eq!(work.result(json!({"segments":lines})).await.0, 204);
        let path = format!("/renditions/{}", made["id"].as_str().unwrap());
        let read = a.viewer.get(&path).await.ok();
        assert_eq!(read["segments"][0]["text"], line);
        assert_eq!(read["stale"], false);
        ids.push(path);
    }
    // Search is limited to titles and the source transcript.
    assert_eq!(a.viewer.post("/search", json!({"q":"發票"})).await.ok()["items"], json!([]));
    let transcript = a.viewer.get(&format!("/items/{item}/segments")).await.ok();
    let first = transcript["items"][0]["id"].as_str().unwrap();
    a.operator.patch(&format!("/segments/{first}"), json!({"text":"Changed","expected_revision":1})).await.ok();
    for path in ids {
        assert_eq!(a.viewer.get(&path).await.ok()["stale"], true);
    }
}
