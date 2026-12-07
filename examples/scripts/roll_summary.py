#!/usr/bin/env python3
"""Summarize a roll's exposure from `flexctl roll report --json`.

    roll_summary.py SCAN...

Uses only the standard library. Set FLEXCTL to the flexctl binary if it is not on PATH.
"""
import json
import os
import subprocess
import sys

FLEXCTL = os.environ.get("FLEXCTL", "flexctl")


def run(*args):
    done = subprocess.run([FLEXCTL, *args], capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"flexctl {' '.join(args)} failed: {done.stderr.strip()}")
    return done.stdout


def main(files):
    if not files:
        sys.exit("usage: roll_summary.py SCAN...")
    report = json.loads(run("roll", "report", *files, "--json"))
    print("verdict:", report["exposure"]["kind"])
    for line in report["lines"]:
        if line["kind"] == "verdict":
            print(" ", line["text"])
    frames = report["frames"]
    mids = [f["mid"] for f in frames]
    print(f"{len(frames)} frames, mid density {min(mids):.2f} to {max(mids):.2f}")
    # A frame far from the roll's median mid density is worth a second look.
    median = sorted(mids)[len(mids) // 2]
    for f in frames:
        if abs(f["mid"] - median) > 0.05:
            print(f"  frame {f['label']}: mid {f['mid']:.2f} vs median {median:.2f}")


if __name__ == "__main__":
    main(sys.argv[1:])
