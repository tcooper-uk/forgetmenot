#!/usr/bin/env python3
"""Measure the ranking and latency impact of the bundled GTE reranker on labeled notes."""

import argparse
import hashlib
import json
import math
import os
import random
import statistics
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

from verify import Release, require

ROOT = Path(__file__).resolve().parents[1]
CANDIDATE_LIMIT = 20
RECALL_LIMIT = 5
MODES = ("exact", "reranked")


def nonempty_string(value):
    return isinstance(value, str) and bool(value.strip())


def load_fixture(path):
    data = path.read_bytes()
    fixture = json.loads(data)
    if not isinstance(fixture, dict):
        raise ValueError("fixture must contain notes and queries")

    notes = fixture.get("notes")
    queries = fixture.get("queries")
    if not isinstance(notes, dict) or not notes or any(
        not nonempty_string(key) or not nonempty_string(text) for key, text in notes.items()
    ):
        raise ValueError("fixture notes must map nonempty keys to nonempty text")
    if not isinstance(queries, list) or not queries:
        raise ValueError("fixture must contain at least one query")

    seen = set()
    for index, query in enumerate(queries, 1):
        if not isinstance(query, dict) or any(
            not nonempty_string(query.get(field)) for field in ("id", "category", "text", "expected")
        ):
            raise ValueError(f"query {index} needs an id, category, text, and expected note key")
        if query["id"] in seen:
            raise ValueError(f"duplicate query id {query['id']!r}")
        if query["expected"] not in notes:
            raise ValueError(f"query {query['id']!r} refers to unknown note {query['expected']!r}")
        seen.add(query["id"])
    return notes, queries, hashlib.sha256(data).hexdigest()


def reciprocal_rank_at_5(rank):
    return 1 / rank if rank is not None and rank <= RECALL_LIMIT else 0.0


def ranking_summary(rows):
    count = len(rows)
    summary = {
        "queries": count,
        "candidate_recall_at_20": round(sum(row["in_candidate_pool"] for row in rows) / count, 6),
        "wins": sum(row["outcome"] == "win" for row in rows),
        "ties": sum(row["outcome"] == "tie" for row in rows),
        "losses": sum(row["outcome"] == "loss" for row in rows),
    }
    for mode in MODES:
        ranks = [row[mode]["rank"] for row in rows]
        summary[mode] = {
            "top1_accuracy": round(ranks.count(1) / count, 6),
            "mrr_at_5": round(statistics.mean(map(reciprocal_rank_at_5, ranks)), 6),
        }
    return summary


def latency_summary(samples):
    times = sorted(sample["wall_ms"] for sample in samples)
    return {
        "samples": len(times),
        "p50_ms": round(statistics.median(times), 2),
        "p95_ms": times[math.ceil(0.95 * len(times)) - 1],
        "peak_rss_bytes": max(sample["peak_rss_bytes"] for sample in samples),
    }


def evaluate_query(release, db, query, key_by_id):
    key = query["expected"]
    rankings = {}
    for mode in MODES:
        rows, _ = release.recall(db, query["text"], rerank=mode == "reranked", command="candidates")
        notes = [key_by_id[row["id"]] for row in rows]
        require(
            len(notes) == len(set(notes)) == min(CANDIDATE_LIMIT, len(key_by_id)),
            f"{query['id']}: {mode} returned an invalid candidate pool",
        )
        rankings[mode] = notes
    exact, reranked = (rankings[mode] for mode in MODES)
    require(set(exact) == set(reranked), f"{query['id']}: reranking changed the candidate pool")

    result = {**query, "in_candidate_pool": key in exact}
    for mode in MODES:
        notes = rankings[mode]
        result[mode] = {
            "rank": notes.index(key) + 1 if key in notes else None,
            "top5": notes[:RECALL_LIMIT],
        }
    exact_score = reciprocal_rank_at_5(result["exact"]["rank"])
    reranked_score = reciprocal_rank_at_5(result["reranked"]["rank"])
    if reranked_score > exact_score:
        result["outcome"] = "win"
    elif reranked_score < exact_score:
        result["outcome"] = "loss"
    else:
        result["outcome"] = "tie"
    return result


def measure_latency(release, db, rows, key_by_id, repeats, seed):
    samples = {mode: [] for mode in MODES}
    rng = random.Random(seed)
    order = list(range(len(rows)))
    for repeat in range(repeats):
        print(f"Measuring fresh recall processes, round {repeat + 1} of {repeats}", file=sys.stderr)
        rng.shuffle(order)
        for index in order:
            query = rows[index]
            modes = MODES if (index + repeat) % 2 == 0 else MODES[::-1]
            for mode in modes:
                found, sample = release.recall(db, query["text"], rerank=mode == "reranked")
                public_notes = [key_by_id[row["id"]] for row in found]
                require(
                    public_notes == query[mode]["top5"],
                    f"{query['id']}: public {mode} recall differs from candidate ranking",
                )
                samples[mode].append(sample)
    return {mode: latency_summary(values) for mode, values in samples.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="?", default=ROOT / "target/release/fmn")
    parser.add_argument("--fixture", type=Path, default=Path(__file__).with_name("reranking-fixture.json"))
    parser.add_argument("--repeats", type=int, default=2, help="timed runs per query and mode (default: 2)")
    parser.add_argument("--seed", type=int, default=42, help="seed for timing order (default: 42)")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be at least 1")
    try:
        notes, queries, digest = load_fixture(args.fixture)
        binary = args.binary.resolve(strict=True)
    except (OSError, ValueError) as error:
        parser.error(str(error))

    with tempfile.TemporaryDirectory(prefix="forgetmenot-benchmark-") as work:
        release = Release(binary, Path(work))
        db = release.work / "benchmark-db"
        version, _ = release.run("--version")
        print(f"Saving {len(notes)} notes to a temporary database", file=sys.stderr)
        key_by_id = {release.remember(db, text): key for key, text in notes.items()}
        require(len(key_by_id) == len(notes), "remember returned duplicate IDs")

        print(f"Checking candidate pools and ranks for {len(queries)} queries", file=sys.stderr)
        rows = [evaluate_query(release, db, query, key_by_id) for query in queries]
        grouped = defaultdict(list)
        for row in rows:
            grouped[row["category"]].append(row)
        latency = measure_latency(release, db, rows, key_by_id, args.repeats, args.seed)
        report = {
            "platform": f"{os.uname().sysname} {os.uname().machine}",
            "binary": {"version": version.strip(), "bytes": release.binary.stat().st_size},
            "fixture": {"file": args.fixture.name, "sha256": digest, "notes": len(notes)},
            "settings": {
                "candidate_limit": CANDIDATE_LIMIT,
                "recall_limit": RECALL_LIMIT,
                "repeats": args.repeats,
                "seed": args.seed,
            },
            "overall": ranking_summary(rows),
            "by_category": {category: ranking_summary(group) for category, group in grouped.items()},
            "latency": latency,
            "queries": rows,
        }
    print(json.dumps(report, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
