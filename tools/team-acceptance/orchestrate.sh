#!/usr/bin/env bash
# Runs the acceptance scenarios from the operator's machine: the server and
# its scenario scripts on one host, the clients wherever each one is
# described, and every run directory collected back here.
#
#   orchestrate.sh --bin <dir> --server <ssh-target> --listen <addr> --out <dir>
#       [--ssh-opts "<ssh words>"] [--server-addr <addr>] [--server-work <dir>]
#       [--scenarios "<names>"] [--opts <scenario>="<scenario words>"]...
#       [--docker-network <name>] [--docker-prefix <prefix>] [--with-state] [--keep]
#       [--client <local | docker:<image> | [user@]host>
#           [--client-bin <dir>] [--client-ssh-opts "<ssh words>"]
#           [--client-host <host>] [--via "<tunnel command>"]]...
#
# See README.md for what every option means. Each --client-* option and --via
# belongs to the last --client before it. The first client plays the second
# writer (device 2), the second plays the watcher (device 3); a lone client
# plays both, and no client leaves everything on the server host.
#
# Nothing is installed on any host and no sudo is used. Everything this script
# starts or writes on a remote host lives in one directory it creates, and the
# processes it starts are stopped by pid at the end, whether the run passed or
# not.
#
# Exit status: 0 every scenario passed, 1 one did not, 2 wrong usage or a host
# that could not be set up.

set -u
# Words come from options; they must never be expanded as patterns.
set -f
# Git Bash on Windows would rewrite paths meant for a container or a remote host.
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'

HERE=$(cd "$(dirname "$0")" && pwd)
ALL_SCENARIOS="concurrent-clients kill-loop old-store-copy interceptor measurement"
SCENARIO_FILES="lib.sh server.sh relay.sh concurrent-clients.sh kill-loop.sh old-store-copy.sh interceptor.sh measurement.sh"
SSH_BASE="-o BatchMode=yes -o ConnectTimeout=10 -o LogLevel=ERROR"

say() { printf '%s\n' "$*" >&2; }
die() { say "error: $*"; exit 2; }

usage() {
  cat >&2 <<'USAGE'
usage: orchestrate.sh --bin <dir> --server <ssh-target> --listen <addr> --out <dir> [options]

  --bin <dir>                 vivac-server and vivac-team-acceptance built for the server host
  --server <ssh-target>       [user@]host that runs the server and the scenario scripts
  --listen <addr>             address the server binds there
  --out <dir>                 where the run directories are collected; made if absent
  --ssh-opts "<words>"        ssh options for the server host, split on spaces
  --server-addr <addr>        address clients use for the server, default --listen
  --server-work <dir>         working directory on the server host, default vivac-f2a-<id>
  --scenarios "<names>"       default: concurrent-clients kill-loop old-store-copy interceptor measurement
  --opts <name>="<words>"     options for one scenario, for example --opts kill-loop="--kills 5"
  --docker-network <name>     network for docker: clients
  --docker-prefix <prefix>    prefix for container names, default vivac-f2a-
  --with-state                collect the servers' state directories too (they hold TLS keys)
  --keep                      leave the working directory on the server host

  --client <where>            local, docker:<image>, or an ssh target; repeatable, at most two
    --client-bin <dir>        directory with vivac-team-acceptance for this client, default --bin
    --client-ssh-opts "<w>"   ssh options for this client
    --client-host <host>      the host this client uses for the server, default that of --server-addr
                              (127.0.0.1 with --via)
    --via "<command>"         tunnel started here and stopped at the end, for a client that cannot
                              reach the server: ssh -N -R <port>:<server>:<port> <client>
USAGE
}

BIN=""
SERVER=""
SERVER_OPTS=""
LISTEN=""
OUT=""
SERVER_ADDR=""
SERVER_WORK=""
SCENARIOS=$ALL_SCENARIOS
DOCKER_NETWORK=""
DOCKER_PREFIX="vivac-f2a-"
WITH_STATE=0
KEEP=0
NCLIENTS=0
SCENARIO_OPTS=""
C_SPEC=()
C_BIN=()
C_SSHOPTS=()
C_HOSTNAME=()
C_VIA=()

last_client() { [ "$NCLIENTS" -gt 0 ] || { usage; die "$1 comes after a --client"; }; echo $((NCLIENTS - 1)); }

while [ $# -gt 0 ]; do
  case "$1" in
    --with-state) WITH_STATE=1; shift; continue ;;
    --keep) KEEP=1; shift; continue ;;
    --help|-h) usage; exit 0 ;;
  esac
  [ $# -ge 2 ] || { usage; die "$1 needs a value"; }
  case "$1" in
    --bin) BIN=$2 ;;
    --server) SERVER=$2 ;;
    --ssh-opts) SERVER_OPTS=$2 ;;
    --listen) LISTEN=$2 ;;
    --out) OUT=$2 ;;
    --server-addr) SERVER_ADDR=$2 ;;
    --server-work) SERVER_WORK=$2 ;;
    --scenarios) SCENARIOS=$2 ;;
    --opts) SCENARIO_OPTS="$SCENARIO_OPTS|$2" ;;
    --docker-network) DOCKER_NETWORK=$2 ;;
    --docker-prefix) DOCKER_PREFIX=$2 ;;
    --client)
      [ "$NCLIENTS" -lt 2 ] || die "at most two clients: the second writer and the watcher"
      C_SPEC[$NCLIENTS]=$2
      C_BIN[$NCLIENTS]=""
      C_SSHOPTS[$NCLIENTS]=""
      C_HOSTNAME[$NCLIENTS]=""
      C_VIA[$NCLIENTS]=""
      NCLIENTS=$((NCLIENTS + 1))
      ;;
    --client-bin) C_BIN[$(last_client "$1")]=$2 ;;
    --client-ssh-opts) C_SSHOPTS[$(last_client "$1")]=$2 ;;
    --client-host) C_HOSTNAME[$(last_client "$1")]=$2 ;;
    --via) C_VIA[$(last_client "$1")]=$2 ;;
    *) usage; die "unknown option $1" ;;
  esac
  shift 2
done

[ -n "$BIN" ] && [ -n "$SERVER" ] && [ -n "$LISTEN" ] && [ -n "$OUT" ] || { usage; die "--bin, --server, --listen and --out are required"; }
for name in vivac-server vivac-team-acceptance; do
  [ -f "$BIN/$name" ] || die "$BIN/$name is missing"
done
BIN=$(cd "$BIN" && pwd)
[ -n "$SERVER_ADDR" ] || SERVER_ADDR=$LISTEN
case "$SERVER_ADDR" in
  0.0.0.0:*) die "--listen is 0.0.0.0, so clients need --server-addr with the address they can reach" ;;
esac
for name in $SCENARIOS; do
  case " $ALL_SCENARIOS " in *" $name "*) ;; *) die "unknown scenario $name" ;; esac
done
command -v ssh >/dev/null 2>&1 || die "ssh is not installed here"
command -v tar >/dev/null 2>&1 || die "tar is not installed here"
mkdir -p "$OUT" || die "cannot create $OUT"
OUT=$(cd "$OUT" && pwd)
STATE_DIR="$OUT/.driver"
mkdir -p "$STATE_DIR"
PIDFILE="$STATE_DIR/pids"
: >"$PIDFILE"
RUNID="$(date +%s)-$$"

# Pids of every local process this run starts, killed at the end.
track() { echo "$1" >>"$PIDFILE"; }

server_ssh() { ssh $SSH_BASE $SERVER_OPTS "$SERVER" "$@"; }
# The same without reading standard input, for commands that only wait.
server_wait() { ssh -n $SSH_BASE $SERVER_OPTS "$SERVER" "$@"; }
client_ssh() { index=$1; shift; ssh $SSH_BASE ${C_SSHOPTS[$index]} "${C_SPEC[$index]}" "$@"; }

WORKDIR=""
SERVER_MADE=0
DOCKER_MADE=""
SSH_CLIENT_DIRS=""

cleanup() {
  status=$?
  trap - EXIT INT TERM HUP
  set +e
  while read -r pid; do
    kill "$pid" 2>/dev/null
  done <"$PIDFILE"
  sleep 1
  while read -r pid; do
    kill -9 "$pid" 2>/dev/null
  done <"$PIDFILE"
  if [ "$SERVER_MADE" -eq 1 ]; then
    remove=":"
    [ "$KEEP" -eq 1 ] || remove="rm -rf $WORKDIR"
    server_ssh "
      if [ -f $WORKDIR/run.pid ]; then
        pid=\$(cat $WORKDIR/run.pid)
        pkill -TERM -P \$pid 2>/dev/null
        kill -TERM \$pid 2>/dev/null
        sleep 1
        pkill -KILL -P \$pid 2>/dev/null
        kill -KILL \$pid 2>/dev/null
      fi
      for file in $WORKDIR/runs/*/server-*/pid; do
        [ -f \$file ] && kill -KILL \$(cat \$file) 2>/dev/null
      done
      $remove" >/dev/null 2>&1
  fi
  for entry in $SSH_CLIENT_DIRS; do
    index=${entry%%=*}
    dir=${entry#*=}
    client_ssh "$index" "
      for file in $dir/pids/*; do
        [ -f \$file ] && kill -KILL \$(cat \$file) 2>/dev/null
      done
      rm -rf $dir" >/dev/null 2>&1
  done
  for name in $DOCKER_MADE; do
    docker rm -f "$name" >/dev/null 2>&1
  done
  rm -f "$PIDFILE"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

# Copies files from a local directory into a remote one, keeping modes. The
# receiving command is whatever follows. Windows tar does not know that an
# ELF file is executable, so the caller checks the bit afterwards.
send() {
  from=$1
  files=$2
  shift 2
  (
    set -o pipefail
    tar -C "$from" -cf - $files | "$@"
  )
}

# Fails the setup of a host that is missing a program the scenarios need.
require_remote() {
  label=$1
  shift
  for tool in "$@"; do
    :
  done
  say "checking $label"
}

# ---- the server host ---------------------------------------------------

setup_server() {
  server_ssh "command -v bash >/dev/null && command -v tar >/dev/null && command -v awk >/dev/null && command -v od >/dev/null && command -v nohup >/dev/null" \
    || die "the server host needs bash, tar, awk, od and nohup"
  base=${SERVER_WORK:-vivac-f2a-$RUNID}
  WORKDIR=$(server_ssh "mkdir -p \"\$(dirname $base)\" && mkdir $base && cd $base && pwd") \
    || die "cannot create $base on the server host (it must not exist yet)"
  SERVER_MADE=1
  server_ssh "mkdir $WORKDIR/bin $WORKDIR/scripts $WORKDIR/spool $WORKDIR/runs" || die "cannot prepare $WORKDIR"
  send "$BIN" "vivac-server vivac-team-acceptance" server_ssh "tar -C $WORKDIR/bin -xf -" || die "cannot copy the binaries"
  send "$HERE" "$SCENARIO_FILES" server_ssh "tar -C $WORKDIR/scripts -xf -" || die "cannot copy the scripts"
  fixed=$(server_ssh "for file in $WORKDIR/bin/vivac-server $WORKDIR/bin/vivac-team-acceptance $WORKDIR/scripts/*.sh; do [ -x \$file ] || { chmod u+x \$file; echo \$file; }; done")
  [ -z "$fixed" ] || say "restored the executable bit that the archive lost: $(echo $fixed)"
}

# ---- the clients -------------------------------------------------------

C_KIND=()
C_TOOL=()
C_FIX=()
C_WORK=()
C_NAME=()
C_HOST=()

find_local_tool() {
  if [ -f "$1/vivac-team-acceptance.exe" ]; then
    echo "$1/vivac-team-acceptance.exe"
  else
    echo "$1/vivac-team-acceptance"
  fi
}

setup_client() {
  index=$1
  spec=${C_SPEC[$index]}
  cbin=${C_BIN[$index]:-$BIN}
  [ -d "$cbin" ] || die "client $((index + 1)): $cbin is not a directory"
  cbin=$(cd "$cbin" && pwd)
  mkdir -p "$OUT/clients/c$((index + 1))"
  case "$spec" in
    local)
      C_KIND[$index]=local
      C_WORK[$index]="$OUT/clients/c$((index + 1))/work"
      mkdir -p "${C_WORK[$index]}/pids"
      C_TOOL[$index]=$(find_local_tool "$cbin")
      [ -f "${C_TOOL[$index]}" ] || die "client $((index + 1)): no vivac-team-acceptance in $cbin"
      C_FIX[$index]="${C_WORK[$index]}/fixtures"
      "${C_TOOL[$index]}" fixture --out "${C_FIX[$index]}" >/dev/null || die "client $((index + 1)): cannot write its fixtures"
      ;;
    docker:*)
      image=${spec#docker:}
      [ -f "$cbin/vivac-team-acceptance" ] || die "client $((index + 1)): no vivac-team-acceptance in $cbin"
      C_KIND[$index]=docker
      C_NAME[$index]="$DOCKER_PREFIX$RUNID-c$((index + 1))"
      network=""
      [ -z "$DOCKER_NETWORK" ] || network="--network $DOCKER_NETWORK"
      docker run -d --name "${C_NAME[$index]}" $network "$image" sleep 86400 >/dev/null || die "client $((index + 1)): cannot start $image"
      DOCKER_MADE="$DOCKER_MADE ${C_NAME[$index]}"
      C_WORK[$index]=/vivac
      C_TOOL[$index]=/vivac/bin/vivac-team-acceptance
      C_FIX[$index]=/vivac/fixtures
      docker exec "${C_NAME[$index]}" mkdir -p /vivac/bin || die "client $((index + 1)): the container has no mkdir"
      send "$cbin" "vivac-team-acceptance" docker exec -i "${C_NAME[$index]}" tar -C /vivac/bin -xf - || die "client $((index + 1)): cannot copy the tool"
      docker exec "${C_NAME[$index]}" chmod u+x /vivac/bin/vivac-team-acceptance
      docker exec "${C_NAME[$index]}" "${C_TOOL[$index]}" fixture --out "${C_FIX[$index]}" >/dev/null || die "client $((index + 1)): cannot write its fixtures"
      ;;
    *)
      [ -f "$cbin/vivac-team-acceptance" ] || die "client $((index + 1)): no vivac-team-acceptance in $cbin"
      C_KIND[$index]=ssh
      work=$(client_ssh "$index" "mkdir vivac-f2a-$RUNID-c$((index + 1)) && cd vivac-f2a-$RUNID-c$((index + 1)) && pwd") \
        || die "client $((index + 1)): cannot create a directory on $spec"
      C_WORK[$index]=$work
      SSH_CLIENT_DIRS="$SSH_CLIENT_DIRS $index=$work"
      client_ssh "$index" "mkdir $work/bin $work/pids" || die "client $((index + 1)): cannot prepare $work"
      C_TOOL[$index]=$work/bin/vivac-team-acceptance
      C_FIX[$index]=$work/fixtures
      send "$cbin" "vivac-team-acceptance" client_ssh "$index" "tar -C $work/bin -xf -" || die "client $((index + 1)): cannot copy the tool"
      client_ssh "$index" "[ -x ${C_TOOL[$index]} ] || chmod u+x ${C_TOOL[$index]}" || die "client $((index + 1)): cannot make the tool executable"
      client_ssh "$index" "${C_TOOL[$index]} fixture --out ${C_FIX[$index]}" >/dev/null || die "client $((index + 1)): cannot write its fixtures"
      ;;
  esac
  if [ -n "${C_VIA[$index]}" ]; then
    C_HOST[$index]=${C_HOSTNAME[$index]:-127.0.0.1}
    ${C_VIA[$index]} >"$OUT/clients/c$((index + 1))/via.log" 2>&1 &
    tunnel=$!
    track "$tunnel"
    sleep 3
    kill -0 "$tunnel" 2>/dev/null || die "client $((index + 1)): the tunnel ended at once: $(cat "$OUT/clients/c$((index + 1))/via.log")"
  else
    C_HOST[$index]=${C_HOSTNAME[$index]:-${SERVER_ADDR%:*}}
  fi
}

# ---- serving one client to the server's relay --------------------------

# The request words with the server address and the fixtures of this client.
rewrite() {
  index=$1
  shift
  result=""
  before=""
  for word in $1; do
    original=$word
    case "$before" in
      --addr) word="${C_HOST[$index]}:${word##*:}" ;;
      --fixtures) word=${C_FIX[$index]} ;;
    esac
    result="$result $word"
    before=$original
  done
  echo "$result"
}

# Starts the tool on a client in the background, standard output to a file.
start_client() {
  index=$1
  tag=$2
  args=$3
  output=$4
  errors=$5
  case "${C_KIND[$index]}" in
    local)
      ( exec "${C_TOOL[$index]}" $args ) >"$output" 2>>"$errors" &
      ;;
    docker)
      ( exec docker exec "${C_NAME[$index]}" "${C_TOOL[$index]}" $args ) >"$output" 2>>"$errors" &
      ;;
    ssh)
      ( exec ssh $SSH_BASE ${C_SSHOPTS[$index]} "${C_SPEC[$index]}" "echo \$\$ >${C_WORK[$index]}/pids/$tag; exec ${C_TOOL[$index]} $args" ) >"$output" 2>>"$errors" &
      ;;
  esac
  STARTED=$!
}

# Answers the relay's requests for one role until the scenario's spool is gone.
serve() {
  scenario=$1
  role=$2
  index=$3
  spool=$WORKDIR/spool/$scenario
  mine="$STATE_DIR/$scenario-$role"
  mkdir -p "$mine"
  number=0
  while :; do
    number=$((number + 1))
    request=$spool/request-$role-$number
    server_wait "while [ ! -f $request ]; do [ -d $spool ] || exit 3; sleep 0.1; done; cat $request" >"$mine/request-$number" 2>/dev/null &
    waiter=$!
    track "$waiter"
    wait "$waiter" || return 0
    args=$(rewrite "$index" "$(cat "$mine/request-$number")")
    answer=$spool/answer-$role-$number
    output="$mine/output-$number"
    : >"$output"
    start_client "$index" "$scenario-$role-$number" "$args" "$output" "$OUT/clients/c$((index + 1))/$scenario-$role.err"
    running=$STARTED
    track "$running"
    sent=0
    while kill -0 "$running" 2>/dev/null; do
      sent=$(push "$output" "$answer" "$sent")
      sleep 0.5
    done
    wait "$running"
    printf '#rc %s\n' "$?" >>"$output"
    sent=$(push "$output" "$answer" "$sent")
  done
}

# Appends the complete lines of a file past the first $3 to a file on the
# server host, and prints how many lines have been sent.
push() {
  total=$(wc -l <"$1")
  total=$((total + 0))
  if [ "$total" -gt "$3" ]; then
    tail -n +$(($3 + 1)) "$1" | head -n $((total - $3)) | server_ssh "cat >>$2" || { echo "$3"; return; }
  fi
  echo "$total"
}

# ---- one scenario ------------------------------------------------------

opts_for() {
  rest=$SCENARIO_OPTS
  found=""
  while [ -n "$rest" ]; do
    rest=${rest#|}
    [ -n "$rest" ] || break
    entry=${rest%%|*}
    case "$rest" in *"|"*) rest=${rest#*|} ;; *) rest="" ;; esac
    case "$entry" in "$1="*) found="$found ${entry#*=}" ;; esac
  done
  echo "$found"
}

run_scenario() {
  scenario=$1
  mkdir -p "$STATE_DIR"
  server_ssh "mkdir $WORKDIR/spool/$scenario" || { say "cannot make the spool for $scenario"; return 1; }
  roles=""
  server_loops=""
  if [ "$NCLIENTS" -ge 1 ]; then
    watcher=0
    [ "$NCLIENTS" -lt 2 ] || watcher=1
    relay="bash $WORKDIR/scripts/relay.sh $WORKDIR/spool/$scenario"
    roles="--remote-client \"$relay remote\" --remote-fixtures ${C_FIX[0]} --watch-client \"$relay watch\" --watch-fixtures ${C_FIX[$watcher]}"
    serve "$scenario" remote 0 &
    server_loops="$!"
    track "$!"
    serve "$scenario" watch "$watcher" &
    server_loops="$server_loops $!"
    track "$!"
  fi
  extra=$(opts_for "$scenario")
  say "running $scenario"
  log="$STATE_DIR/$scenario.log"
  # shellcheck disable=SC2086
  server_ssh "cd $WORKDIR && echo \$\$ >$WORKDIR/run.pid && exec bash scripts/$scenario.sh --bin $WORKDIR/bin --work $WORKDIR/runs --listen $LISTEN --addr $SERVER_ADDR $(roles_words) $extra" >"$log" 2>&1 &
  runner=$!
  track "$runner"
  wait "$runner"
  scenario_status=$?
  server_ssh "rm -rf $WORKDIR/spool/$scenario" >/dev/null 2>&1
  for pid in $server_loops; do
    kill "$pid" 2>/dev/null
  done
  mkdir -p "$OUT/$scenario"
  exclude="--exclude=*/state"
  [ "$WITH_STATE" -eq 0 ] || exclude=""
  (
    set -o pipefail
    server_ssh "tar -C $WORKDIR/runs $exclude -cf - $scenario" | tar -C "$OUT" -xf -
  ) 2>/dev/null || say "nothing to collect for $scenario"
  cp "$log" "$OUT/$scenario/driver.log" 2>/dev/null
  if [ -f "$OUT/$scenario/verdict" ]; then
    cat "$OUT/$scenario/verdict"
  else
    echo "FAIL $scenario: the script ended with status $scenario_status and no verdict"
  fi
  [ "$scenario_status" -eq 0 ]
}

# The relay options as separate words, quotes included, for the remote shell.
roles_words() { printf '%s' "$roles"; }

# ---- main --------------------------------------------------------------

setup_server
index=0
while [ "$index" -lt "$NCLIENTS" ]; do
  setup_client "$index"
  index=$((index + 1))
done

failed=0
results=""
for scenario in $SCENARIOS; do
  if run_scenario "$scenario"; then
    :
  else
    failed=1
  fi
  results="$results
$(head -n 1 "$OUT/$scenario/verdict" 2>/dev/null || echo "FAIL $scenario: no verdict")"
done
say "collected into $OUT"
printf '%s\n' "$results" | sed '/^$/d'
exit "$failed"
