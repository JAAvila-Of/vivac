#!/usr/bin/env bash
# Scenario 1: three clients at once against one server. Two of them submit
# signed changes while the third only watches.
#
# What a pass proves: concurrent writers on separate connections each get
# every operation admitted exactly once, no revision is skipped or repeated
# (the server's revision rose by exactly the number of operations sent), and a
# watching session is told about the newest revision. Neither writer may meet
# more than --max-conflict-run conflicts in a row (default 100): conflicts are
# retried after a random wait that grows, so a writer is not shut out.
#
# Roles: device 1 submits from this host, device 2 submits through
# --remote-client, device 3 watches through --watch-client. Without those
# options all three run from the local binary.

SCENARIO=concurrent-clients
. "$(dirname "$0")/lib.sh"
parse_options "$@"
prepare "$SCENARIO"

COUNT=${COUNT:-300}
PAUSE_MS=${PAUSE_MS:-0}
WATCH_SECS=${WATCH_SECS:-90}
MAX_CONFLICT_RUN=${MAX_CONFLICT_RUN:-100}

new_server a "$LISTEN" || fail "the server did not start"
PIN=$(server_pin a)
START_REVISION=$(session_revision)
[ -n "$START_REVISION" ] || fail "no session on the local address"

REMOTE_ADDR=$ADDR
[ -n "$REMOTE_CLIENT" ] || REMOTE_ADDR=$LOCAL_ADDR
WATCH_ADDR=$ADDR
[ -n "$WATCH_CLIENT" ] || WATCH_ADDR=$LOCAL_ADDR
REMOTE_FIX=$REMOTE_FIXTURES
[ -n "$REMOTE_CLIENT" ] || REMOTE_FIX=$FIX
WATCH_FIX=$WATCH_FIXTURES
[ -n "$WATCH_CLIENT" ] || WATCH_FIX=$FIX

$WATCH_CMD watch --addr "$WATCH_ADDR" --pin "$PIN" --device 3 --fixtures "$WATCH_FIX" \
  --for "$WATCH_SECS" >"$RUN/client-3-watch.jsonl" 2>"$RUN/client-3-watch.err" &
WATCH_PID=$!
remember "$WATCH_PID"

# The watcher has to be connected before the first change is admitted.
waited=0
while [ -z "$(last_event "$RUN/client-3-watch.jsonl" session)" ]; do
  waited=$((waited + 1))
  [ "$waited" -le 150 ] || fail "the watching client never opened a session"
  kill -0 "$WATCH_PID" 2>/dev/null || fail "the watching client exited early"
  sleep 0.1
done

"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count "$COUNT" --pause-ms "$PAUSE_MS" >"$RUN/client-1-submit.jsonl" 2>"$RUN/client-1-submit.err" &
FIRST_PID=$!
remember "$FIRST_PID"
$REMOTE_CMD submit --addr "$REMOTE_ADDR" --pin "$PIN" --device 2 --fixtures "$REMOTE_FIX" \
  --count "$COUNT" --pause-ms "$PAUSE_MS" >"$RUN/client-2-submit.jsonl" 2>"$RUN/client-2-submit.err" &
SECOND_PID=$!
remember "$SECOND_PID"

wait "$FIRST_PID"
FIRST_STATUS=$?
wait "$SECOND_PID"
SECOND_STATUS=$?

# A local watcher is stopped with a signal, which is the other way out of
# `watch`; a remote one runs to the end of its own time limit.
if [ -z "$WATCH_CLIENT" ]; then
  sleep 1
  kill -TERM "$WATCH_PID" 2>/dev/null
fi
wait "$WATCH_PID"
WATCH_STATUS=$?

FINAL_REVISION=$(session_revision)
EXPECTED=$((START_REVISION + 2 * COUNT))

FIRST_SUMMARY=$(last_event "$RUN/client-1-submit.jsonl" summary)
SECOND_SUMMARY=$(last_event "$RUN/client-2-submit.jsonl" summary)
WATCH_SUMMARY=$(last_event "$RUN/client-3-watch.jsonl" summary)

[ "$FIRST_STATUS" -eq 0 ] || fail "device 1 submit exited with status $FIRST_STATUS"
[ "$SECOND_STATUS" -eq 0 ] || fail "device 2 submit exited with status $SECOND_STATUS"
[ "$(jget "$FIRST_SUMMARY" admitted)" = "$COUNT" ] || fail "device 1 admitted $(jget "$FIRST_SUMMARY" admitted) of $COUNT"
[ "$(jget "$SECOND_SUMMARY" admitted)" = "$COUNT" ] || fail "device 2 admitted $(jget "$SECOND_SUMMARY" admitted) of $COUNT"
[ "$FINAL_REVISION" = "$EXPECTED" ] || fail "revision is $FINAL_REVISION, expected $EXPECTED"
# A writer that waits a random time after each conflict does not lose the race
# over and over; the longest run of conflicts in a row is what shows it.
FIRST_RUN=$(jget "$FIRST_SUMMARY" longest_conflicts)
SECOND_RUN=$(jget "$SECOND_SUMMARY" longest_conflicts)
[ "${FIRST_RUN:-x}" -le "$MAX_CONFLICT_RUN" ] 2>/dev/null || fail "device 1 met ${FIRST_RUN:-no count of} conflicts in a row, more than $MAX_CONFLICT_RUN"
[ "${SECOND_RUN:-x}" -le "$MAX_CONFLICT_RUN" ] 2>/dev/null || fail "device 2 met ${SECOND_RUN:-no count of} conflicts in a row, more than $MAX_CONFLICT_RUN"
[ "$WATCH_STATUS" -eq 0 ] || fail "the watching client exited with status $WATCH_STATUS"
[ "$(jget "$WATCH_SUMMARY" ok)" = true ] || fail "the watching client reported a failure"
[ "$(jget "$WATCH_SUMMARY" last_revision)" = "$FINAL_REVISION" ] || fail "the watcher last saw revision $(jget "$WATCH_SUMMARY" last_revision), not $FINAL_REVISION"
[ "$(jget "$WATCH_SUMMARY" advanced)" -ge 1 ] || fail "the watcher was never told of an advance"

verdict PASS "revision $START_REVISION to $FINAL_REVISION by 2 x $COUNT operations; conflicts $(jget "$FIRST_SUMMARY" conflicts) and $(jget "$SECOND_SUMMARY" conflicts), longest run in a row $FIRST_RUN and $SECOND_RUN; watcher told of $(jget "$WATCH_SUMMARY" advanced) advances, ended by $(jget "$WATCH_SUMMARY" reason)"
