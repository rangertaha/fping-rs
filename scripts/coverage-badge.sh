#!/bin/sh
# Turns a cargo llvm-cov JSON summary into a shields.io endpoint file.
# Usage: scripts/coverage-badge.sh cov.json > coverage.json
set -eu

python3 - "$1" <<'PY'
import json, sys

pct = int(json.load(open(sys.argv[1]))["data"][0]["totals"]["lines"]["percent"])
color = "red"
for limit, name in [(90, "brightgreen"), (80, "green"), (70, "yellowgreen"), (60, "yellow")]:
    if pct >= limit:
        color = name
        break
print(json.dumps({"schemaVersion": 1, "label": "coverage", "message": f"{pct}%", "color": color}))
PY
