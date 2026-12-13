#!/usr/bin/env bash
# Run paramod.
#   ./run.sh                      open the app on examples/bracket.pmod
#   ./run.sh path/to/model.pmod   open the app on a model
#   ./run.sh pm build model.pmod --out out/   run the headless CLI (build, check, params, mcp)
#   ./run.sh selftest [outdir] [model.pmod]   drive the real window with synthetic input, write
#                                 screenshots + selftest.log to outdir (default out/selftest)
#   RELEASE=1 ./run.sh ...        optimized build
set -euo pipefail
cd "$(dirname "$0")"

profile=()
if [[ -n "${RELEASE:-}" ]]; then
  profile=(--release)
fi

if [[ "${1:-}" == "pm" ]]; then
  shift
  exec cargo run ${profile[@]+"${profile[@]}"} -q -p pm-cli -- "$@"
fi

if [[ "${1:-}" == "selftest" ]]; then
  shift
  out="${1:-out/selftest}"
  model="${2:-examples/housing.pmod}"
  exec cargo run ${profile[@]+"${profile[@]}"} -p pm-app --bin paramod -- --selftest "$out" "$model"
fi

if [[ $# -eq 0 ]]; then
  set -- examples/door_hinge.pmod
fi
exec cargo run ${profile[@]+"${profile[@]}"} -p pm-app --bin paramod -- "$@"
