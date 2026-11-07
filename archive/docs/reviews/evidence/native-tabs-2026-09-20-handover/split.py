#!/usr/bin/env python3
"""Split a combined run (samples + gaps + actions) into analyzer-ready files.

  <out>.samples.jsonl  only kind=="sample"     -> input for check3/frames2/neighbours/desktopdiff
  <out>.timeline.jsonl samples+actions+gaps    -> cadence and phase attribution (full record)

Usage: split.py <combined.jsonl> <out-prefix>
"""
import json
import sys
from pathlib import Path

src = Path(sys.argv[1])
prefix = Path(sys.argv[2])

rows = [json.loads(l) for l in src.read_text().splitlines() if l.strip()]
samples = [r for r in rows if r.get("kind") == "sample"]
others = [r for r in rows if r.get("kind") != "sample"]

with open(f"{prefix}.samples.jsonl", "w") as f:
    for r in samples:
        f.write(json.dumps(r, ensure_ascii=False) + "\n")
with open(f"{prefix}.timeline.jsonl", "w") as f:
    for r in sorted(rows, key=lambda r: r.get("t", r.get("started_at", 0))):
        f.write(json.dumps(r, ensure_ascii=False) + "\n")

print(f"{src.name}: {len(samples)} samples, {len(others)} non-sample records")
for r in others:
    if r.get("kind") == "sample_error":
        print("  ERROR RECORD:", r.get("error", "")[:200])
