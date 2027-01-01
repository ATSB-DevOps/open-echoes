//! File types that are accepted, and downloads with byte ranges.

use crate::blob::Handle;
use crate::error::{AppError, Result};
use crate::state::AppState;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;

/// Kind of item and MIME type for a file name.
pub fn classify(filename: &str, recording: bool) -> Result<(&'static str, &'static str)> {
    let ending = filename.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    Ok(match ending.as_str() {
        "mp3" => ("audio", "audio/mpeg"),
        "wav" => ("audio", "audio/wav"),
        "m4a" | "aac" => ("audio", "audio/mp4"),
        "ogg" | "oga" | "opus" => ("audio", "audio/ogg"),
        "flac" => ("audio", "audio/flac"),
        "wma" => ("audio", "audio/x-ms-wma"),
        "amr" => ("audio", "audio/amr"),
        "webm" if recording => ("audio", "audio/webm"),
        "webm" => ("video", "video/webm"),
        "mp4" if recording => ("audio", "audio/mp4"),
        "mp4" | "m4v" => ("video", "video/mp4"),
        "mov" => ("video", "video/quicktime"),
        "mkv" => ("video", "video/x-matroska"),
        "avi" => ("video", "video/x-msvideo"),
        "mpg" | "mpeg" => ("video", "video/mpeg"),
        "3gp" => ("video", "video/3gpp"),
        "docx" => ("document", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "pptx" => ("document", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
        "xlsx" => ("document", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "pdf" => ("document", "application/pdf"),
        "txt" => ("document", "text/plain"),
        "md" | "markdown" => ("document", "text/markdown"),
        "html" | "htm" => ("document", "text/html"),
        "srt" => ("document", "application/x-subrip"),
        "vtt" => ("document", "text/vtt"),
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "webp" => ("image", "image/webp"),
        "tif" | "tiff" => ("image", "image/tiff"),
        "bmp" => ("image", "image/bmp"),
        "doc" | "xls" | "ppt" => {
            return Err(AppError::bad(
                "unsupported_type",
                "This is an old Office format. Save the file as docx, xlsx or pptx and upload it again.",
            ));
        }
        _ => {
            return Err(AppError::bad("unsupported_type", "Echoes cannot read this type of file."));
        }
    })
}

/// The last part of a path, without control characters.
pub fn clean_filename(name: &str) -> Result<String> {
    let name: String = name.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    crate::util::require_text(&name, "The file name", 255)
}
pub fn default_title(filename: &str) -> String {
    filename.rsplit_once('.').map_or(filename, |(stem, _)| stem).to_owned()
}

/// First and last byte asked for. Ok(None) means the whole file.
fn range(headers: &HeaderMap, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(value) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes=")) else {
        return Ok(None);
    };
    // Several ranges in one request may be answered with the whole file.
    let Some((from, to)) = value.split_once('-').filter(|_| !value.contains(',')) else {
        return Ok(None);
    };
    let (from, to) = match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(a), Ok(b)) if a <= b => (a, b.min(size.saturating_sub(1))),
        (Ok(a), Err(_)) if to.trim().is_empty() => (a, size.saturating_sub(1)),
        (Err(_), Ok(n)) if from.trim().is_empty() && n > 0 => (size.saturating_sub(n), size.saturating_sub(1)),
        _ => return Ok(None),
    };
    if size == 0 || from >= size { Err(()) } else { Ok(Some((from, to))) }
}

pub enum Show {
    Inline,
    Download,
}

/// Streams a file the caller may read. Decryption errors end the stream early, so the browser sees a broken download.
pub fn send(state: &AppState, headers: &HeaderMap, file: &Handle, show: Show) -> Result<Response> {
    let build = |r: axum::http::response::Builder, body: Body| r.body(body).map_err(AppError::internal);
    let (status, from, to) = match range(headers, file.size) {
        Ok(None) => (StatusCode::OK, 0, file.size),
        Ok(Some((from, to))) => (StatusCode::PARTIAL_CONTENT, from, to + 1),
        Err(()) => {
            let r = Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", file.size));
            return build(r, Body::empty());
        }
    };
    let kind = match show {
        Show::Inline => "inline",
        Show::Download => "attachment",
    };
    let ascii: String = file.name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_. ".contains(c) { c } else { '_' }).collect();
    let encoded: String = file
        .name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let mut r = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, HeaderValue::from_str(&file.mime).unwrap_or(HeaderValue::from_static("application/octet-stream")))
        .header(header::CONTENT_LENGTH, to - from)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_DISPOSITION, format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"));
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {from}-{}/{}", to - 1, file.size));
    }
    build(r, Body::from_stream(file.stream(state, from, to)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let ask = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::RANGE, v.parse().unwrap());
            range(&h, 100)
        };
        assert_eq!(ask("bytes=0-9"), Ok(Some((0, 9))));
        assert_eq!(ask("bytes=90-"), Ok(Some((90, 99))));
        assert_eq!(ask("bytes=-5"), Ok(Some((95, 99))));
        assert_eq!(ask("bytes=50-500"), Ok(Some((50, 99))));
        assert_eq!(ask("bytes=100-"), Err(()));
        assert_eq!(ask("bytes=0-1,5-6"), Ok(None));
        assert_eq!(range(&HeaderMap::new(), 100), Ok(None));
    }

    #[test]
    fn names_and_types() {
        assert_eq!(clean_filename("C:\\a\\b.docx").unwrap(), "b.docx");
        assert_eq!(classify("x.WEBM", true).unwrap().0, "audio");
        assert_eq!(classify("x.webm", false).unwrap().0, "video");
        assert!(classify("macro.docm", false).is_err());
        assert_eq!(default_title("a.b.pdf"), "a.b");
    }
}
