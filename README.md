# Forgetmenot

Forgetmenot saves short notes in a local LanceDB database and retrieves them by meaning. The Rust release executable contains both models, both tokenizers, and the CPU ONNX Runtime.

BGE small English v1.5 produces the 384-dimensional embeddings. Hindsight's hs-rerank-1 scores query and note pairs when reranking is requested. [BGE model](https://huggingface.co/BAAI/bge-small-en-v1.5) · [Reranker model](https://huggingface.co/hindsight-ai/hs-rerank-1)

## Build on Apple Silicon

Run these commands from the repository in a native arm64 terminal. The build needs Xcode Command Line Tools, Python 3, curl, and rustup. The repository pins Rust 1.100.1. If the command line tools are missing, install them with `xcode-select --install`. [Install rustup](https://rustup.rs/)

```sh
uname -m                                 # arm64
python3 scripts/setup.py
cargo fetch --locked
cargo build --release --locked --offline --jobs 2
```

Setup downloads and verifies the pinned models, static ONNX Runtime archive, and Protocol Buffers compiler. The first build compiles LanceDB and its dependencies from source. The two-job limit helps keep memory use manageable on a MacBook. Run the same commands on Linux x86-64 with a C/C++ toolchain and pkg-config.

## Remember and recall

```sh
target/release/fmn --db ./memories remember \
  "The user doesn't like busy cafes, we should only recommend quite ones"
target/release/fmn --db ./memories recall \
  "Where should we go for a quiet coffee?"
target/release/fmn --db ./memories recall --rerank \
  "Where should we go for a quiet coffee?"
```

`remember` prints the persisted UUID. It preserves the original text, including spaces and newlines. Notes must have at least one non-whitespace character and fit within 512 BGE tokens, including special tokens. Queries have the same limit, which also includes the BGE retrieval instruction.

`recall` returns up to five matches as JSON. Lower cosine distance means a closer match. `--rerank` orders the same pool of up to 20 candidates by descending relevance logit and adds `rerank_score` to each match. The database path defaults to `./memories`.

Copy `target/release/fmn` to a compatible machine of the same OS and architecture. The executable needs a writable location for the database.

## Visualise notes

```sh
target/release/fmn --db ./memories visualise
```

The command prints a local address, `http://127.0.0.1:8765` by default. Open it in a browser. The page shows each note as a dot. The map view places similar notes close together. The time line view orders notes by creation time. Point at a dot to read the note. Type a query to mark the matching notes and see their distance. The server only accepts requests for `127.0.0.1` and `localhost`. Use `--port` to change the port.

## Test and verify the release

```sh
cargo test --locked --offline --jobs 2
scripts/verify-offline.sh
```

The tests include integration tests in `tests/cli.rs`. They run the executable with the real models. They check persistence between separate CLI processes, the token boundary, the fixture rankings, and the `visualise` server. `cargo test` works. Add `--release` to reuse the release build. The integration tests then run about two times faster.

`scripts/verify-offline.sh` copies the executable into a temporary workspace with a fresh home directory. It checks that the executable links only to system libraries and runs the model check. It prints rankings, latency, and peak RSS for the 24-note fixture. On Apple Silicon it blocks networking using macOS Sandbox. On Linux it uses a Docker container with networking disabled and no model cache or inference runtime. Docker may pull the test image before starting the offline check.

The CI workflow checks formatting, runs clippy, and runs `cargo test` on Linux for each pull request. Pushes to `main` and manual runs also build the release executable and run the offline check on Linux x86-64 and macOS arm64. [CI workflow](.github/workflows/ci.yml)

The Linux and Apple Silicon runs recorded retrieval ranks, startup time, latency, and peak memory. [POC results](docs/poc-results.md)

## Compare reranking

Run the labeled benchmark with the existing release executable.

```sh
python3 scripts/benchmark-reranking.py > /tmp/forgetmenot-reranking.json
```

The benchmark uses a temporary database with 72 synthetic notes and 36 labeled queries. It checks that both modes see the same 20 candidates and reports candidate recall, top-1 accuracy, MRR@5, per-query rank changes, and p50 and p95 latency. The default run measures two fresh CLI processes per query and mode. [Experiment methodology and results](docs/reranking-experiment.md)

## Code layout

The `memory` module defines the `Embedder`, `Reranker`, and `NoteStore` traits and the `Memory` service that uses them. It depends on no other module. The `models` and `storage` modules hold the implementations. The `cli` module connects them.

| Path | Purpose |
| --- | --- |
| `src/memory/` | Shared types, the three traits, and the `Memory` service. |
| `src/models/bge.rs` | `Embedder` for BGE small English v1.5, on Candle. |
| `src/models/hs_rerank.rs` | `Reranker` for hs-rerank-1, on ONNX Runtime. |
| `src/storage/lance.rs` | `NoteStore` for embedded LanceDB. |
| `src/cli/` | Commands, JSON output, the `visualise` web page, and the hidden `model-check` command. |

To change a model or the database, add a type that implements the trait. Then change the type that `src/cli/mod.rs` creates. A store keeps the model name and revision with each note. Recall only compares notes from the model that embedded the query.
