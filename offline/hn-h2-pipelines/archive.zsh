#!/bin/zsh
# The parent check holds a build slot. Use --exclusive for a timed load.
set -eu -o pipefail
cd ${0:A:h:h:h}
source checks/lib/common.zsh
B=${HN_BUILD:-$HOME/Desktop/Projects/halo-native/build}
H=$B/h2 T=$B/h2-3 A=$B/h2-archive
bin=$T/target/release
tool=$bin/hn-h2-pipelines
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
fresh=$PWD/tools/step0-shaders/fresh-app.sh
blocked=$PWD/tools/step0-shaders/no-compile.sb
stage=$bin/examples/stage
text=$B/games-prep/hlsl/halo2-0xb5cf50.hlsl
if [[ $1 == build ]]; then
    cargo build --release --locked --offline -p hn-build -p hn-metal --bin hn-build --example stage --features hn-build/airconv
    work=$(mktemp -d "$T/prep.XXXXXXXX")
    # Made here, and gigabytes large: it goes however this ends. What is finished has been moved out of it by then.
    trap 'rm -rf -- "$work"' EXIT
    trap 'exit 130' INT TERM HUP
    "$tool" split "$HN_COLLECTION/halo2" "$H" "$text" "$work" | tee "$T/draw.log"
    if [[ ! -e $A ]]; then
        xcrun metal-validate "$T/particles.metallib"
        dest=$work/delivery
        mkdir "$dest"
        cp "$H/pipelines.json" "$dest/"
        cp "$H/texts.bin" "$dest/startup.texts"
        for part in "$work"/shard-*(/); do
            shard=$dest/${part:t}
            mkdir "$shard"
            cp "$part/pipelines.json" "$shard/"
            "$bin/hn-build" convert "$part/render.json" "$part/render.pack" "$part/render.package" "$part/libs"
            if [[ -f $part/include-particles ]]; then
                cp "$T/particles.metallib" "$part/"
                "$tool" package "$part" "$H" "$text"
                cp "$part/halo2.package" "$shard/"
            else
                cp "$part/render.package" "$shard/halo2.package"
            fi
            n=$(jq -er '.pipelines|length|select(.>0 and .<=10000)' "$shard/pipelines.json")
            "$bin/hn-build" contains "$shard/halo2.package" "$shard/pipelines.json"
            "$bin/hn-build" archive "$shard/halo2.package" "$shard/archive" "$version"
            grep -qx "pipelines $n" "$shard/archive/stamp"
        done
        "$tool" seal "$dest" "$H" "$T/particles.metallib"
        (cd "$dest" && shasum -a 256 manifest.json pipelines.json startup.texts shard-*/*.{json,package} shard-*/archive/* > SHA256SUMS)
        [[ ! -e $A ]] && mv -n "$dest" "$A"
    fi
elif [[ $1 != load ]]; then
    exit 2
fi
"$tool" check "$A" "$H" "$T/particles.metallib"
(cd "$A" && shasum -a 256 -c SHA256SUMS)
"$stage" text "$A/startup.texts" "$text" ps_5_0
parts=("$A"/shard-*(/))
(( $#parts == $(jq '.shards|length' "$A/manifest.json") ))
for shard in $parts; do
    "$bin/hn-build" contains "$shard/halo2.package" "$shard/pipelines.json"
done
[[ $1 == load ]] || exit 0
# The app copies of this run. Their Metal caches go again, however it ends.
made=()
trap 'for one in $made; do clean_metal_cache $one; done' EXIT
for shard in $parts; do
    n=$(jq -er '.pipelines|length|select(.>0 and .<=10000)' "$shard/pipelines.json")
    out=$T/${shard:t}
    args=(load "$shard/halo2.package" "$shard/archive" "$version")
    "$stage" $args > "$out.preflight.log"
    grep -qx 'checksum confirmed' "$out.preflight.log"
    grep -q "^loaded $n of $n pipelines," "$out.preflight.log"
    app=$("$fresh" make "$T" "$stage")
    made+=("$app")
    "$fresh" run "$app" "$out" "$blocked" $args
    cat "$out.log" "$out.compiler.txt"
    grep -qx 'checksum confirmed' "$out.log"
    grep -q "^loaded $n of $n pipelines," "$out.log"
    grep -q '^Timestamp' "$out.compiles.txt"
    grep -q 'profile no-compile\.sb, exit 0$' "$out.compiler.txt"
    grep -qx 'compiles: 0' "$out.compiler.txt"
    grep -qx "bytes of GPU code in this app's Metal cache: 0 before, 0 after" "$out.compiler.txt"
done
