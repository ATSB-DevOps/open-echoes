//! One error type for every handler. The request id is added by the request layer.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

pub type Result<T, E = AppError> = std::result::Result<T, E>;

#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retry_after: Option<u64>,
    /// How many of the things that the code is about. Sent as "count".
    pub count: Option<i64>,
    /// The number of the file in a list that the code is about. Sent as "file".
    pub file: Option<u16>,
    /// The parts of a statement that the code is about. Sent as "blocks".
    pub blocks: Option<Box<[String]>>,
    /// Who has not signed yet. Sent as "signers".
    pub signers: Option<Box<[&'static str]>>,
    /// Kept for the operational log, never sent to the client.
    pub source: Option<anyhow::Error>,
}

impl AppError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry_after: None,
            count: None,
            file: None,
            blocks: None,
            signers: None,
            source: None,
        }
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "This does not exist, or you do not have access to it.")
    }
    pub fn unauthenticated() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthenticated", "Please sign in.")
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }
    pub fn denied(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }
    pub fn bad(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::bad("invalid_request", message)
    }
    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }
    pub fn rate_limited(seconds: u64) -> Self {
        let mut e = Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", format!("Too many requests. Try again in {seconds} seconds."));
        e.retry_after = Some(seconds.max(1));
        e
    }
    fn unavailable(source: sqlx::Error) -> Self {
        let mut e = Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "The database does not answer right now. Please try again in a moment.",
        );
        (e.retry_after, e.source) = (Some(5), Some(source.into()));
        e
    }
    pub fn internal(source: impl Into<anyhow::Error>) -> Self {
        let mut e = Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong on the server.");
        e.source = Some(source.into());
        e
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        let code = error.as_database_error().and_then(|d| d.code()).unwrap_or_default().into_owned();
        match code.as_str() {
            "EC002" => Self::conflict("statement_locked", "This statement is locked and cannot be changed."),
            "EC003" => Self::conflict("legal_hold", "This item is on legal hold."),
            "40001" | "40P01" => {
                let mut e =
                    Self::new(StatusCode::SERVICE_UNAVAILABLE, "busy", "Someone else changed this at the same moment. Please try again.");
                e.retry_after = Some(1);
                e
            }
            // Shutting down, starting up, out of connections or of memory, or the connection broke.
            "57P01" | "57P02" | "57P03" | "53300" | "53200" | "08000" | "08003" | "08006" => Self::unavailable(error),
            _ if matches!(error, sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed) => Self::unavailable(error),
            _ => Self::internal(error),
        }
    }
}
impl From<anyhow::Error> for AppError {
    fn from(error: anyhow::Error) -> Self {
        Self::internal(error)
    }
}
impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self::internal(error)
    }
}
impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error)
    }
}

/// Travels with an error response so that the request layer can add the request id and log the cause.
#[derive(Clone)]
pub struct ErrorInfo {
    pub code: &'static str,
    pub message: String,
    pub count: Option<i64>,
    pub file: Option<u16>,
    pub blocks: Option<Box<[String]>>,
    pub signers: Option<Box<[&'static str]>>,
    pub cause: Option<String>,
}
impl ErrorInfo {
    pub fn body(&self) -> Value {
        let mut error = json!({"code": self.code, "message": self.message});
        if let Some(count) = self.count {
            error["count"] = count.into();
        }
        if let Some(file) = self.file {
            error["file"] = file.into();
        }
        if let Some(blocks) = &self.blocks {
            error["blocks"] = json!(blocks);
        }
        if let Some(signers) = &self.signers {
            error["signers"] = json!(signers);
        }
        json!({"error": error})
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let cause = self.source.map(|s| format!("{s:#}"));
        let info = ErrorInfo {
            code: self.code,
            message: self.message,
            count: self.count,
            file: self.file,
            blocks: self.blocks,
            signers: self.signers,
            cause,
        };
        let mut response = (self.status, Json(info.body())).into_response();
        if let Some(seconds) = self.retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response.extensions_mut().insert(info);
        response
    }
}
