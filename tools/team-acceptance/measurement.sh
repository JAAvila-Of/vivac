#!/usr/bin/env bash
# Scenario 5: the latency of one admission and the memory of the server, on
# the real server process.
#
# One client submits --count operations back to back (no pause, one at a
# time) and the script reads the round trip of each one from the client's
# own log, and the server's resident memory before and after, from the
# process table. Percentiles are of the whole run, so a run is only as
# representative as the machine it ran on: the verdict carries the numbers
# and the host, and the run directory keeps the raw lines.
#
# What a pass proves: the run completed with every operation admitted once
# and the numbers were collected. It sets no threshold; the numbers are the
# result.
#
# With --remote-client a second run goes through that command, which adds the
# network to the round trip.

SCENARIO=measurement
. "$(dirname "$0")/lib.sh"
parse_options "$@"
prepare "$SCENARIO"

COUNT=${COUNT:-500}
SERVER_DIR="$RUN/server-a"

new_server a "$LISTEN" || fail "the server did not start"
PIN=$(server_pin a)
PID=$(cat "$SERVER_DIR/pid")

resident_kb() { ps -o rss= -p "$PID" | tr -d ' '; }
peak_kb() { sed -n 's/^VmHWM:[[:space:]]*\([0-9]*\) kB.*/\1/p' "/proc/$PID/status" 2>/dev/null; }

# min, median, 99th percentile, max and mean of the "us" values, in microseconds.
percentiles() {
  grep '"event":"admitted"' "$1" | sed -n 's/.*"us":\([0-9]*\).*/\1/p' | sort -n | awk '
    { v[NR] = $1; sum += $1 }
    END {
      if (NR == 0) { exit 1 }
      p99 = int((NR * 99 + 99) / 100); if (p99 < 1) { p99 = 1 }
      printf "n=%d min=%d p50=%d p99=%d max=%d mean=%d", NR, v[1], v[int((NR + 1) / 2)], v[p99], v[NR], sum / NR
    }'
}

RSS_BEFORE=$(resident_kb)
START_SECONDS=$(date +%s)
"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count "$COUNT" >"$RUN/local-submit.jsonl" 2>"$RUN/local-submit.err" \
  || fail "the local run failed: $(last_event "$RUN/local-submit.jsonl" halt)"
ELAPSED=$(($(date +%s) - START_SECONDS))
RSS_AFTER=$(resident_kb)
PEAK=$(peak_kb)
LOCAL=$(percentiles "$RUN/local-submit.jsonl") || fail "no admission lines to measure"

REMOTE_STATS=""
if [ -n "$REMOTE_CLIENT" ]; then
  $REMOTE_CMD submit --addr "$ADDR" --pin "$PIN" --device 2 --fixtures "$REMOTE_FIXTURES" \
    --count "$COUNT" >"$RUN/remote-submit.jsonl" 2>"$RUN/remote-submit.err" \
    || fail "the remote run failed: $(last_event "$RUN/remote-submit.jsonl" halt)"
  REMOTE_STATS=$(percentiles "$RUN/remote-submit.jsonl") || fail "no remote admission lines to measure"
  RSS_AFTER=$(resident_kb)
  PEAK=$(peak_kb)
fi

STORE_KB=$(du -sk "$SERVER_DIR/state" | cut -f1)
{
  echo "host: $(uname -srm)"
  echo "local client round trip (us): $LOCAL"
  [ -z "$REMOTE_STATS" ] || echo "remote client round trip (us): $REMOTE_STATS"
  echo "operations: $COUNT in about $ELAPSED s"
  echo "server resident memory: ${RSS_BEFORE} kB before, ${RSS_AFTER} kB after, peak ${PEAK:-unknown} kB"
  echo "state size: $STORE_KB kB"
} >"$RUN/measurement.txt"

verdict PASS "local round trip (us) $LOCAL; server resident ${RSS_BEFORE} kB to ${RSS_AFTER} kB, peak ${PEAK:-unknown} kB${REMOTE_STATS:+; remote client round trip (us) $REMOTE_STATS}"
