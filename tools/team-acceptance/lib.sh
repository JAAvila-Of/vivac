# Shared by the scenario scripts. Source it from a script, never run it.
#
# A scenario runs on the host that holds the server's state. Clients run
# either from the same binary directory on that host or through a command the
# caller gives, so the same script serves a server machine and a local
# container. Nothing here uses sudo, installs a service or writes outside the
# working directory.

set -u
# Command words come from options; they must never be expanded as patterns.
set -f

HERE=$(cd "$(dirname "$0")" && pwd)

BIN=""
WORK=""
LISTEN="127.0.0.1:7443"
LOCAL_ADDR=""
ADDR=""
REMOTE_CLIENT=""
REMOTE_FIXTURES=""
WATCH_CLIENT=""
WATCH_FIXTURES=""
COUNT=""
PAUSE_MS=""
KILLS=""
DELAY_MIN=""
DELAY_MAX=""
SEED=""
WATCH_SECS=""
MAX_CONFLICT_RUN=""

say() { printf '%s\n' "$*" >&2; }
die() { say "error: $*"; exit 2; }

usage_common() {
  cat >&2 <<'USAGE'
common options:
  --bin <dir>               directory with vivac-server and vivac-team-acceptance
  --work <dir>              working directory; the run directory is made inside it
  --listen <addr>           address the server binds, default 127.0.0.1:7443
  --local-addr <addr>       address clients on the server host use, default derived
  --addr <addr>             address remote clients use, default the local one
  --remote-client <cmd>     command that runs the tool on another host or container
  --remote-fixtures <dir>   fixture directory as that command sees it
  --watch-client <cmd>      the same, for the watching client (default: remote)
  --watch-fixtures <dir>    the same, for the watching client (default: remote)
scenario options: --count, --pause-ms, --kills, --delay-min, --delay-max,
  --seed, --watch-secs, --max-conflict-run
USAGE
}

parse_options() {
  while [ $# -gt 0 ]; do
    if [ $# -lt 2 ]; then
      usage_common
      die "$1 needs a value"
    fi
    case "$1" in
      --bin) BIN=$2 ;;
      --work) WORK=$2 ;;
      --listen) LISTEN=$2 ;;
      --local-addr) LOCAL_ADDR=$2 ;;
      --addr) ADDR=$2 ;;
      --remote-client) REMOTE_CLIENT=$2 ;;
      --remote-fixtures) REMOTE_FIXTURES=$2 ;;
      --watch-client) WATCH_CLIENT=$2 ;;
      --watch-fixtures) WATCH_FIXTURES=$2 ;;
      --count) COUNT=$2 ;;
      --pause-ms) PAUSE_MS=$2 ;;
      --kills) KILLS=$2 ;;
      --delay-min) DELAY_MIN=$2 ;;
      --delay-max) DELAY_MAX=$2 ;;
      --seed) SEED=$2 ;;
      --watch-secs) WATCH_SECS=$2 ;;
      --max-conflict-run) MAX_CONFLICT_RUN=$2 ;;
      *) usage_common; die "unknown option $1" ;;
    esac
    shift 2
  done
  [ -n "$BIN" ] || { usage_common; die "--bin is required"; }
  [ -n "$WORK" ] || { usage_common; die "--work is required"; }
  [ -x "$BIN/vivac-server" ] || die "$BIN/vivac-server is not executable"
  [ -x "$BIN/vivac-team-acceptance" ] || die "$BIN/vivac-team-acceptance is not executable"
  BIN=$(cd "$BIN" && pwd)
  if [ -z "$LOCAL_ADDR" ]; then
    case "$LISTEN" in
      0.0.0.0:*) LOCAL_ADDR="127.0.0.1:${LISTEN#0.0.0.0:}" ;;
      *) LOCAL_ADDR=$LISTEN ;;
    esac
  fi
  [ -n "$ADDR" ] || ADDR=$LOCAL_ADDR
  TOOL="$BIN/vivac-team-acceptance"
  REMOTE_CMD=${REMOTE_CLIENT:-}
  [ -n "$REMOTE_CMD" ] || REMOTE_CMD=$TOOL
  [ -n "$WATCH_CLIENT" ] || WATCH_CLIENT=$REMOTE_CLIENT
  [ -n "$WATCH_FIXTURES" ] || WATCH_FIXTURES=$REMOTE_FIXTURES
  WATCH_CMD=${WATCH_CLIENT:-}
  [ -n "$WATCH_CMD" ] || WATCH_CMD=$REMOTE_CMD
  if [ -n "$REMOTE_CLIENT" ] && [ -z "$REMOTE_FIXTURES" ]; then
    die "--remote-client needs --remote-fixtures"
  fi
  if [ -n "$WATCH_CLIENT" ] && [ -z "$WATCH_FIXTURES" ]; then
    die "--watch-client needs --watch-fixtures"
  fi
}

# The host part and the port of host:port, and the address with its port moved.
host_of() { printf '%s\n' "${1%:*}"; }
port_of() { printf '%s\n' "${1##*:}"; }
shift_port() { printf '%s:%s\n' "$(host_of "$1")" "$(($(port_of "$1") + $2))"; }

# Makes the run directory and the fixtures every client of this run reads.
# The run directory must not exist: a run never reuses another run's files.
prepare() {
  SCENARIO=$1
  mkdir -p "$WORK" || die "cannot create $WORK"
  RUN="$WORK/$SCENARIO"
  mkdir "$RUN" || die "$RUN exists; a run needs a directory of its own"
  FIX="$RUN/fixtures"
  "$BIN/vivac-team-acceptance" fixture --out "$FIX" >"$RUN/fixture.jsonl" || die "cannot write the fixtures"
  PIDS=""
  SERVERS=""
  trap cleanup EXIT
}

cleanup() {
  for pid in $PIDS; do
    kill "$pid" 2>/dev/null
  done
  for name in $SERVERS; do
    "$HERE/server.sh" kill --bin "$BIN" --dir "$RUN/server-$name" >/dev/null 2>&1
  done
}

# Starts a background job and remembers its process for the cleanup.
remember() { PIDS="$PIDS $1"; }

# Commands that run the tool. Remote ones are a caller's command line, split
# on spaces and run in the background as a single process so that a signal
# reaches it, which a shell function would not do.
# A fresh server of this run: its own state, the fixtures' trust, started.
new_server() {
  name=$1
  listen=$2
  dir="$RUN/server-$name"
  SERVERS="$SERVERS $name"
  "$HERE/server.sh" init --bin "$BIN" --dir "$dir" --fixture "$FIX/fixture-trust" >/dev/null || return 1
  "$HERE/server.sh" start --bin "$BIN" --dir "$dir" --listen "$listen" || return 1
}

server_pin() { cat "$RUN/server-$1/pin"; }

# The last line of a JSON lines file that has the given event, and one value of a line.
last_event() { grep "\"event\":\"$2\"" "$1" 2>/dev/null | tail -n 1; }
jget() { printf '%s\n' "$1" | sed -n "s/.*\"$2\":\"\{0,1\}\([^\",}]*\).*/\1/p"; }

# The revision in a server's retained checkpoint: its first eight bytes, big-endian.
retained_revision() {
  set -- $(od -An -tu1 -N8 "$1/state/checkpoint")
  echo $(( (((((($1 * 256 + $2) * 256 + $3) * 256 + $4) * 256 + $5) * 256 + $6) * 256 + $7) * 256 + $8 ))
}

# The revision a session on the local address reports.
session_revision() {
  "$TOOL" session --addr "$LOCAL_ADDR" --pin "$(server_pin a)" --device 1 --fixtures "$FIX" | {
    read -r line
    jget "$line" revision
  }
}

# Writes the one-line verdict into the run directory and prints it.
verdict() {
  line="$1 $SCENARIO: $2"
  printf '%s\n' "$line" >"$RUN/verdict"
  printf '%s\n' "$line"
  [ "$1" = PASS ]
}

fail() {
  verdict FAIL "$1"
  exit 1
}
