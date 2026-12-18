//! Runs the built executable the way a user does, with the real models.
//! Both `cargo test` and `cargo test --release` work. The release run is faster.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use serde_json::Value;

const QUERY: &str = "Where should we go for a quiet coffee?";

/// A scratch directory that holds a home directory and databases.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "forgetmenot-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(path.join("home")).unwrap();
        Self(path)
    }

    fn db(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fmn"));
        command
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", self.0.join("home"))
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// Runs the command and returns its output. The command must succeed.
    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs the command and returns its error text. The command must fail.
    fn fails(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?} should fail");
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn remember(&self, db: &Path, text: &str) -> String {
        let id = self
            .ok(&["--db", db.to_str().unwrap(), "remember", "--", text])
            .trim()
            .to_owned();
        assert!(uuid::Uuid::parse_str(&id).is_ok(), "not a UUID: {id}");
        id
    }

    fn recall(&self, db: &Path, command: &str, rerank: bool, query: &str) -> Vec<Value> {
        let db = db.to_str().unwrap();
        let mut args = vec!["--db", db, command];
        if rerank {
            args.push("--rerank");
        }
        args.extend(["--", query]);
        serde_json::from_str(&self.ok(&args)).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
}

#[test]
fn models_rank_a_relevant_note_first() {
    let work = Workspace::new();
    let check: Value = serde_json::from_str(&work.ok(&["model-check"])).unwrap();
    assert_eq!(check["dimensions"], 384);
    assert!((check["l2_norm"].as_f64().unwrap() - 1.0).abs() < 1e-5);
    assert!(check["relevant_cosine"].as_f64() > check["irrelevant_cosine"].as_f64());
    assert!(check["relevant_logit"].as_f64() > check["irrelevant_logit"].as_f64());
}

#[test]
fn recall_does_not_create_a_database() {
    let work = Workspace::new();
    let db = work.db("missing");
    for rerank in [false, true] {
        assert!(work.recall(&db, "recall", rerank, QUERY).is_empty());
    }
    assert!(!db.exists());

    fs::create_dir(&db).unwrap();
    assert!(work.recall(&db, "recall", false, QUERY).is_empty());
}

#[test]
fn the_default_database_is_in_the_user_data_directory() {
    let work = Workspace::new();
    let id = work.ok(&["remember", "--", "The user likes quiet cafes"]);
    let id = id.trim();
    assert!(!work.0.join("memories").exists());

    let data = if cfg!(target_os = "macos") {
        work.0.join("home/Library/Application Support")
    } else {
        work.0.join("home/.local/share")
    };
    assert!(data.join("forgetmenot/memories").is_dir());

    let rows: Vec<Value> = serde_json::from_str(&work.ok(&["recall", "--", QUERY])).unwrap();
    assert_eq!(ids(&rows), [id]);
}

#[test]
fn path_prints_the_database_directory() {
    let work = Workspace::new();
    let default = work.ok(&["path"]);
    assert!(
        default.trim().ends_with("forgetmenot/memories"),
        "{default}"
    );
    assert!(
        default
            .trim()
            .starts_with(work.0.join("home").to_str().unwrap())
    );
    assert!(!Path::new(default.trim()).exists());

    let db = work.db("elsewhere");
    let chosen = work.ok(&["--db", db.to_str().unwrap(), "path"]);
    assert_eq!(chosen.trim(), db.to_str().unwrap());
}

#[test]
fn invalid_notes_are_rejected_and_change_nothing() {
    let work = Workspace::new();
    let db = work.db("notes with spaces");
    let path = db.to_str().unwrap();
    for empty in ["", " \t\n"] {
        let error = work.fails(&["--db", path, "remember", empty]);
        assert!(error.contains("note cannot be empty"), "{error}");
    }
    let too_long = "coffee ".repeat(511);
    let error = work.fails(&["--db", path, "remember", &too_long]);
    assert!(error.contains("accepts at most 512"), "{error}");
    assert!(!db.exists(), "an invalid note created a database");

    let id = work.remember(&db, "A valid note about quiet coffee.");
    work.fails(&["--db", path, "remember", &too_long]);
    let rows = work.recall(&db, "recall", false, QUERY);
    assert_eq!(ids(&rows), [id.as_str()]);

    // A note just inside the limit works.
    work.remember(&work.db("token-limit"), &"coffee ".repeat(510));
}

#[test]
fn notes_keep_a_source_that_forget_removes() {
    let work = Workspace::new();
    let db = work.db("sources");
    let path = db.to_str().unwrap();
    let query = "How long do we keep snapshots?";

    let remember = |text: &str, source: &str| {
        work.ok(&["--db", path, "remember", "--source", source, "--", text])
            .trim()
            .to_owned()
    };
    let kept = remember("Snapshot retention is 30 days.", "note-8841");
    remember("Backups run at 02:00 UTC.", "it's a note");
    let plain = work.remember(&db, "Snapshots are encrypted.");

    let rows = work.recall(&db, "recall", false, query);
    let source = |id: &str| {
        rows.iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .get("source")
    };
    assert_eq!(source(&kept).unwrap(), "note-8841");
    assert!(source(&plain).is_none(), "recall invented a source");

    let error = work.fails(&["--db", path, "remember", "--source", " ", "x"]);
    assert!(error.contains("source cannot be empty"), "{error}");

    for (source, removed) in [("note-8841", "1"), ("note-8841", "0"), ("it's a note", "1")] {
        assert_eq!(
            work.ok(&["--db", path, "forget", "--source", source])
                .trim(),
            removed
        );
    }
    let rows = work.recall(&db, "recall", false, query);
    assert_eq!(ids(&rows), [plain.as_str()]);
    let indices = db.join("notes.lance").join("_indices");
    assert!(
        indices
            .read_dir()
            .is_ok_and(|mut entries| entries.next().is_some()),
        "forget did not index the source column"
    );
}

#[test]
fn list_shows_notes_and_sources_without_a_search() {
    let work = Workspace::new();
    let db = work.db("list");
    let path = db.to_str().unwrap();
    let list = |args: &[&str]| -> Vec<Value> {
        let mut command = vec!["--db", path, "list"];
        command.extend(args);
        serde_json::from_str(&work.ok(&command)).unwrap()
    };
    assert!(list(&[]).is_empty());
    assert!(!db.exists(), "list created a database");

    let remember = |text: &str, source: &str| {
        work.ok(&["--db", path, "remember", "--source", source, "--", text])
            .trim()
            .to_owned()
    };
    let first = remember("Snapshot retention is 30 days.", "doc-b");
    let second = remember("Backups run at 02:00 UTC.", "doc-a");
    let third = remember("Backups are encrypted.", "doc-a");
    let plain = work.remember(&db, "Snapshots are small.");

    let rows = list(&[]);
    assert_eq!(
        ids(&rows),
        [
            plain.as_str(),
            third.as_str(),
            second.as_str(),
            first.as_str()
        ]
    );
    assert!(rows[0].get("source").is_none(), "list invented a source");
    assert_eq!(rows[3]["source"], "doc-b");
    assert_eq!(
        ids(&list(&["--limit", "2"])),
        [plain.as_str(), third.as_str()]
    );
    assert_eq!(
        ids(&list(&["--source", "doc-a"])),
        [third.as_str(), second.as_str()]
    );
    assert!(list(&["--source", "none"]).is_empty());

    let sources = list(&["--sources"]);
    assert_eq!(
        sources,
        [
            serde_json::json!({"source": "doc-a", "notes": 2}),
            serde_json::json!({"source": "doc-b", "notes": 1}),
        ]
    );
    let error = work.fails(&["--db", path, "list", "--sources", "--source", "doc-a"]);
    assert!(error.contains("cannot be used with"), "{error}");
}

#[test]
fn forget_removes_one_note_by_id() {
    let work = Workspace::new();
    let db = work.db("by-id");
    let path = db.to_str().unwrap();
    let query = "How long do we keep snapshots?";
    let gone = work.remember(&db, "Snapshot retention is 30 days.");
    let kept = work.remember(&db, "Snapshots are encrypted.");

    for (id, removed) in [(gone.as_str(), "1"), (gone.as_str(), "0"), ("it's", "0")] {
        assert_eq!(
            work.ok(&["--db", path, "forget", "--id", id]).trim(),
            removed
        );
    }
    let rows = work.recall(&db, "recall", false, query);
    assert_eq!(ids(&rows), [kept.as_str()]);

    let both = work.fails(&["--db", path, "forget", "--id", "a", "--source", "b"]);
    assert!(both.contains("cannot be used with"), "{both}");
    let neither = work.fails(&["--db", path, "forget"]);
    assert!(neither.contains("required"), "{neither}");
}

#[test]
fn scoped_notes_can_be_recalled_edited_and_forgotten() {
    let work = Workspace::new();
    let db = work.db("scoped");
    let path = db.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut command = vec!["--db", path];
        command.extend(args);
        work.ok(&command)
    };
    let source = "https://example.org/plan.md";
    let project = run(&[
        "remember",
        "--project",
        "straddle",
        "--kind",
        "decision",
        "--work-item",
        "ticket-007",
        "--source",
        source,
        "Keep backup snapshots for 30 days.",
    ]);
    let other = run(&[
        "remember",
        "--project",
        "other",
        "--source",
        source,
        "Keep backup snapshots for 30 days.",
    ]);
    let global = run(&[
        "remember",
        "--global",
        "--kind",
        "preference",
        "Use clear commit messages for backups.",
    ]);
    let legacy = work.remember(&db, "A backup note from an earlier session.");
    let rows: Vec<Value> = serde_json::from_str(&run(&[
        "recall",
        "--project",
        "straddle",
        "--include-global",
        "What are the backup settings?",
    ]))
    .unwrap();
    assert_eq!(
        ids(&rows).into_iter().collect::<HashSet<_>>(),
        HashSet::from([project.trim(), global.trim()])
    );
    let rows: Vec<Value> = serde_json::from_str(&run(&[
        "list",
        "--work-item",
        "ticket-007",
        "--kind",
        "decision",
    ]))
    .unwrap();
    assert_eq!(ids(&rows), [project.trim()]);
    assert_eq!(
        rows[0]["scope"],
        serde_json::json!({"type": "project", "id": "straddle"})
    );
    assert_eq!(rows[0]["source"], source);
    assert_eq!(
        run(&["forget", "--source", source, "--project", "straddle"]).trim(),
        "1"
    );
    assert_eq!(
        run(&["edit", &legacy, "--project", "straddle", "--source", source]).trim(),
        "1"
    );
    assert_eq!(run(&["edit", &legacy, "--clear", "source"]).trim(), "1");
    let rows: Vec<Value> = serde_json::from_str(&run(&["list", "--project", "straddle"])).unwrap();
    assert_eq!(ids(&rows), [legacy.as_str()]);
    assert!(rows[0].get("source").is_none());
    let rows: Vec<Value> = serde_json::from_str(&run(&["list", "--source", source])).unwrap();
    assert_eq!(ids(&rows), [other.trim()]);
    assert!(!work.db("scoped.documents").exists());
}

#[test]
fn document_delete_checks_every_scope_and_removes_all_revisions() {
    let work = Workspace::new();
    let db = work.db("notes");
    let path = db.to_str().unwrap();
    let run = |args: &[&str]| {
        let mut command = vec!["--db", path];
        command.extend(args);
        work.ok(&command)
    };
    fs::write(work.db("workflow.md"), "# First revision").unwrap();
    let doc: Value = serde_json::from_str(&run(&[
        "document",
        "create",
        "--title",
        "Workflow",
        "--global",
        "workflow.md",
    ]))
    .unwrap();
    let uri = doc["uri"].as_str().unwrap();
    fs::write(work.db("workflow.md"), "# Second revision").unwrap();
    run(&["document", "update", uri, "--revision", "1", "workflow.md"]);
    let other: Value = serde_json::from_str(&run(&[
        "document",
        "create",
        "--title",
        "Another workflow",
        "--global",
        "workflow.md",
    ]))
    .unwrap();

    run(&[
        "remember",
        "--global",
        "--source",
        uri,
        "A global note about the document.",
    ]);
    let alias = format!(
        "fmn://document/{}",
        doc["id"].as_str().unwrap().to_uppercase()
    );
    let note = run(&[
        "remember",
        "--project",
        "straddle",
        "--source",
        &alias,
        "A project note about the same document.",
    ]);
    assert_eq!(run(&["forget", "--global", "--source", uri]).trim(), "1");
    assert!(
        work.fails(&["--db", path, "document", "delete", uri])
            .contains("document still has linked notes")
    );
    assert_eq!(run(&["forget", "--id", note.trim()]).trim(), "1");
    run(&["document", "read", uri]);
    assert_eq!(run(&["document", "delete", uri]).trim(), "1");
    assert_eq!(
        run(&["document", "delete", doc["id"].as_str().unwrap()]).trim(),
        "0"
    );
    for revision in ["1", "2"] {
        assert!(
            work.fails(&[
                "--db",
                path,
                "document",
                "read",
                uri,
                "--revision",
                revision
            ])
            .contains("document revision not found")
        );
    }
    let remaining: Vec<Value> = serde_json::from_str(&run(&["document", "list"])).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], other["id"]);
}

#[test]
fn forget_does_not_create_a_database() {
    let work = Workspace::new();
    let db = work.db("missing");
    let output = work.ok(&["--db", db.to_str().unwrap(), "forget", "--source", "none"]);
    assert_eq!(output.trim(), "0");
    assert!(!db.exists());
}

#[test]
fn notes_persist_between_processes() {
    let work = Workspace::new();
    let db = work.db("persist");
    let text = "  The user avoids busy cafés.\n\tSuggest somewhere quiet for coffee.  ";
    let id = work.remember(&db, text);
    for rerank in [false, true] {
        let rows = work.recall(&db, "recall", rerank, QUERY);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row["id"], id.as_str());
        assert_eq!(row["text"], text, "the note text changed");
        assert!(row["created_at"].as_str().unwrap().ends_with('Z'));
        assert!(row["cosine_distance"].as_f64().unwrap().is_finite());
        assert_eq!(row.get("rerank_score").is_some(), rerank);
        if rerank {
            assert!(row["rerank_score"].as_f64().unwrap().is_finite());
        }
    }
}

#[test]
fn concurrent_writers_keep_every_note() {
    let work = Workspace::new();
    let db = work.db("concurrent");
    let texts = [
        "Quiet coffee is better for work.",
        "Use decaf in the afternoon.",
    ];
    let expected: BTreeMap<String, &str> = thread::scope(|scope| {
        let writers: Vec<_> = texts
            .iter()
            .map(|text| scope.spawn(|| (work.remember(&db, text), *text)))
            .collect();
        writers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    let rows = work.recall(&db, "recall", false, QUERY);
    let found: BTreeMap<String, &str> = rows
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap().to_owned(),
                row["text"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(found, expected);
}

#[test]
fn recall_follows_the_fixture() {
    let fixture: Value = serde_json::from_str(
        &fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/retrieval-fixture.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let work = Workspace::new();
    let db = work.db("fixture");
    let note_ids: BTreeMap<&str, String> = fixture["notes"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, text)| (key.as_str(), work.remember(&db, text.as_str().unwrap())))
        .collect();
    assert_eq!(
        note_ids.values().collect::<HashSet<_>>().len(),
        note_ids.len(),
        "remember returned a duplicate ID"
    );
    let pool = note_ids.len().min(20);

    for item in fixture["queries"].as_array().unwrap() {
        let (query, expected) = (
            item["text"].as_str().unwrap(),
            item["expected"].as_str().unwrap(),
        );
        let public = work.recall(&db, "recall", false, query);
        let public_reranked = work.recall(&db, "recall", true, query);
        let exact = work.recall(&db, "candidates", false, query);
        let reranked = work.recall(&db, "candidates", true, query);

        assert_eq!(public.len(), 5, "recall must return five notes");
        assert_eq!(public_reranked.len(), 5);
        assert_eq!(exact.len(), pool);
        assert_eq!(reranked.len(), pool);
        assert_eq!(
            ids(&exact).into_iter().collect::<HashSet<_>>(),
            ids(&reranked).into_iter().collect::<HashSet<_>>(),
            "reranking changed the candidate pool for {query:?}"
        );
        assert_eq!(
            public,
            exact[..5],
            "recall and candidates differ for {query:?}"
        );
        assert_eq!(public_reranked, reranked[..5]);

        if ["quiet-cafes", "lancedb-layout"].contains(&expected) {
            let wanted = note_ids[expected].as_str();
            assert!(
                ids(&public).contains(&wanted),
                "{expected} missed the top five"
            );
            assert!(
                ids(&public_reranked).contains(&wanted),
                "{expected} missed the reranked top five"
            );
        }
    }
}

/// A running `visualise` server. The test stops it when it ends.
struct Server {
    child: Child,
    port: u16,
}

impl Server {
    fn start(work: &Workspace, db: &Path) -> Self {
        Self::start_command(work, db, "visualise")
    }

    fn start_command(work: &Workspace, db: &Path, command: &str) -> Self {
        let mut child = work
            .command(&["--db", db.to_str().unwrap(), command, "--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim()
            .rsplit(':')
            .next()
            .and_then(|tail| tail.split('/').next())
            .unwrap()
            .parse()
            .expect("the server prints its address");
        Self { child, port }
    }

    /// Sends a request and returns the status code and the body.
    fn request(&self, method: &str, target: &str, host: Option<&str>) -> (u16, String) {
        self.send(
            method,
            target,
            &format!(
                "Host: {}",
                host.map_or(format!("127.0.0.1:{}", self.port), str::to_owned)
            ),
            "",
        )
    }

    /// Sends a request with raw extra header lines and a body.
    fn send(&self, method: &str, target: &str, headers: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "{method} {target} HTTP/1.1\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, body.to_owned())
    }

    fn get(&self, target: &str) -> (u16, Value) {
        let (status, body) = self.request("GET", target, None);
        (
            status,
            serde_json::from_str(&body).unwrap_or(Value::String(body)),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn visualise_serves_the_page_and_the_map() {
    let work = Workspace::new();
    let db = work.db("visualise");
    let cafe = work.remember(
        &db,
        "The user dislikes busy cafés and prefers quiet places for coffee.",
    );
    work.remember(&db, "The release profile uses stripped debug symbols.");
    work.remember(&db, "Cats sleep for most of the day.");
    let server = Server::start(&work, &db);

    let (status, page) = server.get("/");
    assert_eq!(status, 200);
    assert!(
        page.as_str()
            .unwrap()
            .contains("<title>Forgetmenot</title>")
    );

    let (status, map) = server.get("/api/map");
    assert_eq!(status, 200);
    assert_eq!(map["points"].as_array().unwrap().len(), 3);
    for point in map["points"].as_array().unwrap() {
        assert!(
            point["position"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v.as_f64().unwrap().is_finite())
        );
    }
    for edge in map["edges"].as_array().unwrap() {
        assert!(edge["source"].as_u64() < Some(3) && edge["target"].as_u64() < Some(3));
        assert_ne!(edge["source"], edge["target"]);
    }

    let (status, recall) = server.get("/api/recall?q=Where+should+we+go+for+a+quiet+coffee%3F");
    assert_eq!(status, 200);
    assert_eq!(recall["matches"][0]["id"], cafe.as_str());
    assert_eq!(recall["query"].as_array().unwrap().len(), 2);
    assert_eq!(recall["map"]["points"].as_array().unwrap().len(), 3);
}

#[test]
fn mcp_saves_finds_and_forgets_notes() {
    let work = Workspace::new();
    let db = work.db("mcp");
    let server = Server::start_command(&work, &db, "mcp");
    let host = format!("Host: 127.0.0.1:{}", server.port);
    let post = |request: Value| -> (u16, Value) {
        let (status, body) = server.send("POST", "/mcp", &host, &request.to_string());
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    };
    let call = |id: u32, name: &str, arguments: Value| {
        post(
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}),
        )
        .1["result"]
            .clone()
    };

    let (status, reply) = post(serde_json::json!({"jsonrpc": "2.0", "id": 1,
        "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}));
    assert_eq!(
        (status, &reply["result"]["serverInfo"]["name"]),
        (200, &"fmn".into())
    );
    let (status, _) =
        post(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(status, 202);
    let (_, reply) = post(serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: HashSet<_> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.is_superset(&HashSet::from([
        "remember",
        "recall",
        "list",
        "forget",
        "edit",
        "document_publish"
    ])));

    let result = call(
        3,
        "remember",
        serde_json::json!({"note": "The quiet cafe on Mill Street has good coffee.", "source": "s1"}),
    );
    assert_eq!(result["isError"], Value::Null, "{result}");
    let id = result["content"][0]["text"].as_str().unwrap().to_owned();

    let result = call(4, "recall", serde_json::json!({"query": QUERY}));
    let rows: Vec<Value> =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ids(&rows), [id.as_str()]);
    assert_eq!(rows[0]["source"], "s1");

    let result = call(5, "remember", serde_json::json!({"note": "  "}));
    assert_eq!(result["isError"], true);

    let result = call(11, "list", serde_json::json!({"source": "s1"}));
    let rows: Vec<Value> =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ids(&rows), [id.as_str()]);
    let result = call(12, "list", serde_json::json!({"sources": true}));
    let rows: Vec<Value> =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(rows, [serde_json::json!({"source": "s1", "notes": 1})]);
    let result = call(13, "list", serde_json::json!({"sources": true, "limit": 1}));
    assert_eq!(result["isError"], true);
    let result = call(14, "list", serde_json::json!({"limit": "x"}));
    assert_eq!(result["isError"], true);

    let result = call(6, "forget", serde_json::json!({"source": "s1"}));
    assert_eq!(result["content"][0]["text"], "1");

    let result = call(
        8,
        "remember",
        serde_json::json!({"note": "The quiet cafe on Mill Street has good coffee."}),
    );
    let id = result["content"][0]["text"].as_str().unwrap().to_owned();
    let result = call(9, "forget", serde_json::json!({"source": "s1", "id": id}));
    assert_eq!(result["isError"], true);
    let result = call(10, "forget", serde_json::json!({"id": id}));
    assert_eq!(result["content"][0]["text"], "1");

    let (_, reply) = post(serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "nope"}));
    assert_eq!(reply["error"]["code"], -32601);

    let (status, _) = server.send("GET", "/mcp", &host, "");
    assert_eq!(status, 405);
    let (status, _) = server.send("POST", "/other", &host, "{}");
    assert_eq!(status, 404);
    let (status, _) = server.send("POST", "/mcp", "Host: evil.example", "{}");
    assert_eq!(status, 403);
    let origin = format!("{host}\r\nOrigin: http://evil.example");
    let (status, _) = server.send("POST", "/mcp", &origin, "{}");
    assert_eq!(status, 403);
}

#[test]
fn mcp_stdio_answers_one_line_per_request() {
    let work = Workspace::new();
    let db = work.db("mcp-stdio");
    let mut child = work
        .command(&["--db", db.to_str().unwrap(), "mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |request: Value| -> Value {
        writeln!(stdin, "{request}").unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    let reply = ask(
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18"}}),
    );
    assert_eq!(reply["result"]["serverInfo"]["name"], "fmn");
    let reply = ask(
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "forget", "arguments": {"source": "none"}}}),
    );
    assert_eq!(reply["result"]["content"][0]["text"], "0");

    let mut tool = |name: &str, arguments: Value| {
        let reply = ask(
            serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": name, "arguments": arguments}}),
        );
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        (
            result["isError"].as_bool().unwrap_or(false),
            text.to_owned(),
        )
    };
    let documents_db = work.db("mcp-stdio.documents");
    assert_eq!(
        tool("document_list", serde_json::json!({})),
        (false, "[]".into())
    );
    assert!(!documents_db.exists());
    let (error, text) = tool(
        "document_create",
        serde_json::json!({"scope": {"type": "global"}, "title": "Backup workflow", "markdown": "# Backups\nRun them at midnight."}),
    );
    assert!(!error, "{text}");
    let doc: Value = serde_json::from_str(&text).unwrap();
    let uri = &doc["uri"];
    assert!(documents_db.exists());
    let publish = serde_json::json!({"id": uri, "revision": 1, "notes": [{"note": "Backups run at midnight.", "kind": "workflow"}]});
    assert_eq!(
        tool("document_publish", publish.clone()),
        (false, "1".into())
    );
    assert_eq!(
        tool("document_publish", publish.clone()),
        (false, "1".into())
    );
    let (error, text) = tool(
        "document_update",
        serde_json::json!({"id": uri, "revision": 1, "markdown": "# Backups\nRun them at dawn."}),
    );
    assert!(!error, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["revision"], 2);
    let failed = tool(
        "document_publish",
        serde_json::json!({"id": uri, "revision": 2, "notes": [{"note": ""}]}),
    );
    assert!(failed.0, "{failed:?}");
    let (_, text) = tool("list", serde_json::json!({"source": uri}));
    let rows: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["source_revision"], 1);
    assert_eq!(
        tool(
            "document_publish",
            serde_json::json!({"id": uri, "revision": 2, "notes": [{"note": "Backups run at dawn.", "kind": "workflow"}]})
        ),
        (false, "1".into())
    );
    assert!(tool("document_publish", publish).0);
    let (_, text) = tool(
        "document_read",
        serde_json::json!({"id": uri, "revision": 1}),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["markdown"],
        "# Backups\nRun them at midnight."
    );
    let rows: Vec<Value> = serde_json::from_str(&work.ok(&[
        "--db",
        db.to_str().unwrap(),
        "--no-documents",
        "recall",
        "--project",
        "straddle",
        "--include-global",
        "When do backups run?",
    ]))
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["source_revision"], 2);

    let blocked = tool("document_delete", serde_json::json!({"id": uri}));
    assert!(blocked.0 && blocked.1.contains("document still has linked notes"));
    assert_eq!(
        tool("forget", serde_json::json!({"source": uri})),
        (false, "1".into())
    );
    assert_eq!(
        tool("document_delete", serde_json::json!({"id": uri})),
        (false, "1".into())
    );
    assert!(tool("document_read", serde_json::json!({"id": uri})).0);
    assert_eq!(
        tool("document_delete", serde_json::json!({"id": uri})),
        (false, "0".into())
    );
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn visualise_handles_an_empty_database() {
    let work = Workspace::new();
    let server = Server::start(&work, &work.db("none"));
    let (status, map) = server.get("/api/map");
    assert_eq!(status, 200);
    assert_eq!(map["points"], serde_json::json!([]));
    assert_eq!(map["edges"], serde_json::json!([]));
    assert!(!work.db("none").exists());
}

#[test]
fn visualise_refuses_bad_requests() {
    let work = Workspace::new();
    let server = Server::start(&work, &work.db("refuse"));
    assert_eq!(
        server.request("GET", "/api/map", Some("evil.example")).0,
        400
    );
    assert_eq!(server.request("POST", "/api/map", None).0, 400);
    assert_eq!(server.request("GET", "/nope", None).0, 404);
    let (status, error) = server.get("/api/recall?q=");
    assert_eq!(status, 500);
    assert!(error["error"].as_str().unwrap().contains("cannot be empty"));
    // The server keeps working after a failed request.
    assert_eq!(server.get("/api/map").0, 200);
}
