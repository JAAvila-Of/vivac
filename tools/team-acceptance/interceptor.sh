#!/usr/bin/env bash
# Scenario 4: a second server with another identity stands where the first
# one should be, and a client pinned to the first server must refuse it.
#
# Server A and server B are made from the same fixture trust, so B would
# accept A's devices if the client let the session through. They differ only
# in their TLS keys, which is all an interceptor lacks. B listens on the port
# after A's.
#
# What a pass proves: the client with A's pin connects to A, connects to B
# with B's own pin (so B is reachable and serves), and against B with A's pin
# it ends the handshake as untrusted, before it sends any frame. That last
# check runs from this host and, with --remote-client, from there too.

SCENARIO=interceptor
. "$(dirname "$0")/lib.sh"
parse_options "$@"
prepare "$SCENARIO"

LISTEN_B=$(shift_port "$LISTEN" 1)
LOCAL_B=$(shift_port "$LOCAL_ADDR" 1)
ADDR_B=$(shift_port "$ADDR" 1)

new_server a "$LISTEN" || fail "server A did not start"
new_server b "$LISTEN_B" || fail "server B did not start"
PIN_A=$(server_pin a)
PIN_B=$(server_pin b)
[ "$PIN_A" != "$PIN_B" ] || fail "the two servers have the same pin"

"$TOOL" session --addr "$LOCAL_ADDR" --pin "$PIN_A" --device 1 --fixtures "$FIX" \
  >"$RUN/control-a.jsonl" || fail "control: the client cannot reach server A with its pin"
"$TOOL" session --addr "$LOCAL_B" --pin "$PIN_B" --device 1 --fixtures "$FIX" \
  >"$RUN/control-b.jsonl" || fail "control: the client cannot reach server B with its pin"

"$TOOL" expect-refused --addr "$LOCAL_B" --pin "$PIN_A" >"$RUN/refused-local.jsonl" \
  || fail "the client did not refuse server B: $(cat "$RUN/refused-local.jsonl")"

if [ -n "$REMOTE_CLIENT" ]; then
  $REMOTE_CMD expect-refused --addr "$ADDR_B" --pin "$PIN_A" >"$RUN/refused-remote.jsonl" \
    || fail "the remote client did not refuse server B: $(cat "$RUN/refused-remote.jsonl")"
fi

# The reverse: the pin of B against A is refused as well.
"$TOOL" expect-refused --addr "$LOCAL_ADDR" --pin "$PIN_B" >"$RUN/refused-reverse.jsonl" \
  || fail "the client did not refuse server A with B's pin"

verdict PASS "pinned to A ($PIN_A), the client refused B at $LOCAL_B as untrusted and A refused with B's pin; both servers served their own pin"
