# POC results

The Linux x86-64 release passed the offline checks on 6 December 2026. The executable ran in a Debian 13 container with networking disabled, a fresh home directory, and an empty database directory. The host was Codex Cloud on an AMD EPYC 9V74 with a two-CPU quota. Linkage inspection found only standard Linux system libraries.

The repository owner's run on an Apple Silicon MacBook passed the macOS arm64 verification suite.

On both platforms, BGE returned 384 finite values. The L2 norm was 0.9999997 on Linux and 0.99999976 on macOS. Rounded to three decimals, the relevant café note had cosine similarity 0.674 and the unrelated coding note scored 0.268 on both systems. The same pair scored 4.241 and −12.021 with hs-rerank-1. Separate CLI processes preserved the saved UUID and exact text, including whitespace and Unicode. Empty recall, the 512-token boundary, and concurrent first writes also passed.

## Retrieval

The fixture contains 24 notes and six queries. On each platform, both modes drew from the same 20 candidates for each query. Both platforms produced the ranks below, with 1 representing the best match.

| Expected note | Exact cosine rank | Reranked rank |
| --- | ---: | ---: |
| Quiet café preference | 1 | 1 |
| LanceDB row layout decision | 1 | 1 |
| Edinburgh train seat preference | 1 | 1 |
| Backup retention schedule | 2 | 2 |
| Rosemary watering preference | 1 | 1 |
| Rust pull request checks | 2 | 2 |

## Runtime

The Linux executable was 617,744,792 bytes (589.1 MiB). The macOS executable was 571,573,152 bytes (545.1 MiB). Each timed recall used a fresh process and included startup, model loading, database access, ranking, and JSON output. The first recall is the first timed fixture query for each mode. The Linux container used normal OS page caching. The median and maximum RSS are over the six fixture queries in each mode.

| Metric | Linux exact | Linux reranked | macOS exact | macOS reranked |
| --- | ---: | ---: | ---: | ---: |
| First recall | 142 ms | 1,927 ms | 66.68 ms | 485.97 ms |
| Median recall | 147 ms | 1,891 ms | 69.07 ms | 498.60 ms |
| Peak RSS | 333 MiB | 881 MiB | 374 MiB | 1,148 MiB |

Both modes found all six expected notes in their first two results. Reranking increased median latency by about 13× on Linux and 7.2× on macOS. Peak RSS increased by about 2.6× and 3.1×, respectively. Keep reranking opt-in through `--rerank`.
