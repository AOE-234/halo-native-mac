#!/bin/zsh
# Check for ODST and Reach (Track 4A). Exit 0 means everything below passed. Nothing here runs a game.
# usage: checks/ODST-REACH.zsh          the check
#        checks/ODST-REACH.zsh lift     convert and compile the engines and shared libraries again (minutes)
# Image slots: bink2w64 and the four Waves files 1 to 5, as for Halo 3 (the three games ship the same bytes); ODST 6 and
# Reach 7, so that their function names collide with no other engine's.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
B=./build
lock="$HOME/bin/build-lock.zsh"
game="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH" PYTHONDONTWRITEBYTECODE=1
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  mkdir -p $B/odst-reach
  log=$B/odst-reach/${1:-check}.log
  "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} "$@" 2>&1 | tee $log
  exit 0
fi
cd $here
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)

sha() { shasum -a 256 $1 | cut -d' ' -f1 }
[[ $(sha "$game/halo3odst/halo3odst.dll") == 5bb20976efdfd9e1ce59c589339804725fec239021027c8d65b2733eab94829a ]] || fail "another halo3odst.dll"
[[ $(sha "$game/haloreach/haloreach.dll") == 738dd2d24ea3aea12e1ee9aa4a61094bf116027d42004c35a19e5048608b0894 ]] || fail "another haloreach.dll"
step "the Waves files of the three games are the same bytes"
for f in L360 Q10 WaveShell-Xbox WavesLibDLL; do
  for g in halo3odst haloreach; do cmp "$game/halo3/waves/$f.dll" "$game/$g/waves/$f.dll" || fail "$g/$f differs"; done
done

# Folder of the converted DLL, then where its archive goes.
libs=(
  bink2w64 shared-objs/libbink2w64.a
  L360 shared-objs/libwaves_l360.a
  Q10 shared-objs/libwaves_q10.a
  WaveShell-Xbox shared-objs/libwaves_waveshell_xbox.a
  WavesLibDLL shared-objs/libwaves_waveslibdll.a
  halo3odst odst-objs/libhalo3odst.a
  haloreach reach-objs/libhaloreach.a
)

if [[ ${1:-} == lift ]]; then
  (( $(df -g $B | awk 'NR==2 {print $4}') > 100 )) || fail "less than 100 GB free"
  out=$B/odst-reach/lift
  python=(uv run --offline --no-project --quiet --with unicorn==2.1.4 --with capstone==5.0.9 --with pefile==2024.8.26 python)
  waves="$game/halo3/waves"
  step "the startup texts, read out of the engines"
  uv run --offline --no-project --quiet --with pefile==2024.8.26 --with capstone==5.0.9 --with numpy \
    python tools/step0-shaders/d3dcompile_audit.py "$game" $B/odst-reach/texts > /dev/null
  step "convert"
  $python offline/hn-odst-reach-pipelines/engine_with_tables.py --out $out --jobs 9 "$game/MCC/Binaries/Win64/bink2w64.dll=1" "$waves/L360.dll=2" "$waves/Q10.dll=3" \
    "$waves/WaveShell-Xbox.dll=4" "$waves/WavesLibDLL.dll=5"
  mkdir -p $B/shared-objs $B/odst-objs $B/reach-objs
  for folder archive in ${libs[1,10]}; do
    step "compile $folder"
    $python convert/compile.py --include crates/hn-abi/include --jobs 9 $out/$folder
    rm -f $B/$archive
    libtool -static -o $B/$archive $out/$folder/*.o
    cp $out/$folder/manifest.json $B/$archive:r.manifest.json
    rm -r $out/$folder
  done
  rmdir $out
  # The engines have rules of ours for groups and pace.
  tools/relift-coop-engines.zsh $B odst reach
  print "LIFT DONE"
  exit 0
fi

step "the three crates: tests and clippy"
export CARGO_TARGET_DIR=$B/odst-reach/target
clone_warm $B/warm-target $CARGO_TARGET_DIR
crates=(crates/hn-odst crates/hn-reach offline/hn-odst-reach-pipelines)
for c in $crates; do
  cargo test --offline -q --manifest-path $c/Cargo.toml --jobs 9
  cargo clippy --offline -q --manifest-path $c/Cargo.toml --jobs 9 --all-targets -- -D warnings
done

step "no GPL or LGPL, no network function"
for c in $crates; do
  cargo metadata --offline --format-version 1 --manifest-path $c/Cargo.toml |
    metadata_licences_ok || fail "a licence in $c"
done
tool=$CARGO_TARGET_DIR/release/hn-odst-reach-pipelines
cargo build --offline -q --release --manifest-path offline/hn-odst-reach-pipelines/Cargo.toml --jobs 9
network() { no_network $1 || fail "a network function in $1" }
for folder archive in $libs; do
  [[ -s $B/$archive ]] || fail "no $archive (run: checks/ODST-REACH.zsh lift)"
  network $B/$archive
done
network $tool
for t in $CARGO_TARGET_DIR/debug/deps/hn_(odst|reach)-*(N*); do network $t; done

step "the converted code: nothing left unconverted, functions as measured"
python3 -I - $B <<'END'
import json, pathlib, sys
B = pathlib.Path(sys.argv[1])
made = {m["image"]: m for f in B.glob("*-objs/*.manifest.json") if (m := json.loads(f.read_text()))}
for name in ("halo3odst.dll", "haloreach.dll", "bink2w64.dll", "l360.dll", "q10.dll", "waveshell-xbox.dll", "waveslibdll.dll"):
    m = made[name]
    print(f"{name}: {m['listed_functions']} listed, {m['functions']} converted, {m['instructions']} instructions")
    assert not (m["unconverted"] or m["untraced_jumps"] or m["left_out"]), name
assert made["halo3odst.dll"]["listed_functions"] == 18903 and made["haloreach.dll"]["listed_functions"] == 24547
END

step "the lists, made again and compared"
for g in odst:halo3odst reach:haloreach; do
  game_name=${g%:*}
  $tool $game_name "$game/${g#*:}/maps" $B/odst-reach/texts $B/odst-reach/compiled $B/odst-reach/again-$game_name | tail -1
  for f in pipelines starter; do
    cmp $B/odst-reach/again-$game_name/$f.json $B/$game_name/$f.json || fail "$game_name/$f.json differs"
    rm $B/odst-reach/again-$game_name/$f.json
  done
  rm -r $B/odst-reach/again-$game_name
done
python3 -I - $B <<'END'
import json, pathlib, sys
B = pathlib.Path(sys.argv[1])
odst, reach = (json.loads((B / g / "pipelines.json").read_text()) for g in ("odst", "reach"))
for name, d in (("ODST", odst), ("Reach", reach)):
    print(f"{name}: {len(d['pipelines'])} pipelines, {len(d['maps'])} maps, {len(d['startup_texts'])} texts, complete {d['complete']}")
assert (len(odst["pipelines"]), len(odst["maps"]), len(odst["startup_texts"])) == (6882, 11, 4)
assert (len(reach["pipelines"]), len(reach["maps"]), len(reach["startup_texts"])) == (50927, 42, 5)
assert not reach.get("waiting_for_converter") and not odst.get("waiting_for_converter")
assert odst["complete"] is True and reach["complete"] is True
END
[[ $(reports) == $before ]] || fail "a new crash report appeared: $(comm -13 <(print -r -- $before) <(reports))"
print "no new crash report"
print "ODST-REACH PASSED"
