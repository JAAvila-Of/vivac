#!/usr/bin/env bash
# Scenario 3: an old copy of the authority store is put back, and the server
# must refuse to start on it.
#
# The state keeps two things apart: the store, and the checkpoint the last
# run retained. A store restored from a backup is older than the checkpoint,
# which is exactly how a rolled-back history looks, so the server has to
# refuse it rather than serve it. Only store/ is restored here; the retained
# checkpoint stays as the last run left it.
#
# What a pass proves: the old store is refused with the server process gone
# and no listening line, and the control that follows shows the refusal was
# about the old store: put the current store back and the same server starts
# and reports the same revision as before.

SCENARIO=old-store-copy
. "$(dirname "$0")/lib.sh"
parse_options "$@"
prepare "$SCENARIO"

COUNT=${COUNT:-20}
SERVER_DIR="$RUN/server-a"

new_server a "$LISTEN" || fail "the server did not start"
PIN=$(server_pin a)

"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count "$COUNT" >"$RUN/client-1-first.jsonl" || fail "the first submit failed"
"$HERE/server.sh" stop --bin "$BIN" --dir "$SERVER_DIR" || fail "the server did not stop"
cp -R "$SERVER_DIR/state/store" "$RUN/store-old" || fail "cannot copy the old store"
OLD_REVISION=$(retained_revision "$SERVER_DIR")

"$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" || fail "the server did not restart"
"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --start "$COUNT" --count "$COUNT" >"$RUN/client-1-second.jsonl" || fail "the second submit failed"
CURRENT_REVISION=$(session_revision)
"$HERE/server.sh" stop --bin "$BIN" --dir "$SERVER_DIR" || fail "the server did not stop"
cp -R "$SERVER_DIR/state/store" "$RUN/store-current" || fail "cannot copy the current store"

# The old store goes back; the retained checkpoint stays.
rm -rf "$SERVER_DIR/state/store"
cp -R "$RUN/store-old" "$SERVER_DIR/state/store" || fail "cannot restore the old store"
if "$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" 2>"$RUN/refusal.err"; then
  fail "the server started on an old copy of the store"
fi
[ -f "$SERVER_DIR/last-exit" ] || fail "the server did not exit on its own"
EXIT_STATUS=$(cat "$SERVER_DIR/last-exit")
[ "$EXIT_STATUS" -ne 0 ] || fail "the server exited with status 0"
REASON=$(tail -n 1 "$SERVER_DIR/server.log")

# Control: the current store back, the same server starts.
rm -rf "$SERVER_DIR/state/store"
cp -R "$RUN/store-current" "$SERVER_DIR/state/store" || fail "cannot restore the current store"
"$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" || fail "the control start failed: the refusal was not about the old store"
AFTER=$(session_revision)
[ "$AFTER" = "$CURRENT_REVISION" ] || fail "after the control the revision is $AFTER, expected $CURRENT_REVISION"

verdict PASS "the old store (retained checkpoint $OLD_REVISION before $COUNT more operations) was refused with status $EXIT_STATUS: $REASON; the current store started again at revision $AFTER"
