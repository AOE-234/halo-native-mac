#!/bin/zsh
# Converts halo3.dll and archives it as build/h3-objs/libhalo3.a, for HN_GAME_LIBS (build.rs). About a minute; run it
# through build-lock with --slot --max 3. usage: crates/hn-app/objects.zsh [FOLDER [FLAG...]], such as --flag=-flto=thin
# With build/pgo-profiles/halo3.profdata, if it is there, the code is laid out for what it says is called often (tools/pgo).
# With the referee's hooks file, exceptions, the co-op rules (hn-coop), our pace, unpacking without the turn and a beginning without a pause. The five companions are build/shared-objs. Never in git.
set -eu -o pipefail
cd ${0:A:h:h:h}
B=$(git rev-parse --path-format=absolute --git-common-dir); B=${B:h}/build
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
G="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
# Our function in the engine: NAME=PLACE:BYTES, from the file that has the function.
rule() {
  local s=crates/hn-h3/src/$2.rs
  print "$1=$(sed -n 's/^pub const PLACE: u32 = \(0x[0-9a-f_]*\);.*/\1/p' $s | tr -d _):$(sed -n 's/^pub const STARTS_WITH: \[u8; [0-9]*\] = \[\(.*\)\];.*/\1/p' $s | sed 's/0x//g; s/[, ]//g')"
}
profile=(); [[ ! -f $B/pgo-profiles/halo3.profdata || -n ${HN_NO_PROFILE:-} ]] || profile=(--profile $B/pgo-profiles/halo3.profdata)
to=${1:-$B/h3-objs}; mkdir -p $to; to=${to:A}
flags=("${@:2}")
O=$(mktemp -d $to/new.XXXXXX); trap 'rm -rf $O' EXIT
$python convert/engine.py --out $O --hooks referee/hooks/halo3.toml --coop crates/hn-coop/rules.txt --rule "halo3.dll:$(rule hn_h3_frame_time pace)" --rule "halo3.dll:$(rule hn_h3_unpack_rule unpack)" --rule "halo3.dll:$(rule hn_h3_loaded_rule loaded)" --jobs 10 "$G/halo3/halo3.dll=0"
python3 convert/compile.py --include crates/hn-abi/include --hooks 9 --rule hn_h3_frame_time --rule hn_h3_unpack_rule --rule hn_h3_loaded_rule --jobs 10 $profile "${flags[@]}" $O/halo3
rm -f $to/libhalo3.a
libtool -static -no_warning_for_no_symbols -o $to/libhalo3.a $O/halo3/*.o
cp $O/halo3/manifest.json $to/libhalo3.manifest.json
print "$to/libhalo3.a"
