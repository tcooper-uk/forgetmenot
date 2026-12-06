# Forgetmenot proof of concept

Build a Rust CLI that saves a short note to embedded LanceDB and retrieves it by meaning. The release executable bundles both models and their tokenizers, so a fresh machine can remember and recall notes offline. The PoC also measures what reranking adds to the search results and how much time it costs.

## Cloud workspace

Use **Codex Cloud on Linux x86-64 with CPU inference** as the primary development workspace. The Linux release gets the first offline verification. Build and verify a separate macOS arm64 executable for Apple Silicon. If an interactive browser editor is needed, use GitHub Codespaces with the same Linux prerequisites and repo-local build commands. [Codex Cloud](https://learn.chatgpt.com/docs/cloud) · [GitHub Codespaces](https://docs.github.com/en/codespaces/about-codespaces/what-are-codespaces)

1. Select the project's private GitHub repository in Codex Cloud and grant Codex access if prompted. [Forgetmenot repository](https://github.com/tcooper-uk/forgetmenot)
2. Set up a pinned Rust toolchain and the native build dependencies for LanceDB and CPU ONNX Runtime. Keep the build and asset-fetch commands in the repository so the cloud workspace and local checkout can run the same steps.
3. Fetch Cargo dependencies and pinned model assets during setup. Verify checksums and keep the model files and test LanceDB directories outside tracked source. Build the release executable with the assets embedded.
4. Test distribution in a clean Linux environment with networking disabled, no model cache, and no separately installed inference runtime. Copy in the release executable and use a fresh writable directory for LanceDB. Repeat this check separately on macOS arm64.

## CLI contract

```sh
forgetmenot --db ./memories remember "The user doesn't like busy cafes, we should only recommend quite ones"
forgetmenot --db ./memories recall "Where should we go for a quiet coffee?"
forgetmenot --db ./memories recall --rerank "Where should we go for a quiet coffee?"
```

- `remember` saves a nonempty note that fits within BGE's input limit and prints its stable ID. Preserve the original text exactly.
- `recall` returns up to five matches from an exact cosine search. `--rerank` scores the same candidate pool of up to 20 notes with `hs-rerank-1` before returning the first five.
- Store one row per note with its ID, original text, creation time, embedding model and revision, and 384 `Float32` vector values. Generate token IDs in memory for each model call.

## Implementation order

1. **Prove the model loaders and release linkage.** Build a Linux CPU smoke test with Hugging Face Tokenizers and Candle for `BAAI/bge-small-en-v1.5`, and `ort` for Hindsight's int8 ONNX export of `hs-rerank-1`. Verify that BGE returns 384 finite values with unit norm within floating-point tolerance. Verify that the reranker orders a known relevant candidate above an irrelevant one and returns distinct scores. Run the packaged executable in the clean offline environment before building out the CLI.
2. **Connect Remember and Recall to LanceDB.** Save the text and embedding together. Use one CLI process to write and a second to read the directory. Check that the retrieved ID and text match what was written, an empty store returns no matches, and empty or over-limit notes fail without creating a row.
3. **Compare retrieval with and without reranking.** Use about 24 short notes and six queries with expected matches. Include the café preference, a coding decision, paraphrases, and distractors with similar wording. Record the expected note's rank in both modes using the same candidate pool. Both example workflows should retrieve the intended note in the first five results.
4. **Verify the release and record the results.** Run Remember and Recall, with and without reranking, offline from separate processes. Record executable size, cold-start time, peak memory, and recall latency for both modes on the same cloud machine. Use the ranking changes and measured cost to decide whether to enable reranking by default.

## Completion criteria

- The Linux release passes the offline model and persistence checks, with no setup steps on the target machine after copying in the executable.
- The macOS arm64 release passes the same checks separately.
- The fixed retrieval fixture produces a written comparison of ranking and runtime cost for both modes.
