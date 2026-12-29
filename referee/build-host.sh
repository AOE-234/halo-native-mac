#!/bin/zsh
# Build the referee's instrumented match host (Windows ARM64EC) offline.
# Writes only inside build/step0-reference. Reads Halo Couch's toolchain.
set -eu
here=${0:A:h}
halo="$HOME/Desktop/Projects/Halo"
out=$HOME/Desktop/Projects/halo-native/build/step0-reference
tc="$halo/work/toolchain"
lib="$tc/aarch64-w64-mingw32/lib"
sdk="$out/sdk"
imports="$sdk/arm64ec-imports"
lock="$HOME/bin/build-lock.zsh"
[[ -d $out/runtime ]] || { print -u2 "No private copy at $out"; exit 1 }
for n in kernel32 ntdll userenv ws2_32 dbghelp synchronization msvcrt; do
  cmp -s "$lib/lib$n.a" "$imports/$n.lib" || cp "$lib/lib$n.a" "$imports/$n.lib"
done
s="$tc/lib/clang/23/lib/windows/libclang_rt.builtins-aarch64.a"
cmp -s "$s" "$imports/softintrin.lib" || cp "$s" "$imports/softintrin.lib"
flags=(--sysroot=$sdk "-Lnative=$imports" -Clink-arg=/stack:16777216 -Clink-arg=-lldmingw "-Clink-arg=$out/compat/arm/typeinfo.o")
for n in crt2.o crtbegin.o libmingw32.a libunwind.a libmoldname.a libmingwex.a libmsvcrt.a libadvapi32.a libshell32.a libuser32.a libkernel32.a libucrt.a libvcruntime140.a crtend.o; do
  flags+="-Clink-arg=$lib/$n"
done
export PATH="$HOME/.cargo/bin:$PATH" RUSTC_WRAPPER="" CARGO_NET_OFFLINE=true
target=${HALO_HOST_TARGET:-$out/target} # another folder keeps the host that made the recordings
export CARGO_TARGET_DIR="$target" CARGO_TARGET_ARM64EC_PC_WINDOWS_MSVC_LINKER="$tc/bin/lld-link"
export CARGO_ENCODED_RUSTFLAGS="${(pj:\x1f:)flags}"
if [[ ${1:-build} == build ]]; then gate=("$lock" --slot --max 2 --wait 3600 --); else gate=(); export CARGO_BUILD_JOBS=1; fi
$gate cargo ${1:-build} --manifest-path "$here/host/Cargo.toml" --locked --offline --release --target arm64ec-pc-windows-msvc
exe="$target/arm64ec-pc-windows-msvc/release/match.exe"
[[ ${1:-build} == build ]] && shasum -a 256 "$exe"
