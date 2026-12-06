#!/usr/bin/env python3
"""Exercise a copied release binary and measure the fixed retrieval fixture."""

import argparse
import json
import math
import os
import shutil
import statistics
import subprocess
import tempfile
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def require(condition, message):
    if not condition:
        raise AssertionError(message)


class Release:
    def __init__(self, binary, work):
        self.binary = work / "forgetmenot"
        shutil.copy2(binary, self.binary)
        self.work = work
        home = work / "empty-home"
        home.mkdir()
        self.env = {
            "HOME": str(home),
            "XDG_CACHE_HOME": str(home / "cache"),
            "PATH": os.defpath,
        }

    def run(self, *args, error=None):
        command = [self.binary, *args]
        with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
            start = time.perf_counter()
            with subprocess.Popen(
                command,
                cwd=self.work,
                env=self.env,
                stdout=stdout,
                stderr=stderr,
                stdin=subprocess.DEVNULL,
            ) as child:
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                elapsed = time.perf_counter() - start
            stdout.seek(0)
            stderr.seek(0)
            output = stdout.read().decode()
            details = stderr.read().decode(errors="replace")
        if error is None:
            require(child.returncode == 0, f"{command[1:]} failed: {details}")
        else:
            require(
                child.returncode != 0 and error in details,
                f"expected {error!r} from {command[1:]}: {details}",
            )
        rss = usage.ru_maxrss if os.uname().sysname == "Darwin" else usage.ru_maxrss * 1024
        return output, {"wall_ms": round(elapsed * 1000, 2), "peak_rss_bytes": rss}

    def remember(self, db, text):
        output, _ = self.run("--db", db, "remember", "--", text)
        note_id = output.strip()
        require(str(uuid.UUID(note_id)) == note_id, "remember must print the persisted UUID")
        return note_id

    def recall(self, db, query, rerank=False, command="recall"):
        flags = ["--rerank"] if rerank else []
        output, timing = self.run("--db", db, command, *flags, "--", query)
        return json.loads(output), timing


def persistence_checks(release):
    db = release.work / "notes with spaces"
    query = "Where should we go for a quiet coffee?"
    for rerank in (False, True):
        results, _ = release.recall(db, query, rerank)
        require(results == [], "fresh store returned results")
    require(not db.exists(), "recall created a database for a missing path")

    for empty in ("", " \t\n"):
        release.run("--db", db, "remember", empty, error="note cannot be empty")
    release.run(
        "--db", db, "remember", "coffee " * 511, error="accepts at most 512"
    )
    require(not db.exists(), "an invalid note created a database")

    db.mkdir()
    results, _ = release.recall(db, query)
    require(results == [], "an existing empty directory returned results")
    text = "  The user avoids busy cafés.\n\tSuggest somewhere quiet for coffee.  "
    note_id = release.remember(db, text)
    for rerank in (False, True):
        results, _ = release.recall(db, query, rerank)
        require(len(results) == 1, "expected exactly one persisted row")
        match = results[0]
        require(match["id"] == note_id and match["text"] == text, "persisted note changed")
        require(match["created_at"].endswith("Z"), "expected a UTC creation time")
        require(math.isfinite(match["cosine_distance"]), "expected a finite cosine distance")
        require(("rerank_score" in match) == rerank, "incorrect recall score fields")
        if rerank:
            require(math.isfinite(match["rerank_score"]), "expected a finite reranker score")

    release.run("--db", db, "remember", "coffee " * 511, error="accepts at most 512")
    results, _ = release.recall(db, query)
    require(len(results) == 1 and results[0]["id"] == note_id, "invalid note changed the store")
    release.remember(release.work / "token-limit", "coffee " * 510)

    shared_db = release.work / "concurrent-writers"
    texts = ["Quiet coffee is better for work.", "Use decaf in the afternoon."]
    with ThreadPoolExecutor(max_workers=2) as pool:
        writes = [pool.submit(release.remember, shared_db, note) for note in texts]
        expected = dict(zip((write.result() for write in writes), texts))
    results, _ = release.recall(shared_db, query)
    require(
        {row["id"]: row["text"] for row in results} == expected and len(results) == 2,
        "concurrent writes lost or duplicated a note",
    )


def rank(rows, target):
    return next((index for index, row in enumerate(rows, 1) if row["id"] == target), None)


def performance(samples):
    return {
        "first_recall_ms": samples[0]["wall_ms"],
        "median_recall_ms": round(statistics.median(sample["wall_ms"] for sample in samples), 2),
        "peak_rss_bytes": max(sample["peak_rss_bytes"] for sample in samples),
    }


def retrieval_check(release, fixture):
    db = release.work / "fixture-db"
    ids = {key: release.remember(db, text) for key, text in fixture["notes"].items()}
    require(len(ids) == len(set(ids.values())), "remember returned duplicate IDs")

    timings = {False: [], True: []}
    public_results = {}
    for item in fixture["queries"]:
        for rerank in timings:
            results, sample = release.recall(db, item["text"], rerank)
            require(len(results) == 5, "public recall did not cap results at five")
            timings[rerank].append(sample)
            public_results[item["expected"], rerank] = results

    ranks = []
    for item in fixture["queries"]:
        expected, query = item["expected"], item["text"]
        exact, _ = release.recall(db, query, command="candidates")
        reranked, _ = release.recall(db, query, rerank=True, command="candidates")
        pool = min(20, len(ids))
        require(len(exact) == len(reranked) == pool, "incorrect candidate pool size")
        require(
            {row["id"] for row in exact} == {row["id"] for row in reranked},
            "reranking changed the candidate pool",
        )
        require(exact[:5] == public_results[expected, False], "exact recall returned different rows")
        require(
            reranked[:5] == public_results[expected, True], "reranked recall returned different rows"
        )
        exact_rank = rank(exact, ids[expected])
        reranked_rank = rank(reranked, ids[expected])
        if expected in {"quiet-cafes", "lancedb-layout"}:
            require(
                exact_rank in range(1, 6) and reranked_rank in range(1, 6),
                f"{expected} missed the top five in an example workflow",
            )
        ranks.append(
            {
                "query": query,
                "expected": expected,
                "exact_rank": exact_rank,
                "reranked_rank": reranked_rank,
            }
        )

    return {
        "notes": len(ids),
        "ranks": ranks,
        "exact": performance(timings[False]),
        "reranked": performance(timings[True]),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    fixture = json.loads(Path(__file__).with_name("retrieval-fixture.json").read_text())
    with tempfile.TemporaryDirectory(prefix="forgetmenot-verify-") as work:
        release = Release(args.binary.resolve(strict=True), Path(work))
        model_output, smoke_timing = release.run("model-check")
        model = json.loads(model_output)
        require(model["dimensions"] == 384, "BGE returned the wrong dimension")
        require(abs(model["l2_norm"] - 1.0) < 1e-5, "BGE did not return a unit vector")
        require(model["relevant_logit"] > model["irrelevant_logit"], "incorrect reranking")
        persistence_checks(release)
        report = {
            "platform": f"{os.uname().sysname} {os.uname().machine}",
            "binary_bytes": release.binary.stat().st_size,
            "model_check": {**model, **smoke_timing},
            "persistence_checks": "passed",
            **retrieval_check(release, fixture),
        }
    print(json.dumps(report, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
