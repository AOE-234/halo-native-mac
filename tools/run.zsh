#!/bin/zsh
# Runs a command the way AGENTS.md wants it: one known to take under 20 seconds as it is, anything else at low priority
# with a place among the heavy builds. usage: tools/run.zsh [--quick|--heavy] CMD...
# Not for timed runs: those take build-lock.zsh --exclusive themselves. A script that asks for the build lock itself is
# run as it is, because holding a place while asking for a second one can leave everybody waiting.
set -eu -o pipefail
lock="$HOME/bin/build-lock.zsh"
how=
case ${1:-} in
  --quick) how=quick; shift ;;
  --heavy) how=heavy; shift ;;
esac
[[ ${1:-} != -- ]] || shift
(( $# )) || { print -u2 "usage: tools/run.zsh [--quick|--heavy] CMD..."; exit 2 }

quick() {
  case ${1:t} in
    git|ls|cat|head|tail|wc|grep|rg|stat|nm|otool|lipo|codesign|ruff|ty|rustfmt) return 0 ;;
    cargo) [[ ${2:-} == (fmt|metadata|tree) ]] ;;
    zsh) [[ ${2:-} == -n ]] ;;
    python3) [[ ${${2:-}:t} == screen-120hz-judge.py ]] ;;
    *) return 1 ;;
  esac
}
locks_itself() {
  local script=$1
  [[ ${script:t} != (zsh|sh) ]] || script=${2:-}
  [[ -f $script && $script == *.(zsh|sh) ]] && grep -q 'build-lock\.zsh\|halo-game\.lock' "$script"
}

if [[ -z $how ]]; then
  if quick "$@" || locks_itself "$@"; then how=quick; else how=heavy; fi
fi
[[ $how == heavy ]] || exec "$@"
exec nice -n 10 "$lock" --slot --max 3 --wait 3600 -- "$@"
