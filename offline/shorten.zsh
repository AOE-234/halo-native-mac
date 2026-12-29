#!/bin/zsh
# Makes a game's folder of pipelines anew without those that no draw can be given: neither built nor in the app then.
# usage: offline/shorten.zsh FROM TO      with HN_BUILD_TOOL=path/to/hn-build, in a --slot of build-lock.zsh
#   FROM  a GAME-archive with archives, only read. It may be short already and have new pieces beside.
#   TO    the new folder. If it is there, only what is missing in it is made: the script can be stopped and started again.
#   HN_PARTS=N  builds the archives of N pieces at most, so that others get their turn; exit 3 if some are left.
# What is left is asked of the app's own look-up (crates/hn-metal/src/lists.rs). At the end `same` compares, for whatever a
# draw could ask, what the app gets from FROM and from TO. That every pipeline is in its archive: test large_games, every_.
set -eu -o pipefail
from=${1:A} to=${2:A} tool=${HN_BUILD_TOOL:A} most=${HN_PARTS:-1000}
[[ $from != $to ]] || { print -u2 "FROM and TO are one folder"; exit 2 }
(( $(df -g $to:h | awk 'END{print $4}') >= 100 )) || { print -u2 "less than 100 GB free"; exit 2 }
[[ -d $to ]] || $tool shorten $from $to
home=$to; [[ ! -d $to/played ]] || home=$to/played
parts=($home/shard-*(/N)); (( $#parts )) || parts=($home)
todo=()
for part in $parts; do
  # A piece that lost nothing brought its archive along.
  [[ -f $part/archive/stamp ]] || todo+=($part)
done
now=($todo[1,$most])
one() {
  local part=$1 package=($1/*.package) app
  app=$(sed -n 's/^app //p' $from${part#$to}/archive/stamp)
  [[ -n $app ]] || { print "$part: the old piece has no stamp"; return 1 }
  $tool archive $package $part/archive $app > $part.log 2>&1 || { print "FAILED $part: $(tail -c 800 $part.log)"; return 1 }
  print "${part#$to:h/}: $(<$part.log)"
  rm $part.log
}
# Three at a time: each keeps one of Apple's compilers and some gigabytes busy, as in the app.
for (( first = 1; first <= $#now; first += 3 )); do
  pids=() failed=0
  for part in $now[first,first+2]; do one $part & pids+=($!); done
  for pid in $pids; do wait $pid || failed=1; done
  (( ! failed )) || exit 1
done
(( $#todo == $#now )) || { print "$(( $#todo - $#now )) pieces left"; exit 3 }
$tool manifest $from $to
$tool same $from $to
