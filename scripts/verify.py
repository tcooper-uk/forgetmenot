#!/usr/bin/env python3
"""Run a copied release binary in a clean workspace and measure its speed and memory.

scripts/verify-offline.sh runs this script with the network blocked. The behavior
checks are in tests/cli.rs.
"""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import time
import uuid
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

    timings = {False: [], True: []}
    for item in fixture["queries"]:
        for rerank in timings:
            _, sample = release.recall(db, item["text"], rerank)
            timings[rerank].append(sample)

    ranks = []
    for item in fixture["queries"]:
        exact, _ = release.recall(db, item["text"], command="candidates")
        reranked, _ = release.recall(db, item["text"], rerank=True, command="candidates")
        ranks.append(
            {
                "query": item["text"],
                "expected": item["expected"],
                "exact_rank": rank(exact, ids[item["expected"]]),
                "reranked_rank": rank(reranked, ids[item["expected"]]),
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
        report = {
            "platform": f"{os.uname().sysname} {os.uname().machine}",
            "binary_bytes": release.binary.stat().st_size,
            "model_check": {**model, **smoke_timing},
            **retrieval_check(release, fixture),
        }
    print(json.dumps(report, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
