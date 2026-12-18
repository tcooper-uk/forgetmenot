# Forgetmenot project plan

## Project goal

Build an application that stores memories so people and applications can find and use them later.

## Use cases

- **Coding agents.** Save context from a Claude or Codex session so a later session can pick up the work.
- **Note-taking applications.** Store memories from a note-taking workflow and retrieve them when needed.

## Scoped memory and sources

The feature plan covers project and global notes, source links, optional FMN-owned documents, and upgrades for existing databases. [Scoped memory plan](scoped-memory-plan.md) · [Glossary](../GLOSSARY.md)

## Hindsight reference

Forgetmenot will use [Hindsight](https://github.com/hindsightai/hindsight) as its starting reference. The local clone is at `/Users/tom/code/public/hindsight`.

Hindsight scopes memories to banks and exposes three operations. `retain` extracts and stores facts from input, `recall` retrieves relevant memories, and `reflect` synthesizes answers from them. Recall combines semantic, keyword, graph, and temporal retrieval before reranking candidates. [Hindsight architecture](https://github.com/hindsightai/hindsight#core-concepts)

### Default local models

| Role | Model | Configuration |
| --- | --- | --- |
| Embeddings for semantic search | [BAAI/bge-small-en-v1.5](https://huggingface.co/BAAI/bge-small-en-v1.5), 384 dimensions | `HINDSIGHT_API_EMBEDDINGS_LOCAL_MODEL` |
| Cross-encoder for reranking recall candidates | [hindsight-ai/hs-rerank-1](https://huggingface.co/hindsight-ai/hs-rerank-1) | `HINDSIGHT_API_RERANKER_LOCAL_MODEL` |

These defaults were verified in the local clone at `2b59d116d`. Earlier versions used `cross-encoder/ms-marco-MiniLM-L-6-v2` for reranking. [Hindsight model documentation](https://hindsight.ai/oss/developer/models)

## First version

Ship a single compiled executable that runs inference locally without a Python runtime. Use embedded LanceDB to persist the original notes and their embeddings together.

- **Remember.** Accept a note, embed it, and persist its text and vectors.
- **Recall.** Embed a natural-language query and retrieve matching notes by vector similarity. Evaluate reranking the strongest candidates with `hs-rerank-1`, using the query and original text as a pair.

### Proposed memory record

- Save a stable ID, the original text, a creation timestamp, and the embedding with its model and revision.
- Treat the text as the source of truth and the embedding as derived data that can be rebuilt from it. Write both together in one LanceDB row with a stable note ID.
- Generate token IDs in memory for each model call and discard them after inference. Reranking takes the query and saved text together and produces a score for that query.

### Implementation candidates

- **Rust.** Start with Hugging Face Tokenizers and Candle for BGE. Verify first-token pooling, normalization, and expected similarity on fixed examples. Candle also has a ModernBERT implementation, but its sequence classifier applies softmax, which would collapse a one-logit reranker's scores. Evaluate Hindsight's published ONNX export through `ort` and check release linking. [Tokenizers](https://github.com/huggingface/tokenizers) · [Candle BERT example](https://github.com/huggingface/candle/tree/main/candle-examples/examples/bert) · [Candle ModernBERT implementation](https://github.com/huggingface/candle/blob/main/candle-transformers/src/models/modernbert.rs) · [Reranker model card](https://huggingface.co/hindsight-ai/hs-rerank-1) · [ort](https://github.com/pykeio/ort)
- **Go.** Hugot can run ONNX models through ONNX Runtime or its native Go backend. Test both exact models and query–note pair tokenization before relying on a backend for distribution. [Hugot](https://github.com/knights-analytics/hugot)

### Storage

**LanceDB** runs in-process and stores its data in a local directory. A single row will hold the original note, its metadata, and a `FixedSizeList<Float32, 384>` embedding. Start with built-in exact vector search and measure recall latency before adding an index. Check the cost of repeated small writes and whether they warrant compaction. [LanceDB Rust API](https://docs.rs/lancedb/latest/lancedb/) · [Table maintenance](https://docs.rs/lancedb/latest/lancedb/table/struct.Table.html#method.optimize)

### Offline distribution

Target a release that works offline on first launch. Fetch pinned weights, tokenizer files, and model configuration at build time and embed them in the executable. Candle can load BGE safetensors from bytes. The `ort` session builder can load an ONNX model from bytes and accept external tensor data from memory if needed. Verify the ONNX Runtime linkage and run Remember and Recall on a clean machine with networking disabled. [Rust include_bytes](https://doc.rust-lang.org/std/macro.include_bytes.html) · [Candle weight loader](https://docs.rs/candle-nn/latest/candle_nn/var_builder/struct.VarBuilderArgs.html#method.from_slice_safetensors) · [ort session builder](https://docs.rs/ort/latest/ort/session/builder/struct.SessionBuilder.html)

## Open decisions

- Which inference runtime should we ship for each model, and which OS and architecture targets should we build first?
- Should Forgetmenot support editing or exporting notes as Markdown or Parquet?
- How should long notes be split for embedding and presented in recall results?
- What should the initial command interface and note metadata look like?

## Proof of concept

See the [PoC plan](poc-plan.md) for the cloud workspace, CLI contract, implementation order, and completion criteria.
