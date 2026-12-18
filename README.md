<p align="center">
  <img src="docs/assets/banner.svg" alt="Forgetmenot: remember notes, recall them by meaning, offline" width="100%">
</p>

<p align="center">
  <a href="https://github.com/tcooper-uk/forgetmenot/actions/workflows/ci.yml"><img src="https://github.com/tcooper-uk/forgetmenot/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <img src="https://img.shields.io/badge/rust-1.100-orange?logo=rust" alt="Rust 1.100">
  <img src="https://img.shields.io/badge/platforms-macOS%20arm64%20%7C%20Linux%20x86--64-blue" alt="Platforms: macOS arm64, Linux x86-64">
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green" alt="License: MIT OR Apache-2.0"></a>
</p>

Forgetmenot is a command-line tool that saves short notes and finds them again by meaning, not by keyword. Ask for "a quiet coffee" and it finds the note that says "the user doesn't like busy cafés".

It is one executable, `fmn`. Both models, their tokenizers, and the ONNX Runtime are built in, and notes live in a local LanceDB database. Nothing is downloaded at runtime, and it works with networking switched off on first launch.

<p align="center">
  <img src="docs/assets/demo.gif" alt="A terminal session: fmn remembers four notes, then recalls the right one for questions that share no keywords with it" width="100%">
</p>

## Features

- **Semantic recall.** Notes are embedded with [BGE small English v1.5](https://huggingface.co/BAAI/bge-small-en-v1.5) (384 dimensions) and searched by cosine distance.
- **Optional reranking.** `--rerank` re-scores the top 20 candidates with the GTE ModernBERT Base INT8 cross-encoder. [GTE model](https://huggingface.co/Alibaba-NLP/gte-reranker-modernbert-base)
- **Fully offline.** Models are pinned, verified, and compiled into the binary.
- **JSON output.** `recall` prints JSON, so scripts and coding agents can use it directly.
- **Visual map.** `visualise` serves a local page that plots your notes by similarity or by time.

## Install

On macOS (Apple Silicon) or Linux (x86-64), install with [Homebrew](https://brew.sh/):

```sh
brew tap virtualplain/tap
brew install forgetmenot
```

`brew tap` adds the [virtualplain/homebrew-tap](https://github.com/virtualplain/homebrew-tap) repository. This tap is not part of Homebrew itself. Read its [formula](https://github.com/virtualplain/homebrew-tap/blob/main/Formula/forgetmenot.rb) before you install it. Run `brew upgrade forgetmenot` to update later.

You can also [build from source](#build-from-source).

## Uninstall

```sh
brew uninstall forgetmenot
brew untap virtualplain/tap
```

Your notes stay on disk. To find them, run `fmn path`. It prints the database folder, and it respects `--db` and `FMN_DB`. To delete the notes as well, run this before you uninstall:

```sh
rm -rf "$(fmn path)"
```

## Quick start

```sh
fmn remember "The user doesn't like busy cafés, we should only recommend quiet ones"
fmn recall "Where should we go for a quiet coffee?"
```

`remember` prints the new note's UUID. `recall` prints up to five matches, closest first:

```json
[
  {
    "id": "6f1c2a4e-…",
    "text": "The user doesn't like busy cafés, we should only recommend quiet ones",
    "created_at": "2026-12-06T10:15:02.123Z",
    "cosine_distance": 0.326
  }
]
```

Lower `cosine_distance` means a closer match. With `--rerank`, each match also has a `rerank_score`, and the matches are ordered by it, highest first.

Use the URI of the actual document or issue as `source`. Several notes can share it. FMN stores the source as given, returns it on recall, and accepts existing source IDs. Use the same URI when refreshing notes from a document that changed. The source column has a B-tree index.

Notes are stored in the `forgetmenot/memories` folder of your user data directory by default. That is `~/Library/Application Support` on macOS and `~/.local/share` on Linux (or `$XDG_DATA_HOME`). Run `fmn path` to print the folder. Use `--db <path>` or set `FMN_DB` to choose another directory. Notes from older versions are in `./memories`. Move that folder to the new location, or keep using it with `--db ./memories`.

## Usage

| Command | What it does |
| --- | --- |
| `fmn remember <note>` | Save a note and print its UUID. |
| `fmn remember --source <uri> <note>` | Save a note with the URI of the text it came from. `recall` returns the `source`. |
| `fmn edit <id> [--project <id> \| --global] [--kind <kind>] [--source <uri>] [--work-item <id>]` | Edit metadata in place. Use `--clear <field>` to remove a value. |
| `fmn forget --source <uri> [--project <id> \| --global]` | Delete notes with that source, optionally within a scope, and print how many it removed. |
| `fmn forget --id <id>` | Delete the note with that ID and print how many it removed (0 or 1). |
| `fmn list [--source <id>] [--limit 20]` | Print saved notes as JSON, newest first. It runs no search and loads no model. |
| `fmn list --sources` | Print each distinct source with its note count as JSON, sorted by source. |
| `fmn recall <query>` | Print up to five matching notes as JSON. |
| `fmn recall --rerank <query>` | Rerank the nearest 20 candidates before printing. |
| `fmn visualise [--port 8765]` | Serve a map of the notes at `http://127.0.0.1:8765`. |
| `fmn mcp [--port 8766]` | Serve the notes to coding agents over MCP at `http://127.0.0.1:8766/mcp`. |
| `fmn mcp --stdio` | Serve MCP on standard input and output, for agents that start the program. |

### Project and global notes

Choose a stable project ID and reuse it from every repository in the project. Use `--global` for notes that apply across projects. `remember`, `recall`, and `list` accept `--project` or `--global`, `--kind`, and `--work-item`. The note kinds are `decision`, `workflow`, `preference`, and `handoff`. You can leave kind empty for a general fact. Use the actual issue URL or a canonical ticket identifier for `--work-item`.

```sh
fmn remember --project straddle --kind decision --source https://example.org/straddle/plan.md "Validate the built archive before release."
fmn remember --global --kind preference "Use short commit messages that state facts."
fmn recall --project straddle --include-global "How should I prepare this release?"
```

After upgrading, restart MCP and keep your existing database path. Ordinary recall and listing still find existing notes. Use `fmn edit` to assign a project or global scope when you want an existing note to appear in scoped queries. Metadata edits preserve the note ID and embedding.

### FMN-owned Markdown

The optional documents database is created the first time you save an FMN-owned document. By default it sits beside the notes database with `.documents` appended to its directory name. Set `--documents-db <path>` or `FMN_DOCUMENTS_DB` to choose a different location. Use `--no-documents` or `FMN_NO_DOCUMENTS=true` to disable document tools. Back up both directories to preserve FMN-owned Markdown and its searchable notes.

```sh
fmn document create --global --title "Release workflow" workflow.md
fmn document publish <id> --revision 1 workflow-notes.json
fmn document read <id> --revision 1
fmn document update <id> --revision 1 revised-workflow.md
fmn document list --global
```

`workflow-notes.json` is an array such as `[{"note":"Validate the built release archive.","kind":"workflow"}]`. Publish the complete set of notes for a document revision. A new revision keeps the previous set searchable until you publish its replacement. Recall returns the `fmn://document/` source URI and `source_revision` so you can open the exact Markdown version behind a match.

For an individual note that links to the current document, use `remember --source <fmn-uri>` or set `source` in MCP `remember`. Publishing a new revision replaces the published set and keeps individual notes linked to the document.

Use `fmn document delete <id-or-uri>` or MCP `document_delete` to remove a document and all its revisions. FMN checks every scope in the selected notes database for linked notes before deleting. To remove the document and its notes, run `fmn forget --source <fmn-uri>` first. The delete operation returns `1` when it removes a document and `0` when the document is already absent. If several notes databases share one documents database, check each notes database for references before deleting.

### MCP

`fmn mcp` gives coding agents the same note operations as the CLI, including `edit`. When documents are enabled, it also exposes `document_create`, `document_read`, `document_update`, `document_list`, `document_publish`, and `document_delete`. Pass `scope` as `{"type":"project","id":"straddle"}` or `{"type":"global"}`. HTTP uses one JSON-RPC request per `POST` to `/mcp`. Start the server with the same database settings as the CLI to share notes. For Claude Code, run the following commands.

```sh
fmn mcp
claude mcp add --transport http forgetmenot http://127.0.0.1:8766/mcp
```

To let the agent start the program instead, use stdio. The agent owns the process, and each agent gets its own models:

```sh
claude mcp add forgetmenot -- fmn mcp --stdio
```

The HTTP server listens on `127.0.0.1` only. It refuses requests that carry an `Origin` header or a `Host` header for another name. It handles one request at a time and loads the models on first use.

Notes keep their exact text, including spaces and newlines. A note must contain at least one non-whitespace character and fit within 512 BGE tokens. Queries have the same limit, which includes the BGE retrieval instruction.

Reranking is opt-in. In the Apple Silicon comparison, GTE ranked 24 of 36 expected notes first, compared with 23 for exact cosine. The p95 latency was 430 ms with GTE and 70 ms with exact cosine. [Reranking experiment](docs/reranking-experiment.md)

### Skills

The [`skills/`](skills/README.md) folder has four agent skills for recall, remembering, forgetting, and handoffs. Run `./skills/update.sh` from the repository root to install them in `~/.agents/skills/` and link them into `~/.claude/skills/` for Claude Code. [Install steps](skills/README.md#install)

### Visualise

```sh
fmn visualise
```

Open the printed address in a browser. Each note is a dot. The map view places similar notes close together, and the timeline view orders them by creation time. Point at a dot to read the note, or type a query to highlight the matches and their distances. The server only answers requests for `127.0.0.1` and `localhost`. Use `--port 0` to let the system pick a port.

## Build from source

You need Python 3, curl, and [rustup](https://rustup.rs/). The repository pins Rust 1.100.1.

- **macOS (Apple Silicon):** Xcode Command Line Tools (`xcode-select --install`). Use a native arm64 terminal.
- **Linux (x86-64):** a C/C++ toolchain and pkg-config.

```sh
python3 scripts/setup.py
cargo fetch --locked
cargo build --release --locked --offline --jobs 2
```

`scripts/setup.py` downloads and checks the pinned models, a static ONNX Runtime, and the Protocol Buffers compiler into `.assets/`. The build fails if that folder is empty. The first build compiles LanceDB from source, and `--jobs 2` keeps memory use reasonable on a laptop.

The executable is written to `target/release/fmn`. You can copy it to another machine with the same OS and architecture. It only needs a writable directory for the database.

## Testing

```sh
cargo test --locked --offline --jobs 2   # unit and integration tests
scripts/verify-offline.sh                # standalone check with networking blocked
```

The unit tests use fake stores and need no models. The integration tests in `tests/cli.rs` run the executable with the real models. They check `remember` and `recall`, persistence across separate processes, the token limit, the fixture rankings, and the `visualise` server. Add `--release` to reuse the release build; the integration tests then run about twice as fast.

`verify-offline.sh` copies the executable into a temporary workspace with a fresh home directory. It checks that the executable links only to system libraries, runs the model check, and reports rankings, latency, and peak memory for a 24-note fixture. On macOS it blocks networking with the macOS sandbox. On Linux it runs inside a Docker container with networking disabled.

To compare exact and reranked recall on 72 labelled notes and 36 queries:

```sh
python3 scripts/benchmark-reranking.py > /tmp/forgetmenot-reranking.json
```

To record the demo GIF at the top of this README again with the release executable (needs `jq`, and `pip install pyte pillow`):

```sh
python3 scripts/record-demo.py
```

The [CI workflow](.github/workflows/ci.yml) checks formatting, runs clippy, and runs `cargo test` on Linux for each pull request. Pushes to `main` also build the release executable and run the offline check on Linux x86-64 and macOS arm64.

## Releasing

Releases are built on your own machines: an Apple Silicon Mac builds `aarch64-apple-darwin` and a Linux x86-64 machine builds `x86_64-unknown-linux-gnu`. Each machine needs the build tools above, the [GitHub CLI](https://cli.github.com/) logged in with `gh auth login`, and on Linux, Docker for the offline check.

1. Set `version` in `Cargo.toml`, commit, and push to `main`.
2. On the first machine, check out `main` and run:

   ```sh
   scripts/release.sh 0.2.0
   ```

   It tests, builds, verifies the executable offline, packages it into `dist/`, and uploads it to a draft `v0.2.0` release pinned to the current commit.
3. On the other machine, check out the same commit and run the same command. The script refuses to run on a different commit. Once both archives are attached, it publishes the release and creates the tag.

Add `--prerelease` on the first run to mark a pre-release. Add `--dist-only` to build the archive without touching GitHub. A failed run can be repeated; it replaces this machine's archive on the draft. Cargo reads `CARGO_BUILD_JOBS`, so set `CARGO_BUILD_JOBS=2` on a laptop to keep memory use down.

The [release workflow](.github/workflows/release.yml) runs the same script on GitHub Actions when minutes are available.

## How it works

```
src/
├── memory/            traits (Embedder, Reranker, NoteStore) and the Memory service
├── models/
│   ├── bge.rs         Embedder: BGE small English v1.5 on Candle
│   └── gte_rerank.rs  Reranker: GTE ModernBERT Base INT8 on ONNX Runtime
├── storage/
│   └── lance.rs       NoteStore: embedded LanceDB
└── cli/               commands, JSON output, and the visualise web page
tests/
└── cli.rs             integration tests that run the built executable
```

The `memory` module defines the traits and depends on nothing else. `models` and `storage` implement them, and `cli` wires them together. To swap a model or the database, add a type that implements the trait and change the type that `src/cli/mod.rs` creates.

Each note is stored with the name and revision of the model that embedded it. Recall only compares notes from the same model as the query, so changing the embedder never mixes incompatible vectors.

## Documentation

- [Project plan](docs/plan.md): goals and open decisions
- [Proof of concept plan](docs/poc-plan.md)
- [POC results](docs/poc-results.md): ranks, latency, and memory on Linux and macOS
- [Reranking experiment](docs/reranking-experiment.md)

## Acknowledgements

Forgetmenot is built on Candle, Tokenizers, ort, and LanceDB. [Candle](https://github.com/huggingface/candle) · [Tokenizers](https://github.com/huggingface/tokenizers) · [ort](https://github.com/pykeio/ort) · [LanceDB](https://github.com/lancedb/lancedb)

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

The embedded models keep their own licences. [BGE model card](https://huggingface.co/BAAI/bge-small-en-v1.5) · [GTE model card](https://huggingface.co/Alibaba-NLP/gte-reranker-modernbert-base)
