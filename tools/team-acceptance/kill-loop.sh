#!/usr/bin/env bash
# Scenario 2: the server is killed with SIGKILL at random moments while one
# client keeps submitting, and is started again each time.
#
# What a pass proves: across every kill, no operation is lost or admitted
# twice (the client reconnects and resends the same bytes; its own check
# fails on a duplicate, a gap or a revision that went down), the revision
# after the run is the revision before it plus the operations sent, and the
# server starts every time on the checkpoint it retained.
#
# The workload is one operation sequence of --count operations (default 900,
# below the 1024 a state can receipt), sent back to back unless --pause-ms
# adds a wait, so that most kills land while a request is in flight. The
# workload has to still be running at the last kill. Delays between kills are random, drawn from
# --delay-min to --delay-max milliseconds; --seed repeats a run.

SCENARIO=kill-loop
. "$(dirname "$0")/lib.sh"
parse_options "$@"
prepare "$SCENARIO"

COUNT=${COUNT:-900}
PAUSE_MS=${PAUSE_MS:-0}
KILLS=${KILLS:-20}
DELAY_MIN=${DELAY_MIN:-50}
DELAY_MAX=${DELAY_MAX:-400}
SEED=${SEED:-$(($(date +%s) % 32768))}
RANDOM=$SEED
[ "$DELAY_MAX" -ge "$DELAY_MIN" ] || die "--delay-max is below --delay-min"

new_server a "$LISTEN" || fail "the server did not start"
PIN=$(server_pin a)
SERVER_DIR="$RUN/server-a"
START_REVISION=$(session_revision)
[ -n "$START_REVISION" ] || fail "no session on the local address"

"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count "$COUNT" --pause-ms "$PAUSE_MS" --retry-secs 120 \
  >"$RUN/client-1-submit.jsonl" 2>"$RUN/client-1-submit.err" &
SUBMIT_PID=$!
remember "$SUBMIT_PID"

echo "seed $SEED" >"$RUN/kills.log"
iteration=1
while [ "$iteration" -le "$KILLS" ]; do
  delay=$((DELAY_MIN + RANDOM % (DELAY_MAX - DELAY_MIN + 1)))
  sleep "$(awk "BEGIN { print $delay / 1000 }")"
  kill -0 "$SUBMIT_PID" 2>/dev/null || fail "the workload ended before kill $iteration; raise --count or --pause-ms"
  "$HERE/server.sh" kill --bin "$BIN" --dir "$SERVER_DIR" || fail "kill $iteration did not end the server"
  retained=$(retained_revision "$SERVER_DIR")
  "$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" \
    || fail "the server did not start after kill $iteration"
  echo "kill $iteration after ${delay} ms: retained checkpoint at revision $retained, server started" >>"$RUN/kills.log"
  iteration=$((iteration + 1))
done

wait "$SUBMIT_PID"
SUBMIT_STATUS=$?
SUMMARY=$(last_event "$RUN/client-1-submit.jsonl" summary)
FINAL_REVISION=$(session_revision)
EXPECTED=$((START_REVISION + COUNT))

[ "$SUBMIT_STATUS" -eq 0 ] || fail "the client exited with status $SUBMIT_STATUS: $(last_event "$RUN/client-1-submit.jsonl" halt)"
[ "$(jget "$SUMMARY" admitted)" = "$COUNT" ] || fail "the client admitted $(jget "$SUMMARY" admitted) of $COUNT"
[ "$FINAL_REVISION" = "$EXPECTED" ] || fail "revision is $FINAL_REVISION, expected $EXPECTED"
[ "$(jget "$SUMMARY" reconnects)" -ge 1 ] || fail "the client never had to reconnect, so no kill reached it"

# One more clean stop and start, to see the retained checkpoint accepted again.
"$HERE/server.sh" stop --bin "$BIN" --dir "$SERVER_DIR" || fail "the server did not stop cleanly"
"$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" || fail "the server did not start after the clean stop"
AFTER=$(session_revision)
[ "$AFTER" = "$FINAL_REVISION" ] || fail "revision is $AFTER after the restart, expected $FINAL_REVISION"

verdict PASS "$KILLS kills, seed $SEED; $COUNT operations admitted once each, revision $START_REVISION to $FINAL_REVISION; client reconnected $(jget "$SUMMARY" reconnects) times, reconciled $(jget "$SUMMARY" reconciled) by exact retry, lost $(jget "$SUMMARY" lost) answers"
