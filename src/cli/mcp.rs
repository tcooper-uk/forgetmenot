//! A Model Context Protocol server over HTTP or standard input and output. It lets coding agents save,
//! find, and delete notes. Over HTTP, each POST to `/mcp` carries one JSON-RPC 2.0
//! message, and the reply is a JSON body (the Streamable HTTP transport
//! without streaming).

use std::{net::Ipv4Addr, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use super::{
    DISPLAY_LIMIT, LIST_LIMIT,
    documents::{DocumentAccess, DocumentNote, prepare_notes},
};
use crate::{
    memory::{self, Kind, Memory, NoteEdit, NoteFilter, NoteMetadata, NoteStore, Scope},
    models::{Bge, GteRerank},
    storage::LanceStore,
};

const ENDPOINT: &str = "/mcp";
const HEAD_LIMIT: usize = 16 * 1024;
const BODY_LIMIT: usize = 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(10);

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Reads one JSON-RPC message per line from standard input and writes each
/// reply as one line, until the client closes standard input.
pub async fn stdio(db: PathBuf, documents: DocumentAccess) -> Result<()> {
    let mut server = Server::new(db, documents);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle(&line).await {
            stdout.write_all(reply.to_string().as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

/// Serves MCP at `/mcp` on the loopback address until the process stops.
pub async fn run(db: PathBuf, documents: DocumentAccess, port: u16) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .context("open the local port")?;
    let port = listener.local_addr()?.port();
    println!("http://127.0.0.1:{port}{ENDPOINT}");
    let mut server = Server::new(db, documents);
    loop {
        let (stream, _) = listener.accept().await?;
        // One request at a time is enough for local agents, and the models
        // need exclusive use.
        if let Err(error) = serve(&mut server, stream, port).await {
            eprintln!("request failed: {error:#}");
        }
    }
}

/// Reads one request, answers it, and closes the connection.
async fn serve(server: &mut Server, mut stream: TcpStream, port: u16) -> Result<()> {
    // The timeout covers only the read, because a tool call can take long.
    let request = timeout(READ_TIMEOUT, read_request(&mut stream))
        .await
        .context("read the request")??;
    let Some((head, body)) = request else {
        return Ok(());
    };
    let mut lines = head.lines();
    let mut start = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (start.next().unwrap_or(""), start.next().unwrap_or(""));
    let headers: Vec<(&str, &str)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| *value)
    };

    // Refuse other host names and any browser origin. This blocks DNS
    // rebinding and requests from web pages.
    let host_ok = header("host").is_some_and(|host| {
        [format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host.to_owned())
    });
    let (status, reason, reply) = if !host_ok || header("origin").is_some() {
        (403, "Forbidden", Some(json!({"error": "forbidden"})))
    } else if path != ENDPOINT {
        (404, "Not Found", Some(json!({"error": "not found"})))
    } else if method != "POST" {
        (
            405,
            "Method Not Allowed",
            Some(json!({"error": "use POST"})),
        )
    } else {
        match server.handle(&body).await {
            Some(reply) => (200, "OK", Some(reply)),
            None => (202, "Accepted", None),
        }
    };
    let body = reply.map(|reply| reply.to_string()).unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Allow: POST\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

/// Reads the request head and the body that `Content-Length` announces.
async fn read_request(stream: &mut TcpStream) -> Result<Option<(String, String)>> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let split = loop {
        if let Some(index) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break index + 4;
        }
        let count = stream.read(&mut chunk).await?;
        if count == 0 || data.len() > HEAD_LIMIT {
            return Ok(None);
        }
        data.extend_from_slice(&chunk[..count]);
    };
    let head = String::from_utf8_lossy(&data[..split]).into_owned();
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if length > BODY_LIMIT {
        return Ok(None);
    }
    while data.len() < split + length {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Ok(None);
        }
        data.extend_from_slice(&chunk[..count]);
    }
    let body = String::from_utf8_lossy(&data[split..split + length]).into_owned();
    Ok(Some((head, body)))
}

/// The models load on first use, so the server starts fast and `forget`
/// never loads them.
struct Server {
    db: PathBuf,
    documents: DocumentAccess,
    memory: Option<Memory<Bge, LanceStore>>,
    reranker: Option<GteRerank>,
}

impl Server {
    fn new(db: PathBuf, documents: DocumentAccess) -> Self {
        Self {
            db,
            documents,
            memory: None,
            reranker: None,
        }
    }

    /// Returns the reply, or nothing for a notification.
    async fn handle(&mut self, line: &str) -> Option<Value> {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return Some(error(Value::Null, -32700, "parse error"));
        };
        let id = request.get("id").cloned()?;
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools(self.documents.enabled())})),
            "tools/call" => Ok(self.call(&params).await),
            _ => Err(error(id.clone(), -32601, "method not found")),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(reply) => reply,
        })
    }

    async fn call(&mut self, params: &Value) -> Value {
        let arguments = &params["arguments"];
        let outcome = match params["name"].as_str().unwrap_or_default() {
            "remember" => self.remember(arguments).await,
            "edit" => self.edit(arguments).await,
            "recall" => self.recall(arguments).await,
            "forget" => self.forget(arguments).await,
            "list" => self.list(arguments).await,
            name @ ("document_create" | "document_update" | "document_read" | "document_list"
            | "document_publish" | "document_delete")
                if self.documents.enabled() =>
            {
                self.document_call(name, arguments).await
            }
            other => Err(anyhow::anyhow!("unknown tool: {other}")),
        };
        match outcome {
            Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
            Err(failure) => {
                json!({"content": [{"type": "text", "text": format!("{failure:#}")}], "isError": true})
            }
        }
    }

    fn memory(&mut self) -> Result<&Memory<Bge, LanceStore>> {
        if self.memory.is_none() {
            self.memory = Some(Memory::new(Bge::load()?, LanceStore::new(&self.db)));
        }
        Ok(self.memory.as_ref().expect("the memory is loaded"))
    }

    async fn remember(&mut self, arguments: &Value) -> Result<String> {
        let note = required(arguments, "note")?;
        let metadata = NoteMetadata {
            source: optional(arguments, "source")?.map(str::to_owned),
            scope: parse_scope(&arguments["scope"])?,
            kind: parse_kind(&arguments["kind"])?,
            work_item: optional(arguments, "work_item")?.map(str::to_owned),
            source_revision: None,
        };
        self.memory()?.remember(note, metadata).await
    }

    async fn edit(&self, arguments: &Value) -> Result<String> {
        let id = required(arguments, "id")?;
        let edit = NoteEdit {
            source: arguments
                .get("source")
                .map(|_| optional(arguments, "source").map(|value| value.map(str::to_owned)))
                .transpose()?,
            kind: arguments.get("kind").map(parse_kind).transpose()?,
            scope: arguments.get("scope").map(parse_scope).transpose()?,
            work_item: arguments
                .get("work_item")
                .map(|_| optional(arguments, "work_item").map(|value| value.map(str::to_owned)))
                .transpose()?,
        };
        Ok(LanceStore::new(&self.db).edit(id, edit).await?.to_string())
    }

    async fn recall(&mut self, arguments: &Value) -> Result<String> {
        let query = required(arguments, "query")?;
        let rerank = arguments["rerank"].as_bool().unwrap_or(false);
        let filter = note_filter(arguments)?;
        let mut matches = self.memory()?.recall(query, &filter).await?;
        if rerank && !matches.is_empty() {
            if self.reranker.is_none() {
                self.reranker = Some(GteRerank::load()?);
            }
            let reranker = self.reranker.as_mut().expect("the reranker is loaded");
            memory::rerank(reranker, query, &mut matches)?;
        }
        matches.truncate(DISPLAY_LIMIT);
        Ok(serde_json::to_string_pretty(&matches)?)
    }

    async fn list(&self, arguments: &Value) -> Result<String> {
        let store = LanceStore::new(&self.db);
        if arguments["sources"].as_bool().unwrap_or(false) {
            anyhow::ensure!(
                arguments["source"].is_null() && arguments["limit"].is_null(),
                "sources cannot be used with source or limit"
            );
            anyhow::ensure!(
                ["scope", "include_global", "kind", "work_item"]
                    .iter()
                    .all(|name| arguments[name].is_null()),
                "sources cannot be used with note filters"
            );
            return Ok(serde_json::to_string_pretty(&store.sources().await?)?);
        }
        let limit = list_limit(arguments)?;
        let notes = store.list(&note_filter(arguments)?, limit).await?;
        Ok(serde_json::to_string_pretty(&notes)?)
    }

    async fn forget(&self, arguments: &Value) -> Result<String> {
        let store = LanceStore::new(&self.db);
        let scope = parse_scope(&arguments["scope"])?;
        let removed = match (optional(arguments, "source")?, optional(arguments, "id")?) {
            (Some(source), None) => store.forget(source, scope.as_ref()).await?,
            (None, Some(id)) => {
                anyhow::ensure!(scope.is_none(), "scope requires a source");
                store.forget_id(id).await?
            }
            _ => anyhow::bail!("give exactly one of source or id"),
        };
        Ok(removed.to_string())
    }

    async fn document_call(&mut self, name: &str, args: &Value) -> Result<String> {
        let store = self.documents.store()?;
        let markdown = || {
            args["markdown"]
                .as_str()
                .context("markdown must be a string")
        };
        let id = || required(args, "id");
        let revision = || {
            args["revision"]
                .as_u64()
                .filter(|value| *value > 0)
                .context("revision must be a positive integer")
        };
        let result = match name {
            "document_create" => {
                let scope = parse_scope(&args["scope"])?.context("a document requires a scope")?;
                let document = store
                    .create(
                        required(args, "title")?.to_owned(),
                        scope,
                        markdown()?.to_owned(),
                    )
                    .await?;
                serde_json::to_string_pretty(&document)?
            }
            "document_update" => {
                let title = optional(args, "title")?.map(str::to_owned);
                serde_json::to_string_pretty(
                    &store
                        .update(id()?, revision()?, title, markdown()?.to_owned())
                        .await?,
                )?
            }
            "document_read" => {
                let rev = if args["revision"].is_null() {
                    None
                } else {
                    Some(revision()?)
                };
                serde_json::to_string_pretty(&store.read(id()?, rev).await?)?
            }
            "document_delete" => store
                .delete(id()?, &LanceStore::new(&self.db))
                .await?
                .to_string(),
            "document_list" => {
                let scope = parse_scope(&args["scope"])?;
                serde_json::to_string_pretty(&store.list(scope.as_ref(), list_limit(args)?).await?)?
            }
            "document_publish" => {
                let notes: Vec<DocumentNote> = serde_json::from_value(args["notes"].clone())
                    .context("invalid document notes")?;
                let (_guard, info) = store.lock_current(id()?, revision()?).await?;
                let prepared = if notes.is_empty() {
                    Vec::new()
                } else {
                    prepare_notes(self.memory()?, &info, notes)?
                };
                LanceStore::new(&self.db)
                    .publish_document(&info.uri, info.revision, prepared)
                    .await?
                    .to_string()
            }
            _ => unreachable!("only document tools are dispatched here"),
        };
        Ok(result)
    }
}

fn list_limit(arguments: &Value) -> Result<usize> {
    match &arguments["limit"] {
        Value::Null => Ok(LIST_LIMIT),
        value => value
            .as_u64()
            .and_then(|limit| usize::try_from(limit).ok())
            .context("limit must be a non-negative integer"),
    }
}

fn note_filter(arguments: &Value) -> Result<NoteFilter> {
    let scope = parse_scope(&arguments["scope"])?;
    let include_global = match &arguments["include_global"] {
        Value::Null => false,
        Value::Bool(value) => *value,
        _ => anyhow::bail!("include_global must be a boolean"),
    };
    anyhow::ensure!(
        !include_global || matches!(scope, Some(Scope::Project { .. })),
        "include_global requires a project scope"
    );
    Ok(NoteFilter {
        scope,
        include_global,
        kind: parse_kind(&arguments["kind"])?,
        work_item: optional(arguments, "work_item")?.map(str::to_owned),
        source: optional(arguments, "source")?.map(str::to_owned),
    })
}

fn parse_scope(value: &Value) -> Result<Option<Scope>> {
    let scope: Option<Scope> = serde_json::from_value(value.clone()).context("invalid scope")?;
    if let Some(Scope::Project { id }) = &scope {
        anyhow::ensure!(!id.trim().is_empty(), "project ID cannot be empty");
    }
    Ok(scope)
}

fn parse_kind(value: &Value) -> Result<Option<Kind>> {
    serde_json::from_value(value.clone()).context("invalid kind")
}

fn required<'a>(arguments: &'a Value, name: &str) -> Result<&'a str> {
    match arguments[name].as_str() {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => anyhow::bail!("{name} must be a non-empty string"),
    }
}

fn optional<'a>(arguments: &'a Value, name: &str) -> Result<Option<&'a str>> {
    match &arguments[name] {
        Value::Null => Ok(None),
        _ => required(arguments, name).map(Some),
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or_default();
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|supported| **supported == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "fmn", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tools(documents: bool) -> Vec<Value> {
    let scope = json!({"oneOf": [
        {"type": "object", "properties": {"type": {"const": "global"}}, "required": ["type"], "additionalProperties": false},
        {"type": "object", "properties": {"type": {"const": "project"}, "id": {"type": "string", "minLength": 1}}, "required": ["type", "id"], "additionalProperties": false}
    ]});
    let kind = json!({"type": "string", "enum": ["decision", "workflow", "preference", "handoff"]});
    let work_item = json!({"type": "string", "description": "Exact issue URL or canonical work item identifier for the project."});
    let include_global = json!({"type": "boolean", "description": "Include global notes alongside a project scope."});
    let mut tools = vec![
        json!({
            "name": "remember",
            "description": "Save a short note in local memory and return its ID. Use it for facts, decisions, and context to find again later by meaning.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "The note text. At most 512 tokens."},
                    "source": {"type": "string", "description": "Use the actual document or issue URI when available. Recall returns it, and forget deletes by it."},
                    "scope": scope, "kind": kind, "work_item": work_item
                },
                "required": ["note"]
            }
        }),
        json!({
            "name": "edit",
            "description": "Set or clear metadata on a saved note by ID without re-embedding it. Pass null to clear a field and omit it to keep it. Returns the number of updated notes.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string"}, "source": {"type": ["string", "null"]},
                "scope": {"anyOf": [scope, {"type": "null"}]},
                "kind": {"anyOf": [kind, {"type": "null"}]}, "work_item": {"type": ["string", "null"]}
            }, "required": ["id"]}
        }),
        json!({
            "name": "recall",
            "description": "Find up to five saved notes related in meaning to the query. Use project scope for project work and include global notes when useful. Follow a returned source URI for detail or verification.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "What to look for."},
                    "scope": scope, "kind": kind, "work_item": work_item, "include_global": include_global,
                    "rerank": {"type": "boolean", "description": "Optional. Rerank the nearest 20 candidates. This is slower. The default is false."}
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "list",
            "description": "List saved notes, newest first, without a search. Returns JSON with the ID, text, time, and source of each note. Use it to find the ID of a note to forget. With sources set, returns each distinct source and how many notes it has.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "Optional. Only list notes saved with this source."},
                    "scope": scope, "kind": kind, "work_item": work_item, "include_global": include_global,
                    "limit": {"type": "integer", "description": "Optional. The most notes to list. The default is 20."},
                    "sources": {"type": "boolean", "description": "Optional. List each distinct source with its note count instead of notes. Do not use it with source or limit."}
                }
            }
        }),
        json!({
            "name": "forget",
            "description": "Delete notes by source or by ID. Give exactly one of them. Returns how many notes it removed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "Delete every note saved with this source."},
                    "scope": scope,
                    "id": {"type": "string", "description": "Delete the note with this ID."}
                }
            }
        }),
    ];
    if documents {
        let id =
            json!({"type": "string", "description": "Document ID or fmn://document/ source URI."});
        let revision = json!({"type": "integer", "minimum": 1});
        let markdown = json!({"type": "string", "description": "The full Markdown body."});
        let title = json!({"type": "string", "minLength": 1});
        tools.extend([
            json!({"name": "document_create", "description": "Save full Markdown with a project or global scope and get its stable source URI and revision.",
                "inputSchema": {"type": "object", "properties": {"title": title, "scope": scope, "markdown": markdown}, "required": ["title", "scope", "markdown"]}}),
            json!({"name": "document_update", "description": "Save the next revision of a document. Pass the current revision to avoid overwriting concurrent edits. The title defaults to its current value.",
                "inputSchema": {"type": "object", "properties": {"id": id, "revision": revision, "title": title, "markdown": markdown}, "required": ["id", "revision", "markdown"]}}),
            json!({"name": "document_read", "description": "Read a document by ID or source URI. Pass the source_revision from a note to read the exact version behind it.",
                "inputSchema": {"type": "object", "properties": {"id": id, "revision": revision}, "required": ["id"]}}),
            json!({"name": "document_delete", "description": "Delete an FMN-owned document and all its revisions when no notes in the selected notes database link to it in any scope. Returns 1 if deleted or 0 if the document is already absent.",
                "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"]}}),
            json!({"name": "document_list", "description": "List FMN-owned documents, newest first, optionally in a project or global scope.",
                "inputSchema": {"type": "object", "properties": {"scope": scope, "limit": {"type": "integer", "minimum": 0}}}}),
            json!({"name": "document_publish", "description": "Replace a document's searchable short notes with a complete set for its current revision. Each note inherits the document scope, source URI, and revision.",
                "inputSchema": {"type": "object", "properties": {"id": id, "revision": revision, "notes": {"type": "array", "items": {"type": "object", "properties": {"note": {"type": "string"}, "kind": kind, "work_item": work_item}, "required": ["note"]}}}, "required": ["id", "revision", "notes"]}}),
        ]);
    }
    tools
}
