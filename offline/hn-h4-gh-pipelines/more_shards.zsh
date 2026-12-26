#!/bin/zsh
# Adds to build/{h4,gh}-archive what the lists have and the archive has not, as more shards.
# usage: build-lock.zsh --slot --max 3 -- more_shards.zsh h4|gh LISTS HN_BUILD BUILD WORK
# LISTS: the folder that hn-h4-gh-pipelines wrote. HN_BUILD: hn-build with the converter. WORK: a folder to use, new shards
# are put together there and moved in when all are done.
set -eu -o pipefail
here=${0:A:h}
game=$1 lists=${2:A} hnbuild=${3:A} build=${4:A} work=${5:A}
archive=$build/$game-archive new=$work/more-$game
app=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' $here/../../Cargo.toml)
[[ -n $app ]] || { print -u2 "STOPPED: no version in Cargo.toml"; exit 2 }
rm -rf $new; mkdir -p $new
folders=($(python3 -I $here/more_shards.py split $lists/pipelines.json $archive $new $game))
for dir in $folders; do
  $hnbuild convert $dir/pipelines.json $lists/pipelines.pack $dir/$game.package $new/work > $new/${dir:t}.convert.log 2>&1 ||
    { print "FAILED ${dir:t}: $(tail -c 800 $new/${dir:t}.convert.log)"; exit 1 }
  print "${dir:t}: $(head -c 300 $new/${dir:t}.convert.log)"
  rm -rf $new/work
done
# Three at a time: each keeps several of Apple's compilers and some gigabytes busy.
for (( first = 1; first <= $#folders; first += 3 )); do
  group=($folders[first,first+2]) pids=() failed=()
  for dir in $group; do
    $hnbuild archive $dir/$game.package $dir/archive $app > $new/${dir:t}.archive.log 2>&1 &
    pids+=($!)
  done
  for (( k = 1; k <= $#pids; k++ )); do
    wait $pids[k] || failed+=($group[k])
  done
  for dir in $failed; do
    print "FAILED ${dir:t}: $(tail -c 800 $new/${dir:t}.archive.log)"
  done
  (( $#failed == 0 )) || exit 1
done
for dir in $folders; do
  (cd $dir && shasum -a 256 pipelines.json $game.package archive/* > SHA256SUMS)
  mv $dir $archive/
done
python3 -I $here/more_shards.py manifest $archive $game $app $(sysctl -n kern.osversion)
rm -rf $new
