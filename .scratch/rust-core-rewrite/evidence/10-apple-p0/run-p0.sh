#!/usr/bin/env bash
set -eu
ROOT=/tmp/spool-p0-probes-v1
BIN="$ROOT/target/debug/spool-p0-probes"
ART="$ROOT/artifacts"
mkdir -p "$ART"
cargo build --manifest-path "$ROOT/Cargo.toml"
{
  sw_vers
  uname -m
  rustc -vV | head -5
  echo "started_at=$(date -Iseconds)"
} | tee "$ART/environment.log"

NSUnbufferedIO=YES "$BIN" skylight 2>&1 | tee "$ART/p0-c-final.log"
NSUnbufferedIO=YES "$BIN" appkit 2>&1 | tee "$ART/p0-a-final.log"
NSUnbufferedIO=YES "$BIN" ax 2>&1 | tee "$ART/p0-b-core-final.log"

tmp="/tmp/spool-p0-textedit-$(date +%s).txt"
printf 'Spool P0 AX external probe\n' > "$tmp"
open -n -a TextEdit "$tmp"
sleep 2
pid="$(pgrep -n -x TextEdit)"
echo "textedit_pid=$pid file=$tmp" | tee "$ART/p0-b-external-meta.log"
NSUnbufferedIO=YES "$BIN" ax-external "$pid" 2>&1 | tee "$ART/p0-b-external-final.log"
kill -TERM "$pid" 2>/dev/null || true
echo "completed_at=$(date -Iseconds)" | tee -a "$ART/environment.log"
