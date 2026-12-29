#!/bin/zsh
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
lock="$HOME/bin/build-lock.zsh"
if [[ -z ${HN_HAS_SLOT:-} ]]; then
  exec "$lock" --slot --max 3 --wait 3600 -- env HN_HAS_SLOT=1 ${0:A} "$@"
fi
cd ${0:A:h:h}
before=$(reports)
export PATH="$HOME/.cargo/bin:$PATH"
B=${HN_BUILD:-$HOME/Desktop/Projects/halo-native/build}
H=$B/h2
T=$B/h2-3
export CARGO_TARGET_DIR=$T/target CARGO_BUILD_JOBS=9 CARGO_NET_OFFLINE=true
source offline/hn-build/airconv/env.zsh $B
export HN_COLLECTION="$B/step0-reference/Library/Halo The Master Chief Collection"
export HN_INVENTORY="$B/games-prep/inventory.json"
[[ $(df -k . | awk 'END {print $4}') -ge 104857600 ]] || exit 1
mkdir -p "$T"
clone_warm "$B/warm-target" "$CARGO_TARGET_DIR"
cargo build --release --locked --offline --package hn-h2-pipelines
if [[ ${1:-} == --build-tool ]]; then
    print "Built offline tool only. Checks have not run."
    exit 0
fi
export HN_PARTICLES="$T/particles.metallib" HN_TESS="$H/tessellation.json"
export HN_H2_OUTPUT=$H HN_H2_AUDIT=$T
[[ -s "$HN_TESS" && -s "$HN_INVENTORY" && -s "$H/airconv.pack" ]]
xcrun metal -std=metal4.0 -o "$HN_PARTICLES" crates/hn-h2/src/particles.metal
# The kernel that play uses (docs/tried.md). The older one above is compiled only because the sealed archive holds it.
xcrun metal -std=metal4.0 -o "$T/lit_particles.metallib" offline/hn-h2-pipelines/src/lit_particles.metal
xcrun metal-validate "$T/lit_particles.metallib"
export HN_PARTICLES_SHA=$(shasum -a 256 "$HN_PARTICLES" | awk '{print $1}')
inspect_binary(){
    local binary=$1 linked symbols
    [[ $(lipo -archs "$binary") == arm64 ]]
    linked=$(otool -L "$binary")
    print -r -- "$linked"
    print -r -- "$linked" | awk 'NR>1 && $1 !~ /^\/(System\/Library|usr\/lib)\// {exit 1}'
    if ! no_network "$binary"; then
        print -u2 "network reference in $binary";return 1
    fi
}
tool=$CARGO_TARGET_DIR/release/hn-h2-pipelines
inspect_binary "$tool"
"$tool" verify "$HN_COLLECTION/halo2" "$H" "$B/games-prep/hlsl/halo2-0xb5cf50.hlsl"
offline/hn-h2-pipelines/archive.zsh build
inspect_binary "$CARGO_TARGET_DIR/release/examples/stage"
export HN_H2_ARCHIVE=$B/h2-archive
cargo metadata --locked --offline --format-version 1 | jq -e '
    all(.packages[]; if .source == null then (.name|startswith("hn-"))
    else (.license!=null and (.license|test("GPL";"i")|not)) end)' >/dev/null
members=(--package hn-h2 --package hn-h2-pipelines)
cargo test --locked --offline $members -- --include-ignored --nocapture
cargo clippy --locked --offline $members --all-targets -- -D warnings
for member in hn-h2 hn-h2-pipelines; do
    exe=$(cargo test --locked --offline --package "$member" --no-run --message-format=json |
        jq -r 'select(.executable != null) | .executable')
    # The test programs and the examples: hn-h2-pipelines has one of each.
    [[ -n $exe ]]
    for one in "${(@f)exe}"; do inspect_binary "$one"; done
    if [[ $member == hn-h2 ]]; then
        for stop in network tessellation; do
            result=0
            message=$(HN_H2_REFUSE=$stop "$exe" --exact refusal --nocapture 2>&1) || result=$?
            [[ $result == 70 && "$message" == *"stop 70:"* ]]
            if [[ $stop == network ]]; then
                [[ "$message" == *"ws2_32.dll!WSAConnect"* ]]
            else
                [[ "$message" == *"unsupported Halo 2 hull"* ]]
            fi
            print -r -- "$message"
        done
    fi
done
objs=$B/h2-objs/slots10-14-16
typeset -A bases=(halo2 0x5a0050000000 mopp 0x5a0070000000 mss64 0x5a0078000000 mss64dsp.flt 0x5a0080000000)
for name in halo2 mopp mss64 mss64dsp.flt; do
    file="$objs/lib$name.a"
    [[ $(lipo -archs "$file") == arm64 ]]
    count=$(ar t "$file" | awk '/\.o$/ {n++} END{print n}')
    jq -e --argjson n "$count" --arg b "$bases[$name]" '.base==$b and .files==$n and .unconverted==0 and (.untraced_jumps|length)==0 and (.left_out|length)==0' "$objs/lib$name.manifest.json" >/dev/null
    no_network "$file" || exit 1
    shasum -a 256 "$file"
done
# Check actual Mach-O names across all current engines, including the converted
# entry points. Each image's numeric function suffix includes its guest slot.
all=("$B"/{h3,shared,odst,reach,h4,gh}-objs/*.a "$B"/h1-objs/slots11-13/*.a "$objs"/*.a)
(( $#all == 17 ))
# Link every archive member, even those that no title starts here. The linker
# coalesces weak C++ exception type metadata shared within Halo 3.
xcrun ld -arch arm64 -r -platform_version macos $(sw_vers -productVersion) $(xcrun --show-sdk-version) -all_load $all -o "$T/all-titles.o"
nm "$T/all-titles.o" | awk '$3 ~ /^_hn_converted_/ {print $3}' | tee "$T/link.log"
(( $(wc -l < "$T/link.log") == 17 ))
nm -gUm $all | awk '/ external / && !/ weak / {print $NF}'  | LC_ALL=C sort > "$T/linked.names"
uniq -d "$T/linked.names" > "$T/repeated.names"
[[ ! -s "$T/repeated.names" ]] || { head "$T/repeated.names"; exit 1; }
[[ $(grep -c '^_hn_converted_' "$T/linked.names") == 17 ]]
print "17 images across seven titles, linked with no duplicate strong globals"
offline/hn-h2-pipelines/archive.zsh load
grep -q 'MIT License' "$B/step0-shaders/vendor/dxmt/LICENSE"
ruff check --no-cache offline/hn-h2-pipelines/h2lift.py
ty check --extra-search-path convert offline/hn-h2-pipelines/h2lift.py
after=$(reports)
[[ "$before" == "$after" ]] || { print -u2 'Diagnostic report inventory changed, inspect before sign-off'; exit 1; }
print 'H2 software checks passed. No socket/connect, GPL/LGPL dependencies, non-system dylibs or new crash reports. No live match checked.'
