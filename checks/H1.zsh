#!/bin/zsh
# CE components and Metal load, never the game. Loads run only when idle; not a timing run.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
cd ${0:A:h:h}
main=$(git rev-parse --path-format=absolute --git-common-dir)
build=${main:h}/build
out=$build/h1 work=$build/h1-3 archive=$build/h1-archive-starter
export HN_CE_FULL_ARCHIVE="$build/h1-archive"
lock="$HOME/bin/build-lock.zsh"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true
export HN_CE_COLLECTION="$build/step0-reference/Library/Halo The Master Chief Collection"
export HN_CE_INVENTORY="$build/games-prep/inventory.json" HN_CE_OUTPUT="$out"
export CARGO_TARGET_DIR="$work/target"
export HN_CE_SCRATCH="$work"
(( $(df -k "$build" | tail -1 | awk '{print $4}') >= 100000000 )) || { print -u2 "less than 100 GB free"; exit 1; }
[[ -d "$out" && -s "$out/ce.package" && -s "$out/pipelines.json" && -s "$out/starter.json" ]]
if (( $# == 0 )); then
  before=$(reports)
  mkdir -p "$work"
  clone_warm "$build/warm-target" "$CARGO_TARGET_DIR"
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} components
  "$lock" --slot --max 3 --wait 3600 -- ${0:A} load
  [[ $(reports) == "$before" ]] || { print -u2 "new diagnostic report during CE checks"; exit 1; }
  print "CE component checks passed. No new diagnostic reports. No game launch or proof of draw-state coverage."
  exit 0
fi
loader=$CARGO_TARGET_DIR/release/examples/ce_load
if [[ $1 == load ]]; then
  ioreg -c IOHIDSystem | awk '/"HIDIdleTime" = / && $NF+0>60000000000 {idle=1} END{exit !idle}' || { print -u2 "Mac in use, no timing run"; exit 1; }
  fresh=$PWD/tools/step0-shaders/fresh-app.sh
  # The app copies of this run. Their Metal caches go again, however it ends.
  made=()
  trap 'for one in $made; do clean_metal_cache $one; done' EXIT
  blocked_load(){
    local dir=$1 mode=$2 expected=$3 app prefix="$work/$2"
    (cd "$dir" && shasum -a 256 -c SHA256SUMS)
    app=$("$fresh" make "$work" "$loader")
    made+=("$app")
    print -r -- "$app" >> "$work/apps.log"
    "$fresh" run "$app" "$prefix" "$PWD/tools/step0-shaders/no-compile.sb" "$dir" "$mode"
    cat "$prefix.log" "$prefix.compiler.txt"
    grep -qx 'checksum confirmed' "$prefix.log"
    grep -q "^loaded $expected of $expected pipelines, 0 missing," "$prefix.log"
    grep -qx 'compiles: 0' "$prefix.compiler.txt"
    grep -qx "bytes of GPU code in this app's Metal cache: 0 before, 0 after" "$prefix.compiler.txt"
  }
  blocked_load "$archive" starter 379
  blocked_load "$HN_CE_FULL_ARCHIVE" load 9152
  exit 0
fi
[[ $1 == components ]]
binary(){
  local exe=$1
  [[ -n $exe && -x $exe && $(lipo -archs "$exe") == arm64 ]]
  otool -L "$exe" | tee /dev/stderr | awk 'NR>1 && $1 !~ /^\/(usr\/lib|System\/Library)\//{bad=1} END{exit bad}'
  no_network "$exe"
}
for pkg in crates/hn-h1 offline/hn-h1-pipelines; do
  manifest=$pkg/Cargo.toml
  cargo metadata --manifest-path "$manifest" --offline --locked --format-version 1 |
    jq -e 'all(.packages[] | select(.source!=null); .license!=null and (.license|test("GPL";"i")|not))'
  cargo clippy --offline --locked --manifest-path "$manifest" --all-targets -- -D warnings
  result=$(cargo test --offline --locked --manifest-path "$manifest" --message-format=json -- --include-ignored --nocapture --test-threads=1)
  print -r -- "$result" | grep -E '^(test result:|test .*CE delta|test .*Metal functions|test .*CE fixed texts|open |audit |test .*audit .*IAT=)'
  programs=$(print -r -- "$result" | jq -Rr 'fromjson? | select(.reason=="compiler-artifact" and .profile.test and .executable!=null) | .executable')
  [[ -n $programs ]]
  for exe in "${(@f)programs}"; do binary "$exe"; done
done
# Exercise actual combined registration even before the integrator adds hn-eh
# to this checkout. Only the private copy gets absolute dependency paths.
probe=$(mktemp -d "$CARGO_TARGET_DIR/ce-registration.XXXXXX")
eh=$PWD/crates/hn-eh
if [[ ! -f "$eh/Cargo.toml" ]]; then
  git archive 4ebe055 crates/hn-eh | tar -xf - -C "$probe"
  eh=$probe/crates/hn-eh
  mkdir "$probe/crates/hn-abi"
  cp -cR crates/hn-abi/include "$probe/crates/hn-abi/"
  sed -i '' "s|path = \"../hn-|path = \"$PWD/crates/hn-|g" "$eh/Cargo.toml"
fi
cat > "$probe/Cargo.toml" <<EOF
[workspace]
[package]
name="ce-service-check"
version="0.1.0"
edition="2024"
[[bin]]
name="ce-service-check"
path="$PWD/crates/hn-h1/checks/registration.rs"
[dependencies]
hn-h1={path="$PWD/crates/hn-h1"}
hn-d3d11={path="$PWD/crates/hn-d3d11"}
hn-win32={path="$PWD/crates/hn-win32"}
hn-image={path="$PWD/crates/hn-image"}
hn-abi={path="$PWD/crates/hn-abi"}
hn-eh={path="$eh"}
EOF
cargo metadata --offline --manifest-path "$probe/Cargo.toml" --format-version 1 |
  jq -e 'all(.packages[] | select(.source!=null); .license!=null and (.license|test("GPL";"i")|not))'
cargo clippy --offline --locked --manifest-path "$probe/Cargo.toml" --all-targets -- -D warnings
cargo build --offline --locked --manifest-path "$probe/Cargo.toml"
binary "$CARGO_TARGET_DIR/debug/ce-service-check"
"$CARGO_TARGET_DIR/debug/ce-service-check"
for item in halo1:58000000 fmodex64:60000000 fmod_event_net64:68000000; do
  name=${item%:*}
  dir=$build/h1-objs/slots11-13
  report="$dir/$name.manifest.json"
  lib="$dir/lib$name.a"
  [[ -s $lib && -s $report ]]
  jq -e --arg name "$name.dll" --arg base "0x5a00${item#*:}" --slurpfile inv "$HN_CE_INVENTORY" '
    .image==$name and .base==$base and .sha256==$inv[0].inventory.modules["halo1/"+$name].sha256 and
    .unconverted==0 and (.untraced_jumps|length)==0 and (.left_out|length)==0
  ' "$report"
  [[ $(lipo -archs "$lib") == arm64 ]]
  (( $(ar -t "$lib" | grep -c '\.o$') == $(jq .files "$report") ))
  no_network "$lib"
  # Clang writes the type of the engine's own exception into every file that throws it: weak, and the linker keeps one.
  # As in H2.zsh. Under any other name, or not weak, a repeated symbol still fails below.
  ! nm -gUm "$lib" 2>/dev/null | grep -E ' __ZT[IS]9hn_unwind$' | grep -v ' weak ' || { print -u2 "a strong exception type in $lib"; exit 1; }
  nm -gU "$lib" | awk -v nf="$(jq .functions "$report")" -v ng="$(jq .registers_as_arguments "$report")" -v symbol="_hn_converted_$name" -v direct="_y0_direct_$name" -v base="${item#*:}" -v top="$(printf %08x $(( 0x${item#*:} + 134217728 )))" '
    $NF ~ /^__ZT[IS]9hn_unwind$/{next}
    $NF==symbol{n++;next}
    $NF==direct{if(seen[$NF]++)bad++;next}
    NF==3 {if(seen[$NF]++)bad++; counts[substr($NF,2,1)]++; x=substr($NF,4); if($NF !~ /^_[fg]_[0-9a-f]+$/ || length(x)!=8 || ("x"x)<("x"base) || ("x"x)>=("x"top))bad++}
    END{exit n!=1 || bad!=0 || counts["f"]!=nf || counts["g"]!=ng}'
  jq -c '{image,base,listed_functions,functions,instructions,unconverted,computed_jumps,handlers:(.handlers|length),left_out}' "$report"
done
cargo build --offline --locked --release --manifest-path "$manifest" --example ce_load
binary "$loader"
HN_CE_VERIFY_ARCHIVE="$archive" cargo run --offline --locked --release --manifest-path "$manifest" -- "$HN_CE_COLLECTION/halo1" "$build/games-prep" "$out" bloodgulch.map
# A private clone, one changed byte, and a verifier which cannot open Metal.
(
  cd "$HN_CE_FULL_ARCHIVE"
  shasum -a 256 -c SHA256SUMS
  bad=$(mktemp -d "$CARGO_TARGET_DIR/ce-refusal.XXXXXX")
  blob=$(awk '$1=="archive"{print $2}' part-7/stamp)
  [[ "$blob" == pipelines-*.mtl4archive && "$blob" != */* && -f "part-7/$blob" ]]
  cp -c ce.package "$bad/"
  cp -cR part-<0-7> "$bad/"
  blob=part-7/$blob
  "$loader" "$bad" verify-only
  perl -e 'open my $f, "+<", $ARGV[0] or die $!; read($f,my $x,1)==1 or die; seek($f,0,0) or die; print $f chr(ord($x)^1); close $f or die' "$bad/$blob"
  diffbytes=$(cmp -l "$blob" "$bad/$blob" || [[ $? == 1 ]])
  [[ $(print -r -- "$diffbytes" | awk 'END{print NR,$1}') == "1 1" ]]
  if "$loader" "$bad" verify-only > "$work/refusal.log" 2>&1; then
    print -u2 "tampered archive accepted"; exit 1
  fi
  grep -F "$blob: does not match its checksum, not opened" "$work/refusal.log"
  print "Exactly one byte changed and refused before Metal."
)
