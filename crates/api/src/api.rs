//! Route table. A route is added together with its description, and the same call mounts the handler
//! and writes the OpenAPI entry, so neither can exist without the other.

use crate::ctx::KeyScope;
use crate::shape;
use crate::state::AppState;
use axum::extract::DefaultBodyLimit;
use axum::handler::Handler;
use axum::routing::{MethodFilter, MethodRouter, on};
use axum::{Extension, Router};
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub struct Doc {
    summary: &'static str,
    tag: &'static str,
    note: Option<&'static str>,
    public: bool,
    key: Option<&'static str>,
    query: Vec<Value>,
    body: Option<Value>,
    status: u16,
    response: Option<Value>,
    content_type: &'static str,
    idempotent: bool,
    max_body: Option<usize>,
    headers: Vec<Value>,
}

/// Starts a route description. Without `ok` or `file` the route answers 204.
pub fn doc(tag: &'static str, summary: &'static str) -> Doc {
    Doc {
        summary,
        tag,
        note: None,
        public: false,
        key: None,
        query: vec![],
        body: None,
        status: 204,
        response: None,
        content_type: "application/json",
        idempotent: false,
        max_body: None,
        headers: vec![],
    }
}

fn schema_of<T: JsonSchema>() -> Value {
    let settings = schemars::generate::SchemaSettings::draft2020_12().with(|s| {
        s.inline_subschemas = true;
        s.meta_schema = None;
    });
    let schema = SchemaGenerator::new(settings).into_root_schema_for::<T>();
    let mut value = serde_json::to_value(schema).unwrap_or_default();
    if let Some(map) = value.as_object_mut() {
        map.remove("title");
    }
    value
}

impl Doc {
    pub fn note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }
    /// Needs no sign-in.
    pub fn public(mut self) -> Self {
        self.public = true;
        self
    }
    /// API keys with this scope may call the route. Without it, all API keys are refused.
    pub fn key(mut self, scope: &'static str) -> Self {
        self.key = Some(scope);
        self
    }
    pub fn query<T: JsonSchema>(mut self) -> Self {
        let schema = schema_of::<T>();
        let required: Vec<&str> = schema["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if let Some(props) = schema["properties"].as_object() {
            self.query = props
                .iter()
                .map(|(name, s)| json!({"name": name, "in": "query", "required": required.contains(&name.as_str()), "schema": s}))
                .collect();
        }
        self
    }
    pub fn body<T: JsonSchema>(mut self) -> Self {
        self.body = Some(json!({"application/json": {"schema": schema_of::<T>()}}));
        self
    }
    pub fn form<T: JsonSchema>(mut self) -> Self {
        self.body = Some(json!({"application/x-www-form-urlencoded": {"schema": schema_of::<T>()}}));
        self
    }
    /// A multipart body, described with the shape language.
    pub fn multipart(mut self, shape: &str) -> Self {
        self.body = Some(json!({"multipart/form-data": {"schema": shape::parse(shape)}}));
        self
    }
    pub fn ok(mut self, shape: &str) -> Self {
        self.status = 200;
        self.response = Some(shape::parse(shape));
        self
    }
    pub fn file(mut self, content_type: &'static str) -> Self {
        self.status = 200;
        self.content_type = content_type;
        self.response = Some(json!({"type": "string", "format": "binary"}));
        self
    }
    pub fn status_ok(mut self, status: u16, shape: &str) -> Self {
        self = self.ok(shape);
        self.status = status;
        self
    }
    pub fn raw_body(mut self) -> Self {
        self.body = Some(json!({"application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}));
        self
    }
    pub fn header(mut self, name: &'static str, description: &'static str) -> Self {
        self.headers
            .push(json!({"name": name, "in": "header", "required": true, "description": description, "schema": {"type": "string"}}));
        self
    }
    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
    pub fn idempotent(mut self) -> Self {
        self.idempotent = true;
        self
    }
    pub fn max_body(mut self, bytes: usize) -> Self {
        self.max_body = Some(bytes);
        self
    }
}

#[derive(Default)]
pub struct Api {
    methods: BTreeMap<&'static str, MethodRouter<AppState>>,
    paths: BTreeMap<String, Map<String, Value>>,
}

pub const PREFIX: &str = "/api/v1";

macro_rules! verbs {
    ($($name:ident $filter:ident),*) => {$(
        pub fn $name<H: Handler<T, AppState>, T: 'static>(&mut self, path: &'static str, handler: H, doc: Doc) {
            self.add(MethodFilter::$filter, stringify!($name), path, handler, doc);
        }
    )*};
}

impl Api {
    verbs!(get GET, post POST, put PUT, patch PATCH, delete DELETE);

    fn add<H: Handler<T, AppState>, T: 'static>(
        &mut self,
        filter: MethodFilter,
        method: &'static str,
        path: &'static str,
        handler: H,
        doc: Doc,
    ) {
        let mut route: MethodRouter<AppState> = on(filter, handler).layer(Extension(KeyScope(doc.key)));
        // Before sign-in nothing long is expected.
        let limit = doc.max_body.or(doc.public.then_some(16 * 1024));
        route = match limit {
            Some(usize::MAX) => route.layer(DefaultBodyLimit::disable()),
            Some(limit) => route.layer(DefaultBodyLimit::max(limit)),
            None => route,
        };
        let merged = match self.methods.remove(path) {
            Some(existing) => existing.merge(route),
            None => route,
        };
        self.methods.insert(path, merged);
        self.paths.entry(path.to_owned()).or_default().insert(method.to_owned(), operation(method, path, doc));
    }

    /// The finished router (without its prefix) and its OpenAPI document.
    pub fn finish(self) -> (Router<AppState>, Value) {
        let router = self.methods.into_iter().fold(Router::new(), |r, (path, methods)| r.route(path, methods));
        let paths: Map<String, Value> = self.paths.into_iter().map(|(p, ops)| (format!("{PREFIX}{p}"), Value::Object(ops))).collect();
        let document = json!({
            "openapi": "3.1.0",
            "info": {"title": "Echoes API", "version": env!("CARGO_PKG_VERSION"),
                "description": "Times are RFC 3339 text, ids are UUIDs and media times are whole milliseconds. Lists are {items, next}. \
        Browser sessions send the header X-Echoes: 1 with every request that is not a GET. API keys are sent as Authorization: Bearer."},
            "servers": [{"url": "/"}],
            "paths": paths,
            "components": {
                "schemas": shape::components(),
                "securitySchemes": {
                    "session": {"type": "apiKey", "in": "cookie", "name": crate::ctx::COOKIE},
                    "key": {"type": "http", "scheme": "bearer"}
                }
            }
        });
        (router, document)
    }
}

fn operation(method: &str, path: &str, doc: Doc) -> Value {
    let mut parameters: Vec<Value> = path
        .split('/')
        .filter_map(|p| p.strip_prefix('{')?.strip_suffix('}'))
        .map(|name| {
            let schema = if name == "kind" {
                json!({"type": "string"})
            } else if name == "n" {
                json!({"type": "integer"})
            } else {
                json!({"type": "string", "format": "uuid"})
            };
            json!({"name": name, "in": "path", "required": true, "schema": schema})
        })
        .collect();
    parameters.extend(doc.query);
    parameters.extend(doc.headers);
    if doc.idempotent {
        parameters.push(json!({"name": "Idempotency-Key", "in": "header", "required": false,
            "description": "Kept for 24 hours. A repeated request with the same key returns the first result.",
            "schema": {"type": "string", "maxLength": 200}}));
    }
    let mut security = vec![];
    if !doc.public {
        security.push(json!({"session": []}));
        if doc.key.is_some() {
            security.push(json!({"key": []}));
        }
    }
    let success = match doc.response {
        Some(schema) => {
            let content: serde_json::Map<String, Value> =
                doc.content_type.split(", ").map(|mime| (mime.to_owned(), json!({"schema":schema}))).collect();
            json!({"description": "Success", "content":content})
        }
        None => json!({"description": "Done"}),
    };
    let id = format!("{method}{}", path.replace(['{', '}'], "").replace(['/', '-', '.'], "_"));
    let mut op = json!({
        "operationId": id, "tags": [doc.tag], "summary": doc.summary, "parameters": parameters, "security": security,
        "responses": {
            doc.status.to_string(): success,
            "default": {"description": "Error", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Error"}}}}
        }
    });
    if let Some(note) = doc.note {
        op["description"] = note.into();
    }
    if let Some(scope) = doc.key {
        op["x-key-scope"] = scope.into();
    }
    if let Some(content) = doc.body {
        op["requestBody"] = json!({"required": true, "content": content});
    }
    op
}
