#!/bin/zsh
# Check: the archives have every pipeline that this commit's lists ask for, and the app has these archives. Exit 0: yes.
# usage: checks/ARCHIVES.zsh [--app PATH] [GAME...]      GAME: h3 odst reach h4 gh h1 h2 (all). Takes a place itself.
# needs: build/*-archive, build/{step0-reference,p1-6,odst-reach,h2,boot-h1-h2}, the games' own files. All are only read.
# leaves: build/archives-check/logs
#
# A list that was repaired helps nobody until its archive is built again, and neither the program nor the app shows that:
# they would stop in the middle of a match, as on 27 December, with every other check passed. So each list is written anew
# from the maps with the rules of this commit, and the app's look-up has to find every entry in the archive. Runs no game, converts nothing.
# Of Halo CE and Halo 2 that is the folder `played`; of their first lists it has what is still of use (first.rs).
# NOT CHECKED here: what no rule lists (only play shows that: random-play.py).
set -eu -o pipefail
self=${0:A} here=${0:A:h:h}
source $here/checks/lib/common.zsh
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
B=${HN_BUILD:-$main/build}; B=${B:A}
W=$B/archives-check logs=$B/archives-check/logs
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$W/target} CARGO_NET_OFFLINE=true
lock="$HOME/bin/build-lock.zsh"
collection="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
reference="$B/step0-reference/Library/Halo The Master Chief Collection"
release=$CARGO_TARGET_DIR/release
fail() { print -r -- "FAILED: $*"; exit 1 }
cd $here
[[ -n ${HN_HAS_SLOT:-} ]] || exec "$lock" --slot --max 3 --wait 7200 -- env HN_HAS_SLOT=1 $self "$@"

typeset -A engine=(h3 halo3 odst halo3odst reach haloreach h4 halo4 gh groundhog h1 halo1 h2 halo2)
typeset -A folder=(h3 halo3-archive odst odst-archive reach reach-archive h4 h4-archive gh gh-archive h1 h1-archive h2 h2-archive)
app= games=()
while (( $# )); do
  case $1 in
    --app) [[ -n ${2:-} ]] || fail "--app needs a path"; app=${2:A}; shift 2 ;;
    *) [[ -n ${engine[$1]:-} ]] || fail "no game $1"; games+=($1); shift ;;
  esac
done
(( $#games )) || games=(h3 odst reach h4 gh h1 h2)

# list GAME OUT: the lists as this commit makes them.
list() {
  local out=$2
  case $1 in
    h3) $release/hn-pipelines build "$reference/halo3/maps" $B/step0-reference/captures $out/pipelines.json $B/p1-6/texts $out/shaders.pack ;;
    odst|reach) $release/hn-odst-reach-pipelines $1 "$collection/$engine[$1]/maps" $B/odst-reach/texts $B/odst-reach/compiled $out ;;
    h4|gh) $release/hn-h4-gh-pipelines $engine[$1] "$collection" $B/odst-reach/compiled $out ;;
    h1) $release/hn-h1-pipelines live "$reference/halo1" $B/boot-h1-h2 $B/h1-archive/texts.bin $out ;;
    h2) # The loading page has a list of its own, made as in BOOT-H1-H2.zsh.
      mkdir $out/loading && $release/examples/boot_text $B $out && mv $out/loading.json $out/loading/draw.json &&
        $release/hn-h2-pipelines live "$reference/halo2" $B/h2 $B/boot-h1-h2 $out && $release/hn-h2-pipelines lit $B/h2 $out/lit ;;
  esac
}
one() { # GAME
  local archive=$B/$folder[$1] out
  out=$(mktemp -d $W/$1.XXXXXX)
  list $1 $out > $logs/$1.log 2>&1 || { rm -rf $out; fail "$1: the list cannot be made: $(tail -3 $logs/$1.log)" }
  # Whether a list has everything is asked here, while it is fresh.
  local code=0
  [[ $1 != h4 || ! -f $here/checks/vision.py ]] || python3 -I $here/checks/vision.py $out/pipelines.json || code=1
  local packed=(${app:+$app/Contents/Resources/Pipelines/$engine[$1]})
  [[ -z $app || -d $packed ]] || { print "$1: no pipelines in the app"; code=1; packed=() }
  python3 -I $here/checks/archives.py --finds $release/hn-build $out $archive $packed || code=$?
  rm -rf $out
  (( code == 0 )) || fail "$1: the archive is older than its list${app:+, or the app has another one}. Build it again (checks/README.md, Pipelines and archives)"
}

mkdir -p $logs
cargo build --release --locked -p hn-pipelines -p hn-odst-reach-pipelines -p hn-h4-gh-pipelines -p hn-h1-pipelines -p hn-h2-pipelines -p hn-build \
  > $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
cargo build --release --locked -p hn-h2-pipelines --example boot_text >> $logs/build.log 2>&1 || fail "$(tail -20 $logs/build.log)"
bad=() # One after the other: a list and its archive take up to 5 GB of memory.
for game in $games; do
  one $game > $logs/$game.txt 2>&1 & wait $! || bad+=($game)
  cat $logs/$game.txt
done
(( ! $#bad )) || fail "old archives: $bad"
print "PASSED ARCHIVES: $games${app:+, and the app has them}"
