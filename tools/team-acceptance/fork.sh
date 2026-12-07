#!/usr/bin/env bash
# Scenario 6: the server shows a client another history than the one it holds,
# and the client must stop without signing again.
#
# The server is the fork-lab build, started with VIVAC_FORK_LAB=lie. It shows
# every session a digest its store never had and reports the real checkpoint in
# each Outcome, so a client that signs for what it was shown meets another
# digest at its own revision. The store behind it is the honest one: it decides
# against its real history.
#
# What a pass proves: the lying server does show another digest than the one
# the store retained; the client signs exactly one request, stops on the first
# answer, says so on its standard error and exits with status 1, having
# admitted nothing; the server logs one fork refusal and no request bytes; the
# store still holds the checkpoint it started with; and the same state, served
# by the honest build, admits the same client's three requests.

SCENARIO=fork
. "$(dirname "$0")/lib.sh"
parse_options "$@"
[ -x "$BIN/vivac-server-fork-lab" ] || die "$BIN/vivac-server-fork-lab is not executable"
prepare "$SCENARIO"

SERVER_DIR="$RUN/server-a"
SERVERS="$SERVERS a"
LAB="$RUN/lab-bin"
mkdir "$LAB" || fail "cannot make $LAB"
ln -s "$BIN/vivac-server-fork-lab" "$LAB/vivac-server" || fail "cannot link the fork-lab server"

# The digest in a server's retained checkpoint: bytes 8 to 39, as hexadecimal.
retained_digest() { od -An -tx1 -j8 -N32 "$1/state/checkpoint" | tr -d ' \n'; }

"$HERE/server.sh" init --bin "$BIN" --dir "$SERVER_DIR" --fixture "$FIX/fixture-trust" >/dev/null || fail "init failed"
PIN=$(cat "$SERVER_DIR/pin")
HONEST=$(retained_digest "$SERVER_DIR")
[ "${#HONEST}" -eq 64 ] || fail "cannot read the retained digest"

VIVAC_FORK_LAB=lie "$HERE/server.sh" start --bin "$LAB" --dir "$SERVER_DIR" --listen "$LISTEN" || fail "the fork-lab server did not start"
grep -q '^fork-lab: ' "$SERVER_DIR/server.log" || fail "the fork-lab server did not say it lies"

# Control: it really shows another digest than the store holds.
SHOWN_LINE=$("$TOOL" session --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX") || fail "no session with the fork-lab server"
SHOWN=$(jget "$SHOWN_LINE" digest)
[ -n "$SHOWN" ] && [ "$SHOWN" != "$HONEST" ] || fail "the server showed the retained digest, so nothing was forged"
[ "$(jget "$SHOWN_LINE" revision)" = 0 ] || fail "the session did not open at revision 0"

# The client must stop: no admission, one signature, status 1.
if "$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count 3 --retry-secs 5 >"$RUN/client-fork.jsonl" 2>"$RUN/client-fork.err"; then
  fail "the client went on after the server showed another history"
fi
[ -n "$(last_event "$RUN/client-fork.jsonl" fork)" ] || fail "the client did not log the fork"
SUMMARY=$(last_event "$RUN/client-fork.jsonl" summary)
[ "$(jget "$SUMMARY" ok)" = false ] || fail "the client's summary says ok: $SUMMARY"
[ "$(jget "$SUMMARY" fork)" = true ] || fail "the client's summary does not say fork: $SUMMARY"
[ "$(jget "$SUMMARY" signed)" = 1 ] || fail "the client signed $(jget "$SUMMARY" signed) requests, not 1: $SUMMARY"
[ "$(jget "$SUMMARY" admitted)" = 0 ] || fail "the client was admitted something: $SUMMARY"
grep -q 'different history' "$RUN/client-fork.err" || fail "the client did not tell the person: $(cat "$RUN/client-fork.err")"

# The server counted one fork refusal and logged no request bytes.
[ "$(grep -c 'another history' "$SERVER_DIR/server.log")" -eq 1 ] || fail "the server did not log exactly one fork refusal"
if grep -q "$SHOWN" "$SERVER_DIR/server.log" || grep -q "$HONEST" "$SERVER_DIR/server.log"; then
  fail "the server log holds a digest"
fi

# The store holds what it started with.
"$HERE/server.sh" stop --bin "$LAB" --dir "$SERVER_DIR" || fail "the fork-lab server did not stop"
[ "$(retained_revision "$SERVER_DIR")" = 0 ] || fail "the retained revision moved"
[ "$(retained_digest "$SERVER_DIR")" = "$HONEST" ] || fail "the retained digest changed"

# Control: the same state, honestly served, admits the same client.
"$HERE/server.sh" start --bin "$BIN" --dir "$SERVER_DIR" --listen "$LISTEN" || fail "the honest restart failed"
HONEST_LINE=$("$TOOL" session --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX") || fail "no session with the honest server"
[ "$(jget "$HONEST_LINE" digest)" = "$HONEST" ] || fail "the honest server shows another digest than the store retained"
"$TOOL" submit --addr "$LOCAL_ADDR" --pin "$PIN" --device 1 --fixtures "$FIX" \
  --count 3 >"$RUN/client-honest.jsonl" || fail "the honest server did not admit the client's three requests"
AFTER=$(session_revision)
[ "$AFTER" = 3 ] || fail "after the control the revision is $AFTER, expected 3"

verdict PASS "the client signed one request for the digest the fork-lab server showed ($(printf "%.8s" "$SHOWN")...), met $(printf "%.8s" "$HONEST")... at revision 0, stopped without signing again and said so; the store kept its checkpoint, and served honestly it admitted 3 requests"
