#!/bin/zsh
# build.zsh VENDOR OUT: DXMT v0.80's converter with ahead-of-time.patch, for AIRCONV_BUILD (offline/hn-build/build.rs).
#   VENDOR  the folder that tools/step0-shaders/setup.sh made, with dxmt and llvm in it. Only read.
#   OUT     a folder of its own: OUT/dxmt is a patched private copy, OUT/airconv-build what hn-build links.
# Run it through build-lock.zsh. Installs nothing and downloads only meson 1.9.1, which uvx keeps in its cache.
set -eu -o pipefail
here=${0:A:h}
vendor=${1:?usage: build.zsh VENDOR OUT} out=${2:?usage: build.zsh VENDOR OUT}
vendor=${vendor:A} out=${out:A}
# One at a time for each folder: several checks may need the same new converter at once.
if [[ ${HN_AIRCONV_ALONE:-} != $out ]]; then
  mkdir -p ${out:h}
  exec /usr/bin/lockf -k $out.lock env HN_AIRCONV_ALONE=$out zsh ${0:A} $vendor $out
fi
stop() { print -u2 "STOPPED: $*"; exit 2 }
[[ $out != $vendor && $out != $vendor/* ]] || stop "$out is in the folder that others read"
[[ $(git -C $vendor/dxmt rev-parse HEAD) == 589adb780354b461645b29999cefaf533594ee99 ]] || stop "$vendor/dxmt is not v0.80"
# setup.sh changes one line of one file; anything else there is not what the patch was made for.
[[ $(git -C $vendor/dxmt status --porcelain) == ' M src/airconv/shaders/air_tessellation.metal' ]] || stop "$vendor/dxmt has other changes"

patched=$(shasum -a 256 $here/ahead-of-time.patch | cut -d' ' -f1)
if [[ ! -f $out/patch.sha256 || $(<$out/patch.sha256) != $patched ]]; then
  [[ ! -e $out/patch.sha256 ]] || stop "$out/dxmt was made with another patch: give a new folder"
  # Without that sum an earlier run was stopped on the way, and what it left is made again. The sum comes last.
  rm -rf $out/dxmt.new $out/dxmt $out/airconv-build
  mkdir -p $out
  cp -cR $vendor/dxmt $out/dxmt.new
  git -C $out/dxmt.new apply --whitespace=nowarn $here/ahead-of-time.patch
  mv $out/dxmt.new $out/dxmt
  print $patched > $out/patch.sha256.new
  mv $out/patch.sha256.new $out/patch.sha256
fi
cd $out/dxmt
# b_ndebug=false keeps airconv's asserts: without them an unsupported shader converts to a wrong one.
# meson writes build.ninja when everything else is there: a folder without it is of a run that was stopped.
[[ -f $out/airconv-build/build.ninja ]] || rm -rf $out/airconv-build
[[ -f $out/airconv-build/build.ninja ]] || uvx --from meson==1.9.1 meson setup \
  -Dnative_llvm_path=$vendor/llvm --buildtype release -Db_ndebug=false $out/airconv-build > $out/setup.log
ninja -C $out/airconv-build src/airconv/darwin/libairconv.a libs/DXBCParser/libDXBCParserNative.a > $out/build.log ||
  { grep -A5 'error:' $out/build.log || tail -n 20 $out/build.log; exit 1 } >&2
print "AIRCONV_BUILD=$out/airconv-build LLVM15=$vendor/llvm"
