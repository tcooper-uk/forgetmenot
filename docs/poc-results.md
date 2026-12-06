# POC results

The Linux x86-64 release passed the offline checks on 6 December 2026. The executable ran in a Debian 13 container with networking disabled, a fresh home directory, and an empty database directory. The host was Codex Cloud on an AMD EPYC 9V74 with a two-CPU quota. Linkage inspection found only standard Linux system libraries.

BGE returned 384 finite values with an L2 norm of 0.9999997. The relevant café note had cosine similarity 0.674 and the unrelated coding note scored 0.268. The same pair scored 4.241 and −12.021 with hs-rerank-1. Separate CLI processes preserved the saved UUID and exact text, including whitespace and Unicode. Empty recall, the 512-token boundary, and concurrent first writes also passed.

## Retrieval

The fixture contains 24 notes and six queries. The check confirmed that both modes drew from the same 20 candidates for each query. Ranks below are one-based.

| Expected note | Exact cosine rank | Reranked rank |
| --- | ---: | ---: |
| Quiet café preference | 1 | 1 |
| LanceDB row layout decision | 1 | 1 |
| Edinburgh train seat preference | 1 | 1 |
| Backup retention schedule | 2 | 2 |
| Rosemary watering preference | 1 | 1 |
| Rust pull request checks | 2 | 2 |

## Runtime

The release executable was 617,744,792 bytes (589.1 MiB). Each timed recall used a fresh process and included startup, model loading, database access, ranking, and JSON output. The first recall is the first timed fixture query for each mode. The container used normal OS page caching. The median and maximum RSS are over the six fixture queries in each mode.

| Metric | Exact cosine | With reranking |
| --- | ---: | ---: |
| First recall | 142 ms | 1,927 ms |
| Median recall | 147 ms | 1,891 ms |
| Peak RSS | 333 MiB | 881 MiB |

Both modes found all six expected notes in their first two results. Reranking increased median latency by about 13× and peak RSS by about 2.6× on this fixture. Keep reranking opt-in through `--rerank`.

## Apple Silicon

Native macOS arm64 verification is pending. The build and offline verification commands are available for an Apple Silicon checkout, and GitHub Actions has a native macOS arm64 job for the same checks. [Build and verification instructions](../README.md) · [POC release workflow](../.github/workflows/poc.yml)
