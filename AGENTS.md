# Forgetmenot

Forgetmenot is a Rust command-line tool. It saves short notes in a local LanceDB database and finds them by meaning. The release executable contains both models and runs offline. See `README.md` for usage and `docs/plan.md` for the project goal.

## Commands

Run all commands from the repository root. Use a native arm64 terminal on Apple Silicon.

```sh
python3 scripts/setup.py                                   # download and verify pinned assets
cargo build --release --locked --offline --jobs 2          # build
cargo fmt                                                  # format
cargo clippy --release --locked --offline --jobs 2         # lint
cargo test --release --locked --offline --jobs 2           # unit tests
scripts/verify-offline.sh                                  # end-to-end check with networking blocked
```

The build fails if `.assets/` is empty. Run `scripts/setup.py` first. The unit tests cover the map projection, the note links, and the web server helpers. They use fake stores and need no models. `scripts/verify-offline.sh` is the main end-to-end check, so run it after any change to behavior.

## Architecture

The `memory` module defines the traits and the `Memory` service. It depends on no other module. `models` and `storage` implement the traits. `cli` connects them.

| Path | Purpose |
| --- | --- |
| `src/memory/` | Shared types, the `Embedder`, `Reranker`, and `NoteStore` traits, and the `Memory` service. |
| `src/models/bge.rs` | `Embedder` for BGE small English v1.5, on Candle. |
| `src/models/hs_rerank.rs` | `Reranker` for hs-rerank-1, on ONNX Runtime. |
| `src/storage/lance.rs` | `NoteStore` for embedded LanceDB. |
| `src/cli/` | Commands, JSON output, and the hidden `model-check` command. |
| `scripts/` | Asset setup, the offline check, and the reranking benchmark. |
| `docs/` | The plan, the proof of concept, and the experiment results. |

## Rules

- Keep `memory` free of imports from `models`, `storage`, and `cli`.
- To change a model or the database, add a type that implements the trait. Do not add model or database code to `memory`.
- Put new code in the module that matches its job. Add a file in `models/` or `storage/` for a new implementation.
- Keep the JSON output of `recall` and the error messages stable. The scripts in `scripts/` read them.
- Do not edit `.assets/`. Change `scripts/models.tsv` and run `scripts/setup.py` to change a pinned model.
- Do not commit `.assets/` or `target/`.
- Do not add a runtime download. The release executable must work offline on first launch.
