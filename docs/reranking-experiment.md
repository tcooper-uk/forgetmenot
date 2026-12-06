# Reranking experiment

The benchmark compares exact cosine search with the bundled GTE ModernBERT Base INT8 reranker on the same candidate pool. Run it with the current release executable.

```sh
python3 scripts/benchmark-reranking.py > /tmp/forgetmenot-reranking.json
```

Pass an executable as the first argument to test another build. Use `--repeats` to change the number of timed samples per query and mode. The seed controls timing order. The script copies the executable and loads the notes into a temporary database.

## Fixture

The frozen fixture contains 72 synthetic notes and 36 queries. Each query has one manually labeled relevant note and a close distractor. Six queries cover each of current decisions, project scope, negation, exceptions, paraphrases, and routine lookups. For example, the production snapshot query has a current 30-day policy and an archived seven-day policy with similar wording. The labels were written before the experiment ran. The report includes the fixture's SHA-256. [Fixture](../scripts/reranking-fixture.json)

Use `--fixture` to supply another JSON file with the same structure. The `notes` object maps stable keys to note texts. Each query has an `id`, `category`, `text`, and `expected` note key.

## Metrics

- **Candidate recall@20** is the fraction of queries whose labeled note is among the 20 cosine candidates. The benchmark checks membership for both modes on every query.
- **Top-1 accuracy** is the fraction of queries whose labeled note ranks first. **MRR@5** averages the reciprocal rank of the labeled note, with zero credit beyond the top five. Wins and losses count increases and decreases in reciprocal rank, respectively. The report includes the full candidate rank and the returned top five for both modes.
- **Latency** measures public `recall` calls from fresh processes after diagnostic queries, with OS caching available. The script shuffles query order and alternates which mode runs first. The p50 is the median and the p95 uses the nearest-rank percentile. The default two rounds produce 72 samples per mode. The report also records the maximum measured RSS.

## Model choice

The four-way benchmark compared exact cosine, hs-rerank-1, GTE INT8, and MiniLM INT8. GTE had the best top-1 accuracy and MRR@5 on Linux and Apple Silicon. On the MacBook, it raised top-1 accuracy from 23/36 to 24/36 relative to exact cosine and reduced p95 latency by 64 ms and peak memory by 48% relative to hs-rerank-1. Exact cosine is the default, and `--rerank` selects GTE. [Four-way results](https://github.com/tcooper-uk/forgetmenot/blob/ce809eadab629ce79abbddd9d544cc025570bbad/docs/reranking-experiment.md#compare-gte-and-minilm)

## Linux results

The original benchmark ran on 6 December 2026 using the Linux x86-64 POC release with hs-rerank-1 inside a Debian 13 container with networking disabled. Candidate recall@20 was 35/36. The current schema-approval note fell outside the pool, so both modes missed it.

| Metric | Exact cosine | With reranking |
| --- | ---: | ---: |
| Top-1 accuracy | 23/36 | 23/36 |
| MRR@5 | 0.806 | 0.797 |
| p50 latency | 165.94 ms | 1,854.53 ms |
| p95 latency | 392.64 ms | 2,125.97 ms |
| Peak RSS | 335 MiB | 887 MiB |

Reranking improved one query, tied on 33, and regressed on two.

| Query | Exact rank | Reranked rank | Result |
| --- | ---: | ---: | --- |
| Build the next Elmstead release for Apple Silicon | 2 | 1 | The current native-build decision moved above the superseded checklist. |
| Upload a PDF to the expense importer | 1 | 2 | The support upload form moved above the note that says the expense importer rejects PDFs. |
| Keep the search box from sending a request on every keystroke | 2 | 5 | The note about waiting for a pause in typing moved down. |

On this fixture, both modes placed the same number of labeled notes first. Reranking lowered MRR@5 and increased median latency by about 11×. These results support keeping reranking opt-in.
