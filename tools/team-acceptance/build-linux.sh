#!/usr/bin/env bash
# Builds the three Linux binaries the acceptance runs need, statically linked
# for x86_64-unknown-linux-musl, inside a rust:1.89 container:
#
#   vivac-server              with the fixture-trust feature
#   vivac-team-acceptance
#   vivac-server-fork-lab     the same server, also with the fork-lab feature,
#                             which can show sessions a digest it does not hold
#                             (only the fork scenario starts it)
#
#   build-linux.sh <out-dir> [<repository-dir>]
#
# The repository is mounted read-only and the build happens in the
# container's own filesystem, so nothing is written but <out-dir>. The musl
# target and musl-tools are installed inside the container only.
#
# The server binaries this makes can create state from a published fixture,
# which a release never does, and one of them can lie on request. Never
# deploy either as a service.

set -eu

# Git Bash on Windows would rewrite the container paths below.
export MSYS_NO_PATHCONV=1

HERE=$(cd "$(dirname "$0")" && pwd)
[ $# -ge 1 ] && [ $# -le 2 ] || { echo "usage: build-linux.sh <out-dir> [<repository-dir>]" >&2; exit 2; }
mkdir -p "$1"
OUT=$(cd "$1" && pwd)
REPO=$(cd "${2:-$HERE/../..}" && pwd)

# Docker on Windows wants drive-letter paths for bind mounts.
if command -v cygpath >/dev/null 2>&1; then
  OUT=$(cygpath -m "$OUT")
  REPO=$(cygpath -m "$REPO")
fi

TARGET=x86_64-unknown-linux-musl
OWNER="$(id -u):$(id -g)"

docker run --rm \
  -v "$REPO:/src:ro" \
  -v "$OUT:/out" \
  -w /src \
  -e CARGO_TARGET_DIR=/build \
  -e CARGO_TERM_COLOR=never \
  -e TARGET="$TARGET" \
  -e OWNER="$OWNER" \
  rust:1.89 sh -eu -c '
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends musl-tools >/dev/null
    rustup target add "$TARGET"
    cargo build --release --locked --target "$TARGET" \
      -p vivac-server -p vivac-team-acceptance \
      --features vivac-server/fixture-trust
    for name in vivac-server vivac-team-acceptance; do
      cp "/build/$TARGET/release/$name" "/out/$name"
    done
    cargo build --release --locked --target "$TARGET" \
      -p vivac-server \
      --features vivac-server/fixture-trust,vivac-server/fork-lab
    cp "/build/$TARGET/release/vivac-server" /out/vivac-server-fork-lab
    (cd /out && sha256sum vivac-server vivac-team-acceptance vivac-server-fork-lab >SHA256SUMS)
    chown "$OWNER" /out/vivac-server /out/vivac-team-acceptance /out/vivac-server-fork-lab /out/SHA256SUMS
  '

echo "built $OUT/vivac-server, $OUT/vivac-team-acceptance and $OUT/vivac-server-fork-lab for $TARGET"
