#!/bin/zsh
# #570: runs of gate stages while a second process keeps all cores busy. Off by default (check.sh never calls it).
#
#   zsh plugins/ara/load_runs.sh <runs> <stage> [<stage> ...]
#   e.g. zsh plugins/ara/load_runs.sh 20 editor-refuse no-request-update doc-restore-busy
#
# Needs a built gate (./check.sh build). For each stage it runs `check.sh stage <stage>` (the environment and the
# interpreter of the gate) <runs> times, one `yes` per core
# in the background, and prints "stage: P of N runs passed". Exit 0 only when every stage passed every run.
# It stops only the `yes` processes that it started (by process id), never a process by name.
set -u
cd "${0:A:h}" || exit 64
runs=${1:-}
shift || true
if [[ -z $runs || $# -eq 0 ]]; then
  echo "usage: load_runs.sh <runs> <stage> [<stage> ...]" >&2
  exit 64
fi
# The logs go to a fresh folder OUTSIDE the plugin tree (DS_ARA_LOAD_LOGS, else mktemp), never into out/: a later
# `check.sh all` reads nothing from it, and the stage `files` (what the plugin writes) never sees it.
logs=${DS_ARA_LOAD_LOGS:-$(mktemp -d "${TMPDIR:-/tmp}/ds-ara-load.XXXXXX")}
mkdir -p "$logs" || exit 2
echo "logs: $logs"
cores=$(sysctl -n hw.ncpu)
pids=()
cleanup() { for p in $pids; do kill $p 2>/dev/null; done; }
trap cleanup EXIT INT TERM
for ((i = 0; i < cores; i++)); do
  yes > /dev/null &
  pids+=($!)
done
all_ok=0
for stage in "$@"; do
  pass=0
  for ((n = 1; n <= runs; n++)); do
    if zsh check.sh stage "$stage" > "$logs/load-$stage-$n.log" 2>&1; then
      pass=$((pass + 1))
    else
      echo "$stage: run $n failed ($logs/load-$stage-$n.log)"
    fi
  done
  echo "$stage: $pass of $runs runs passed (load: $cores busy processes)"
  [[ $pass -eq $runs ]] || all_ok=1
done
exit $all_ok
