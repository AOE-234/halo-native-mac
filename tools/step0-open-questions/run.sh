#!/bin/zsh
# Usage: run.sh PROBE_BINARY NEW_OUT_DIR NO_COMPILER_SANDBOX_PROFILE
# Every case runs as a brand-new app. Command-line programs share one Metal cache, which can hide
# a compile; a new bundle ID starts with an empty one.
set -eu
# Three of its cases (a cut archive, a random one, an unspecialized pipeline with the compiler blocked) abort inside
# Apple's driver and leave macOS crash reports. AGENTS.md: no run that is expected to crash without explicit confirmation first.
if [[ ${HN_ALLOW_CRASH_REPORTS:-} != 1 ]]; then
  print -u2 "REFUSED: this Step 0 probe crashes on purpose (AGENTS.md: never launch a run expected to crash)."
  print -u2 "Only with explicit user confirmation: HN_ALLOW_CRASH_REPORTS=1"
  exit 2
fi
probe=${1:A} out=${2:A} sb=${3:A} here=${0:A:h}
mkdir $out; cd $out
stamp=$(date +%s)$RANDOM
xcrun metal -std=metal4.0 -mmacosx-version-min=27.0 -DSALT=0.$RANDOM${RANDOM}f $here/probe.metal -o ir.metallib
mine=$(xcrun metal-arch | head -1)
app() { # NAME blocked|open ARGS...
  local n=$1 mode=$2 id=local.halonative.job5.$stamp.$1; shift 2
  local c=$out/apps/$id.app/Contents; mkdir -p $c/MacOS; cp $probe $c/MacOS/probe
  print -r -- "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>$id</string><key>CFBundleExecutable</key><string>probe</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>" > $c/Info.plist
  print $id >> bundle-ids.txt
  local pre=(); [ $mode = blocked ] && pre=(sandbox-exec -f $sb)
  ( set +e; $pre $c/MacOS/probe "$@" > $n.log 2>&1; echo "exit $?" >> $n.log )
}
app capture-script open capture ir.metallib p.mtl4-json script
for a in $mine applegpu_g13s; do
  xcrun metal-tt -arch $a -platform_version macos 27.0 27.3 ir.metallib p.mtl4-json -L . -o tt-$a.archive > tt-$a.log 2>&1 &
done
wait
head -c 9000 tt-$mine.archive > cut.archive
head -c 4096 /dev/urandom > random.archive
a=tt-$mine.archive
app specified-blocked     blocked load ir.metallib $a specified &
app specified-open        open    load ir.metallib $a specified &
app unspecialized-blocked blocked load ir.metallib $a &
app unspecialized-open    open    load ir.metallib $a &
app othergpu-open         open    load ir.metallib tt-applegpu_g13s.archive specified &
app codefree-open         open    load ir.metallib ir.metallib specified &
app cut-open              open    load ir.metallib cut.archive specified &
app random-open           open    load ir.metallib random.archive specified &
app link                  open    link ir.metallib &
wait
for f in capture-script specified-* unspecialized-* othergpu-* codefree-* cut-* random-* link; do f=${f%.log}; echo "== $f"; cat $f.log; done
