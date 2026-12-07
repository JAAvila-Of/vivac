#!/usr/bin/env bash
# Runs one vivac-server in a working directory, as an ordinary foreground
# process that this script starts in the background and tracks by pid file.
# No service manager, no sudo, nothing outside --dir.
#
#   server.sh init    --bin <dir> --dir <dir> --fixture <file>
#   server.sh start   --bin <dir> --dir <dir> --listen <addr>
#   server.sh stop    --bin <dir> --dir <dir>      SIGTERM, the clean way
#   server.sh kill    --bin <dir> --dir <dir>      SIGKILL, no goodbye
#   server.sh restart --bin <dir> --dir <dir> --listen <addr>
#   server.sh status  --bin <dir> --dir <dir>
#
# Under --dir: state/ (identity and store, on the filesystem --dir is on),
# pin (the server's pin), pid, last-exit, server.log (appended, never cut).
#
# Exit status: 0 done, 1 the server did not do what was asked, 2 wrong usage.

set -u

say() { printf '%s\n' "$*" >&2; }
die() { say "error: $*"; exit 2; }

[ $# -ge 1 ] || die "missing command"
COMMAND=$1
shift
BIN=""
DIR=""
LISTEN=""
FIXTURE=""
while [ $# -gt 0 ]; do
  [ $# -ge 2 ] || die "$1 needs a value"
  case "$1" in
    --bin) BIN=$2 ;;
    --dir) DIR=$2 ;;
    --listen) LISTEN=$2 ;;
    --fixture) FIXTURE=$2 ;;
    *) die "unknown option $1" ;;
  esac
  shift 2
done
[ -n "$BIN" ] && [ -n "$DIR" ] || die "--bin and --dir are required"
STATE="$DIR/state"
PIDFILE="$DIR/pid"
LOG="$DIR/server.log"
# Seconds to wait for the server to listen or to go away.
PATIENCE=20

# A process that died but was never reaped still answers `kill -0`; a
# container whose first process does not reap leaves them behind. A killed
# multithreaded server can also show as a zombie while a thread still holds
# its sockets, so a zombie counts as gone only when no thread of it is left.
running() {
  [ -f "$PIDFILE" ] || return 1
  pid=$(cat "$PIDFILE")
  kill -0 "$pid" 2>/dev/null || return 1
  case $(ps -o stat= -p "$pid" 2>/dev/null) in
    Z*)
      if [ -d "/proc/$pid/task" ]         && cat /proc/"$pid"/task/*/status 2>/dev/null | grep '^State:' | grep -qv 'State:[[:space:]]*Z'; then
        return 0
      fi
      return 1
      ;;
  esac
  return 0
}

listening_count() {
  if [ -f "$LOG" ]; then
    grep -c '^listening on ' "$LOG" || true
  else
    echo 0
  fi
}

# Waits until the process in the pid file is gone.
gone() {
  waited=0
  while running; do
    [ "$waited" -lt $((PATIENCE * 10)) ] || return 1
    sleep 0.1
    waited=$((waited + 1))
  done
  rm -f "$PIDFILE"
}

init() {
  [ -n "$FIXTURE" ] || die "init needs --fixture"
  mkdir -p "$DIR" || die "cannot create $DIR"
  "$BIN/vivac-server" init --state "$STATE" --fixture-trust "$FIXTURE" >"$DIR/pin" || {
    say "init failed"
    exit 1
  }
}

start() {
  [ -n "$LISTEN" ] || die "start needs --listen"
  if running; then
    say "the server in $DIR is already running"
    exit 1
  fi
  before=$(listening_count)
  nohup "$BIN/vivac-server" run --state "$STATE" --listen "$LISTEN" </dev/null >>"$LOG" 2>&1 &
  pid=$!
  echo "$pid" >"$PIDFILE"
  waited=0
  while [ "$waited" -lt $((PATIENCE * 10)) ]; do
    if [ "$(listening_count)" -gt "$before" ]; then
      return 0
    fi
    if ! kill -0 "$pid" 2>/dev/null; then
      wait "$pid"
      echo "$?" >"$DIR/last-exit"
      rm -f "$PIDFILE"
      say "the server exited with status $(cat "$DIR/last-exit") before it listened"
      exit 1
    fi
    sleep 0.1
    waited=$((waited + 1))
  done
  kill -9 "$pid" 2>/dev/null
  rm -f "$PIDFILE"
  say "the server did not listen within $PATIENCE seconds"
  exit 1
}

stop() {
  running || { rm -f "$PIDFILE"; return 0; }
  kill -TERM "$(cat "$PIDFILE")"
  gone || { say "the server did not stop within $PATIENCE seconds"; exit 1; }
}

kill9() {
  running || { rm -f "$PIDFILE"; return 0; }
  kill -9 "$(cat "$PIDFILE")"
  gone || { say "the server did not die"; exit 1; }
}

case "$COMMAND" in
  init) init ;;
  start) start ;;
  stop) stop ;;
  kill) kill9 ;;
  restart) stop; start ;;
  status) running && echo running || { echo stopped; exit 1; } ;;
  *) die "unknown command $COMMAND" ;;
esac
