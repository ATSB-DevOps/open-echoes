//! The parts of a report: figures, tables and what they mean, and how they are written as CSV.
//!
//! A JSON report is for programs: it keeps codes, milliseconds and bytes. In all others codes become plain names.

use super::{LOCAL, names};
use crate::content::{self, Keyring};
use crate::error::Result;
use crate::state::AppState;
use crate::util::{TIMEZONE, parse_time};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::macros::format_description;
use uuid::Uuid;

/// Picks English or Malay wording.
#[derive(Clone, Copy)]
pub struct Words {
    pub ms: bool,
}
impl Words {
    pub fn t(self, en: &'static str, ms: &'static str) -> &'static str {
        if self.ms { ms } else { en }
    }
    /// From {en, ms}.
    pub fn pick(self, labels: &Value) -> Value {
        labels[if self.ms { "ms" } else { "en" }].clone()
    }
}
/// key, English label, Malay label, type. The type is one that every reader knows, one of `names`, or "item".
pub type Column = (&'static str, &'static str, &'static str, &'static str);
const TYPES: [&str; 10] = ["text", "int", "number", "percent", "usd", "duration_ms", "bytes", "date", "datetime", "bool"];

pub struct Sheet {
    pub w: Words,
    pub totals_only: bool,
    /// Keeps the codes.
    pub coded: bool,
    summary: Vec<Value>,
    sections: Vec<Value>,
    definitions: Vec<Value>,
}
macro_rules! cells {
    ($($v:expr),* $(,)?) => { vec![$(json!($v)),*] };
}
pub(super) use cells;

impl Sheet {
    pub fn new(w: Words, totals_only: bool, coded: bool) -> Self {
        Self { w, totals_only, coded, summary: vec![], sections: vec![], definitions: vec![] }
    }
    fn label(&self, en: &str, ms: &str, kind: &str) -> String {
        format!("{}{}", if self.w.ms { ms } else { en }, if kind == "usd" { " (USD)" } else { "" })
    }
    pub fn fact(&mut self, en: &'static str, ms: &'static str, kind: &str, value: impl serde::Serialize) {
        self.summary.push(json!({"label": self.label(en, ms, kind), "type": kind, "value": value}));
    }
    pub fn means(&mut self, term: (&'static str, &'static str), meaning: (&'static str, &'static str)) {
        self.definitions.push(json!({"term": self.w.t(term.0, term.1), "meaning": self.w.t(meaning.0, meaning.1)}));
    }
    /// `rows` hold the values in the order of the columns.
    pub fn table(
        &mut self,
        title: (&'static str, &'static str),
        note: Option<(&'static str, &'static str)>,
        columns: &[Column],
        rows: Vec<Vec<Value>>,
    ) {
        let head: Vec<Value> = columns.iter().map(|c| json!({"key": c.0, "label": self.label(c.1, c.2, c.3), "type": c.3})).collect();
        let rows: Vec<Value> =
            rows.into_iter().map(|r| columns.iter().map(|c| c.0.to_owned()).zip(r).collect::<serde_json::Map<_, _>>().into()).collect();
        self.sections
            .push(json!({"title": self.w.t(title.0, title.1), "note": note.map(|n| self.w.t(n.0, n.1)), "columns": head, "rows": rows}));
    }
    /// A table whose rows are single items, people or acts. A report about the whole system has none.
    pub fn list(
        &mut self,
        title: (&'static str, &'static str),
        note: Option<(&'static str, &'static str)>,
        columns: &[Column],
        rows: Vec<Vec<Value>>,
    ) {
        if !self.totals_only {
            self.table(title, note, columns, rows);
        }
    }

    /// Puts the title of each item before its id. Every item in a list is one that the reader may open. Returns the items
    /// whose title is now in the report.
    pub async fn add_titles(&mut self, conn: &mut PgConnection, state: &AppState) -> Result<Vec<Uuid>> {
        let ids: Vec<Uuid> = self
            .sections
            .iter()
            .filter(|s| item_column(s).is_some())
            .flat_map(|s| s["rows"].as_array().into_iter().flatten().filter_map(|r| r["item"].as_str()?.parse().ok()))
            .collect();
        let rows: Vec<crate::authz::ItemRow> =
            sqlx::query_as("SELECT * FROM items WHERE id = ANY($1)").bind(&ids).fetch_all(&mut *conn).await?;
        let mut ring = Keyring::new(state);
        let (mut titles, mut named) = (HashMap::new(), vec![]);
        for row in &rows {
            let key = ring.item(&mut *conn, row).await?;
            let title = match &key {
                Some(_) => content::title(key.as_ref(), row)?,
                None => self.w.t("Disposed item", "Item yang dilupuskan").to_owned(),
            };
            titles.insert(row.id.to_string(), title);
            named.extend(key.map(|_| row.id));
        }
        let label = self.w.t("Item", "Item");
        for section in &mut self.sections {
            let Some(at) = item_column(section) else { continue };
            if let Some(columns) = section["columns"].as_array_mut() {
                columns.insert(at, json!({"key": "title", "label": label, "type": "text"}));
            }
            for row in section["rows"].as_array_mut().into_iter().flatten() {
                let title = row["item"].as_str().and_then(|id| titles.get(id)).cloned();
                row["title"] = json!(title);
            }
        }
        Ok(named)
    }

    pub fn finish(mut self) -> Value {
        for section in &mut self.sections {
            let kinds: Vec<(String, String)> = section["columns"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter(|c| !c["type"].as_str().is_some_and(|t| TYPES.contains(&t)))
                .map(|c| {
                    let kind = c["type"].as_str().unwrap_or("").to_owned();
                    c["type"] = "text".into();
                    (c["key"].as_str().unwrap_or("").to_owned(), kind)
                })
                .collect();
            if self.coded {
                continue;
            }
            for row in section["rows"].as_array_mut().into_iter().flatten() {
                for (key, kind) in &kinds {
                    if let Some(code) = row[key].as_str() {
                        row[key] = names::plain(kind, code, self.w).into();
                    }
                }
            }
        }
        json!({"definitions": self.definitions, "summary": self.summary, "notes": [], "sections": self.sections})
    }
}
fn item_column(section: &Value) -> Option<usize> {
    section["columns"].as_array()?.iter().position(|c| c["type"] == "item")
}

/// One cell.
pub fn field(v: &Value) -> String {
    let text = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    // Quoted, and never taken for a formula. Negative numbers do not occur.
    let risky = v.is_string() && text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    format!("\"{}{}\"", if risky { "'" } else { "" }, text.replace('"', "\"\""))
}
fn local(v: &Value, day: bool) -> Value {
    // A plain day stands for itself.
    let Some(at) = v.as_str().filter(|t| t.len() > 10).and_then(|t| parse_time(t, false).ok()) else {
        return v.clone();
    };
    let at = at.to_offset(LOCAL);
    let text = if day {
        at.format(format_description!("[year]-[month]-[day]"))
    } else {
        at.format(format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"))
    };
    text.map_or_else(|_| v.clone(), Value::from)
}
/// A value as people and spreadsheets read it; `unit` says in what.
fn shown(v: &Value, kind: &str, w: Words) -> Value {
    let number = v.as_f64();
    match (kind, number) {
        ("usd", Some(n)) => format!("{n:.4}").into(),
        ("percent", Some(n)) => format!("{:.1}", n * 100.0).into(),
        ("number", Some(n)) => format!("{n:.2}").into(),
        ("bytes", Some(n)) => format!("{:.3}", n / 1e6).into(),
        ("duration_ms", Some(n)) => {
            let s = (n / 1000.0).round() as i64;
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60).into()
        }
        ("date", _) => local(v, true),
        ("datetime", _) => local(v, false),
        ("bool", _) => v.as_bool().map_or(Value::Null, |b| if b { w.t("Yes", "Ya") } else { w.t("No", "Tidak") }.into()),
        _ => v.clone(),
    }
}
fn unit(kind: &str, w: Words) -> &'static str {
    match kind {
        "percent" => " (%)",
        "bytes" => " (MB)",
        "duration_ms" => w.t(" (h:mm:ss)", " (j:mm:ss)"),
        _ => "",
    }
}

/// All tables one after the other, each with its title, under a heading that says what this is.
pub fn csv(report: &Value) -> String {
    let w = Words { ms: report["locale"] == "ms" };
    let mut out = String::from("\u{feff}");
    let mut line = |cells: Vec<String>| {
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    };
    let text = |s: &str| field(&json!(s));
    let head = |v: &Value| text(&format!("{}{}", v["label"].as_str().unwrap_or(""), unit(v["type"].as_str().unwrap_or(""), w)));
    let cell = |v: &Value, kind: &Value| field(&shown(v, kind.as_str().unwrap_or(""), w));
    line(vec![text(w.t("Report", "Laporan")), field(&report["title"])]);
    line(vec![text(w.t("Organisation", "Organisasi")), field(&report["organisation"])]);
    line(vec![text(w.t("About", "Mengenai")), field(&report["scope"])]);
    line(vec![text(w.t("First day", "Hari pertama")), field(&report["period"]["from"])]);
    line(vec![text(w.t("Last day", "Hari terakhir")), field(&report["period"]["to"])]);
    line(vec![text(w.t("Made by", "Dibuat oleh")), field(&report["run_by"])]);
    line(vec![text(w.t("Made at", "Dibuat pada")), field(&local(&report["run_at"], false))]);
    line(vec![text(w.t("Time zone", "Zon waktu")), text(&format!("{TIMEZONE} (UTC+08:00)"))]);
    let items = |v: &Value| v.as_array().cloned().unwrap_or_default();
    for f in items(&report["summary"]) {
        line(vec![head(&f), cell(&f["value"], &f["type"])]);
    }
    for d in items(&report["definitions"]) {
        line(vec![field(&d["term"]), field(&d["meaning"])]);
    }
    for section in items(&report["sections"]) {
        let columns = items(&section["columns"]);
        line(vec![]);
        line(vec![field(&section["title"])]);
        line(columns.iter().map(head).collect());
        for row in items(&section["rows"]) {
            line(columns.iter().map(|c| cell(&row[c["key"].as_str().unwrap_or("")], &c["type"])).collect());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_for_people() {
        let w = Words { ms: false };
        let is = |v: Value, kind: &str, text: &str| assert_eq!(shown(&v, kind, w), text, "{kind}");
        is(json!(0.123456), "usd", "0.1235");
        is(json!(2), "usd", "2.0000");
        is(json!(90_061_500), "duration_ms", "25:01:02");
        is(json!(0.1234), "percent", "12.3");
        is(json!(1_500_000), "bytes", "1.500");
        is(json!("2026-12-26T16:30:00Z"), "date", "2026-12-27");
        is(json!("2026-12-26T16:30:00Z"), "datetime", "2026-12-27 00:30:00");
        is(json!("2026-12-26"), "date", "2026-12-26");
        is(json!(true), "bool", "Yes");
        assert_eq!(shown(&Value::Null, "usd", w), Value::Null);
        assert_eq!(field(&json!("=1+1")), "\"'=1+1\"");
    }
}
