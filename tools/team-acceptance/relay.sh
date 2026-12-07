#!/usr/bin/env bash
# Stands in for a client the server host cannot reach. A scenario runs it as
# its --remote-client or --watch-client command; orchestrate.sh, on the
# operator machine, runs the real client and feeds this script its output.
#
#   relay.sh <spool-dir> <role> <tool arguments...>
#
# The request is written as one file in the spool directory. The answer comes
# back as lines appended to another file, the last of which is `#rc <status>`
# (a line no client prints, since each of theirs is a JSON object). This
# script prints the lines as they arrive and exits with that status, so to the
# scenario it behaves like the client itself.
#
# Run directly on the server it does nothing useful: it needs the driver that
# serves the other end of the spool.

set -u
set -f

[ $# -ge 3 ] || { echo "usage: relay.sh <spool-dir> <role> <tool arguments...>" >&2; exit 2; }
SPOOL=$1
ROLE=$2
shift 2

# Seconds to wait for the answer before giving up.
PATIENCE=${RELAY_PATIENCE:-7200}

# A request number no other call of this role has taken.
number=1
until mkdir "$SPOOL/claim-$ROLE-$number" 2>/dev/null; do
  [ -d "$SPOOL" ] || { echo "the spool directory is gone" >&2; exit 1; }
  number=$((number + 1))
done

printf '%s\n' "$*" >"$SPOOL/request-$ROLE-$number.tmp"
mv "$SPOOL/request-$ROLE-$number.tmp" "$SPOOL/request-$ROLE-$number"

ANSWER="$SPOOL/answer-$ROLE-$number"
shown=0
ticks=0
while :; do
  if [ -f "$ANSWER" ]; then
    total=$(wc -l <"$ANSWER")
    if [ "$total" -gt "$shown" ]; then
      sed -n "$((shown + 1)),${total}p" "$ANSWER" | grep -v '^#rc ' || true
      shown=$total
    fi
    status=$(sed -n "1,${shown}s/^#rc //p" "$ANSWER")
    [ -z "$status" ] || exit "$status"
  fi
  [ -d "$SPOOL" ] || { echo "the spool directory is gone" >&2; exit 1; }
  ticks=$((ticks + 1))
  [ "$ticks" -le $((PATIENCE * 10)) ] || { echo "no answer within $PATIENCE seconds" >&2; exit 124; }
  sleep 0.1
done
