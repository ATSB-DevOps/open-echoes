//! Plain names for the codes in reports, in the words of the web app.

use super::sheet::Words;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

/// code, English, Malay
type Names = &'static [(&'static str, &'static str, &'static str)];

const ITEM_KIND: Names = &[
    ("audio", "Audio", "Audio"),
    ("video", "Video", "Video"),
    ("document", "Document", "Dokumen"),
    ("image", "Image", "Imej"),
    ("web", "Web page", "Laman web"),
];
const ITEM_STATUS: Names = &[
    ("uploaded", "Waiting to start", "Menunggu giliran"),
    ("processing", "Being processed", "Sedang diproses"),
    ("needs_review", "Needs review", "Perlu disemak"),
    ("certified", "Certified", "Disahkan"),
    ("failed", "Could not be processed", "Gagal diproses"),
    ("disposed", "Disposed", "Dilupuskan"),
];
const STATEMENT_STATUS: Names = &[
    ("draft", "Draft", "Draf"),
    ("in_review", "In review", "Dalam semakan"),
    ("read_back", "Read back", "Telah dibacakan semula"),
    ("signed", "Signed", "Ditandatangani"),
    ("locked", "Locked", "Dikunci"),
];
const PURPOSE: Names = &[
    ("transcribe", "Transcription", "Transkripsi"),
    ("translate", "Translation", "Terjemahan"),
    ("summary", "Summary", "Ringkasan"),
    ("extract", "Finding facts", "Mencari fakta"),
    ("statement_draft", "Statement draft", "Draf pernyataan"),
    ("ocr", "Reading scans", "Membaca imbasan"),
    ("describe_picture", "Picture description", "Penerangan gambar"),
    ("models", "Model list", "Senarai model"),
    ("key_test", "Connection test", "Ujian sambungan"),
];
const ROLE: Names = &[("viewer", "Viewer", "Pembaca"), ("operator", "Operator", "Pengendali"), ("admin", "Admin", "Pentadbir")];
const SCOPE: Names = &[
    ("platform", "Whole system", "Seluruh sistem"),
    ("department", "Department", "Jabatan"),
    ("workspace", "Case or project", "Kes atau projek"),
];
const GIVEN_BY: Names = &[("manual", "An administrator", "Pentadbir"), ("oidc", "Single sign-on group", "Kumpulan log masuk tunggal")];
const REFUSAL: Names = &[
    ("destination_changed", "AI destination changed", "Destinasi AI berubah"),
    ("masking", "Text protection failed", "Perlindungan teks gagal"),
    ("model_busy", "AI server busy", "Pelayan AI sibuk"),
    ("address_not_allowed", "Server address blocked", "Alamat pelayan disekat"),
    ("ai_disabled", "AI is switched off for the installation", "AI dimatikan bagi seluruh sistem"),
    ("no_key", "No Google API key is set", "Kunci API Google belum ditetapkan"),
    ("department_ai_disabled", "AI is switched off for the department", "AI dimatikan bagi jabatan"),
    ("classification", "Too sensitive for AI under the department's rules", "Terlalu sensitif untuk AI mengikut peraturan jabatan"),
    ("free_tier", "The Google key is on the free tier: public items only", "Kunci Google adalah percuma: item umum sahaja"),
    ("cost_cap", "The daily cost limit was reached", "Had kos harian telah dicapai"),
];
const LANGUAGE: Names = &[
    ("zh-Hant", "Traditional Chinese", "Cina Tradisional"),
    ("fr", "French", "Perancis"),
    ("de", "German", "Jerman"),
    ("es", "Spanish", "Sepanyol"),
    ("pt", "Portuguese", "Portugis"),
    ("it", "Italian", "Itali"),
    ("nl", "Dutch", "Belanda"),
    ("ru", "Russian", "Rusia"),
    ("uk", "Ukrainian", "Ukraine"),
    ("pl", "Polish", "Poland"),
    ("cs", "Czech", "Czech"),
    ("ro", "Romanian", "Romania"),
    ("hu", "Hungarian", "Hungary"),
    ("el", "Greek", "Yunani"),
    ("tr", "Turkish", "Turki"),
    ("sv", "Swedish", "Sweden"),
    ("da", "Danish", "Denmark"),
    ("no", "Norwegian", "Norway"),
    ("fi", "Finnish", "Finland"),
    ("fil", "Filipino", "Filipino"),
    ("und", "Language not noted", "Bahasa tidak dicatat"),
    ("ms", "Malay", "Melayu"),
    ("en", "English", "Inggeris"),
    ("zh", "Mandarin Chinese", "Mandarin"),
    ("ta", "Tamil", "Tamil"),
    ("id", "Indonesian", "Indonesia"),
    ("yue", "Cantonese", "Kantonis"),
    ("bn", "Bengali", "Benggali"),
    ("ne", "Nepali", "Nepal"),
    ("my", "Burmese", "Burma"),
    ("th", "Thai", "Thai"),
    ("vi", "Vietnamese", "Vietnam"),
    ("hi", "Hindi", "Hindi"),
    ("ur", "Urdu", "Urdu"),
    ("ar", "Arabic", "Arab"),
    ("tl", "Filipino", "Filipino"),
    ("ja", "Japanese", "Jepun"),
    ("ko", "Korean", "Korea"),
];
const OBJECT: Names = &[
    ("user", "Person", "Orang"),
    ("department", "Department", "Jabatan"),
    ("workspace", "Case or project", "Kes atau projek"),
    ("break_glass", "Emergency access", "Akses kecemasan"),
    ("grant", "Access", "Akses"),
    ("settings", "Settings", "Tetapan"),
    ("api_key", "Key of another system", "Kunci sistem lain"),
    ("service_account", "Another system", "Sistem lain"),
    ("admin_proposal", "Proposed admin", "Cadangan pentadbir"),
    ("oidc_rule", "Rule of a sign-in group", "Peraturan kumpulan log masuk"),
    ("address", "Network address", "Alamat rangkaian"),
    ("installation", "Installation", "Pemasangan"),
];
static ACTION: LazyLock<HashMap<String, [String; 2]>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../assets/actions.json")).unwrap_or_default());

/// The name of an audit action, if it has one.
pub fn action(code: &str, w: Words) -> Option<&'static str> {
    ACTION.get(code).map(|n| n[w.ms as usize].as_str())
}
fn of(names: Names, code: &str, w: Words) -> String {
    names.iter().find(|n| n.0 == code).map_or_else(|| code.replace('_', " "), |n| w.t(n.1, n.2).to_owned())
}
/// `kind` is the type of the column. A code without a name is shown as it is, never hidden.
pub fn plain(kind: &str, code: &str, w: Words) -> String {
    match kind {
        "item_kind" => of(ITEM_KIND, code, w),
        "item_status" => of(ITEM_STATUS, code, w),
        "statement_status" => of(STATEMENT_STATUS, code, w),
        "purposes" => code.split(", ").map(|c| of(PURPOSE, c, w)).collect::<Vec<_>>().join(", "),
        "role" => of(ROLE, code, w),
        "scope" => of(SCOPE, code, w),
        "given_by" => of(GIVEN_BY, code, w),
        "refusal" => of(REFUSAL, code, w),
        "language" => match LANGUAGE.iter().find(|n| n.0 == code || Some(n.0) == code.split('-').next()) {
            Some(n) => w.t(n.1, n.2).to_owned(),
            None => code.to_owned(),
        },
        "object" => of(OBJECT, code, w),
        "action" => action(code, w).unwrap_or(code).to_owned(),
        "actor" => match code.strip_prefix("server operator") {
            Some(who) => format!("{}{who}", w.t("Server operator", "Pengendali pelayan")),
            None if code == "worker" => w.t("Processing", "Pemprosesan").to_owned(),
            None if code == "system" => w.t("Echoes itself", "Echoes sendiri").to_owned(),
            None => code.to_owned(),
        },
        "detail" => detail(code),
        _ => code.to_owned(),
    }
}
/// {"a_b": 1, "c": "d"} as "a b: 1; c: d".
fn detail(text: &str) -> String {
    let Ok(Value::Object(map)) = serde_json::from_str(text) else {
        return text.to_owned();
    };
    let value = |v: Value| match v {
        Value::String(s) => s,
        other => other.to_string(),
    };
    map.into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| format!("{}: {}", k.replace('_', " "), value(v)))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_names() {
        let (en, ms) = (Words { ms: false }, Words { ms: true });
        assert_eq!(
            (plain("purposes", "ocr, statement_draft", en), plain("language", "ms-MY", ms)),
            ("Reading scans, Statement draft".into(), "Melayu".into())
        );
        assert_eq!((action("break_glass.opened", en), action("nothing", en)), (Some("Opened emergency access"), None));
        assert_eq!(plain("purposes", "some_new_work", en), "some new work");
        assert_eq!(plain("detail", r#"{"key_id":null,"minutes":5,"reason":"a, b"}"#, en), "minutes: 5; reason: a, b");
        assert!(ACTION.values().all(|n| n.iter().all(|t| !t.is_empty())) && ACTION.len() > 100);
    }
}
