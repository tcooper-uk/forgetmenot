#!/usr/bin/env python3
"""Fill a database with the notes from a fixture, to test `visualise` and `recall`."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
FIXTURES = {
    "retrieval": SCRIPTS / "retrieval-fixture.json",
    "reranking": SCRIPTS / "reranking-fixture.json",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, default=Path("memories"), help="database directory")
    parser.add_argument(
        "--fixture",
        default="reranking",
        help="retrieval (24 notes), reranking (72 notes), or a path to a fixture file",
    )
    parser.add_argument(
        "--binary",
        type=Path,
        default=SCRIPTS.parent / "target/release/forgetmenot",
        help="release executable",
    )
    parser.add_argument("--append", action="store_true", help="add notes to a database that has data")
    args = parser.parse_args()

    if not args.binary.is_file():
        sys.exit(f"Missing executable: {args.binary}. Build it first.")
    if args.db.exists() and any(args.db.iterdir()) and not args.append:
        sys.exit(f"{args.db} already has data. Use --append to add notes to it.")

    fixture = Path(FIXTURES.get(args.fixture, args.fixture))
    notes = json.loads(fixture.read_text())["notes"]
    for count, text in enumerate(notes.values(), 1):
        subprocess.run([args.binary, "--db", args.db, "remember", "--", text], check=True, stdout=subprocess.DEVNULL)
        print(f"\r{count}/{len(notes)} notes", end="", flush=True)
    print(f"\nSaved {len(notes)} notes to {args.db}.")


if __name__ == "__main__":
    main()
