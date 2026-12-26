#!/bin/zsh
# Offline component check. No game, visible window or game-server access.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
cd ${0:A:h:h}
main=$(git rev-parse --path-format=absolute --git-common-dir)
build=${main:h}/build
work=$build/classic-mcc
halo="$HOME/Desktop/Projects/Halo"
src=$halo/work/rust/host/src
export PATH="$HOME/.cargo/bin:$PATH" CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=$work/target
export HN_CLASSIC_COLLECTION="$halo/Library/Halo The Master Chief Collection"
export HN_CE_COLLECTION=$HN_CLASSIC_COLLECTION HN_COLLECTION=$HN_CLASSIC_COLLECTION
export HN_CE_INVENTORY=$build/games-prep/inventory.json HN_INVENTORY=$build/games-prep/inventory.json
export HN_CE_OUTPUT=$build/h1 HN_H2_OUTPUT=$build/h2 HN_CE_SCRATCH=$CARGO_TARGET_DIR
export HN_TESS=$build/h2/tessellation.json HN_H2_ARCHIVE=$build/h2-archive
export HN_PARTICLES=$build/h2/particles.metallib
export HN_PARTICLES_SHA=5c3170e11b82cd9c7dd25c352bb91b1005c3b0cd9966287132ce73c5a9c09db3
export RUST_MIN_STACK=8388608
before=$(reports)
(( $(df -k "$build" | awk 'END{print $4}') >= 104857600 ))
mkdir -p "$work"
clone_warm "$build/warm-target" "$CARGO_TARGET_DIR"
print "Base $(git rev-parse HEAD), $(cargo -V)"
# The referee's copy adds deterministic seed and capture arguments.
# Require the production builder to be identical after undoing that seed edit.
perl -0777 -pe 's/opt\.set\(\s*0x50,\s*if s\.seed != 0 \{\s*s\.seed\s*\} else \{\s*\(unsafe \{ GetTickCount64\(\) \}\) \| 1u64\s*\},\s*\);/opt.set(0x50, unsafe { GetTickCount64() } | 1u64);/ or die "unexpected seed code"' referee/host/src/engine.rs | cmp - "$src/engine.rs"
cmp "$src/controller_map.rs" referee/host/src/controller_map.rs
diff "$src/options.rs" referee/host/src/options.rs > "$CARGO_TARGET_DIR/options.diff" || [[ $? == 1 ]]
if grep -q '^<' "$CARGO_TARGET_DIR/options.diff"; then print -u2 "reference lost original settings"; exit 1; fi
# Check the shared host and the classic extension against the live slot list.
perl -0777 -e '
    my $orig = <>;
    my $common = <>;
    my ($table) = $common =~ /const HOST:.*?= \&\[(.*?)\];/s or die "missing host";
    my @shared = $table =~ /\((\d+),/g;
    die "event interface" unless $common =~ /const EVENTS:.*?\(147, guid\)/s && $orig =~ /ev.methods\[147\] = guid/;
    my @actual = sort {$a <=> $b} (@shared, 30,41,42,43,48,116);
    my @wanted = sort {$a <=> $b} ($orig =~ /(\d+)=>/g);
    die "slot mismatch" unless "@actual" eq "@wanted" && @shared == 27;
    print "27 common entries + CE 5 / Halo 2 6 extra entries, events GUID at 147\n";
' "$src/callbacks.rs" crates/hn-mcc/src/callbacks.rs
for game in halo1 halo2; do
    for rule in 01_slayer 02_team_slayer; do
        name=game_variants/$rule.bin
        preset=$HN_CLASSIC_COLLECTION/$game/$name
        [[ -s $preset ]]
        prefix=$(awk -F '\t' -v file=$name '$1==file {print $5}' "$halo/work/catalog/$game.tsv")
        [[ ${#prefix} == 96 && $prefix == $(xxd -p -c48 -l48 "$preset") ]]
    done
done
print "Original host, maps of controls and four rule prefixes confirmed."
members=(--package hn-h1 --package hn-h2)
cargo test $members --locked -- --show-output | tee "$CARGO_TARGET_DIR/results" | awk '/^test |bytes matched|^failures:/{print}'
for game in halo1 halo2; do
    for preset in '1 1' '1 2' '3 2' '3 3' '3 4'; do
        grep -Fxq "$game mode ${preset}p: 180016 bytes matched" "$CARGO_TARGET_DIR/results"
    done
done
[[ $(grep -c '^test classic_tests::solo_multiplayer ... ok$' "$CARGO_TARGET_DIR/results") == 2 ]]
cargo clippy $members --locked --all-targets -- -D warnings
cargo fmt $members --check
rustfmt --edition 2024 --check --config skip_children=true crates/hn-h1/tests/support/compare.rs
# Inspect exactly the libraries and tests produced for this run, not a stale clone.
cargo test $members --locked --no-run --message-format=json |
    jq -r 'select(.reason=="compiler-artifact" and (.target.name=="hn_h1" or .target.name=="hn_h2" or .target.name=="guest")) | (.executable // empty), (.filenames[] | select(endswith(".rlib")))' |
    sort -u > "$CARGO_TARGET_DIR/inspect"
[[ $(grep -c '\.rlib$' "$CARGO_TARGET_DIR/inspect") == 2 ]]
[[ $(grep -vc '\.rlib$' "$CARGO_TARGET_DIR/inspect") == 3 ]]
while IFS= read -r file; do
    nm -u "$file" > "$CARGO_TARGET_DIR/undefined"
    [[ -s $CARGO_TARGET_DIR/undefined ]]
    # Programs only: a Rust library names the standard library's networking whether or not anything is linked from it.
    if [[ $file == *.rlib ]]; then
      if grep -E ' _+(socket|connect)(\$.*)?$' "$CARGO_TARGET_DIR/undefined"; then exit 1; fi
    else
      no_network "$file" || exit 1
    fi
    print "nm -u ${file:t}: no way to the network"
done < "$CARGO_TARGET_DIR/inspect"
cargo tree $members --locked --target all -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' |
    sort -u | awk -F'|' 'NF && $1 !~ /^hn-/ {if ($2 ~ /GPL/ || $2 !~ /MIT|Apache-2.0/) {print; bad=1} n++} END{print n,"external dependencies checked"; exit bad || !n}'
print '0 GPL/LGPL'
python3 tools/halo3-only/scan.py .
after=$(reports)
if [[ "$before" != "$after" ]]; then diff <(print -r -- "$before") <(print -r -- "$after"); exit 1; fi
print "$(grep -c '^test .* ok$' "$CARGO_TARGET_DIR/results") tests, 10 matching blocks with a test engine, 0 new crash reports. No game launched."
