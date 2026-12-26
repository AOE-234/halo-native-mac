#!/bin/zsh
# setup.sh OUT_DIR: fetch and build the converter at fixed versions, all inside OUT_DIR/vendor.
# Installs nothing system-wide. Run it through build-lock.zsh.
#   DXMT  v0.80  589adb780354b461645b29999cefaf533594ee99  (last MIT release; later ones are LGPL)
#   LLVM  15.0.7 8dfdcc7b7bf66834a761bd8de445840ef68e4d1a
#   meson 1.9.1, run by uvx from its cache
set -eu
V="${1:?usage: setup.sh OUT_DIR}/vendor"
J="${CARGO_BUILD_JOBS:-12}"
mkdir -p "$V"

pin() { # folder, commit
  [[ "$(git -C "$1" rev-parse HEAD)" == "$2" ]] || { print -u2 "STOPPED: $1 is not at $2"; exit 2 }
}

if [[ ! -d "$V/llvm-project" ]]; then
  git clone -q --depth 1 --filter=blob:none --sparse --branch llvmorg-15.0.7 \
    https://github.com/llvm/llvm-project.git "$V/llvm-project"
  git -C "$V/llvm-project" sparse-checkout set llvm cmake third-party
fi
pin "$V/llvm-project" 8dfdcc7b7bf66834a761bd8de445840ef68e4d1a
if [[ ! -d "$V/llvm/lib/cmake" ]]; then
  cmake -B "$V/llvm-build" -S "$V/llvm-project/llvm" -G Ninja \
    -DCMAKE_INSTALL_PREFIX="$V/llvm" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 -DLLVM_HOST_TRIPLE=arm64-apple-darwin \
    -DLLVM_TARGETS_TO_BUILD="" -DLLVM_BUILD_TOOLS=Off -DLLVM_ENABLE_ASSERTIONS=Off \
    -DLLVM_ENABLE_ZSTD=Off -DLLVM_ENABLE_ZLIB=Off -DLLVM_ENABLE_LIBXML2=Off -DLLVM_ENABLE_TERMINFO=Off \
    -DLLVM_INCLUDE_TESTS=Off -DLLVM_INCLUDE_BENCHMARKS=Off -DLLVM_INCLUDE_EXAMPLES=Off \
    -DLLVM_INCLUDE_DOCS=Off -DCMAKE_POLICY_VERSION_MINIMUM=3.5
  cmake --build "$V/llvm-build" -j "$J"
  cmake --install "$V/llvm-build"
fi

if [[ ! -d "$V/dxmt" ]]; then
  git clone -q https://github.com/3Shain/dxmt "$V/dxmt"
  git -C "$V/dxmt" checkout -q 589adb780354b461645b29999cefaf533594ee99
  git -C "$V/dxmt" submodule update --init --depth 1 include/native/directx
fi
pin "$V/dxmt" 589adb780354b461645b29999cefaf533594ee99
# Xcode 27.3 added an argument to a private Metal builtin this file calls. The public call does the
# same. Tessellation only; Halo 3 has none.
perl -pi -e 's/__metal_atomic_fetch_add_explicit\(out_count, 1, int\(memory_order_relaxed\), __METAL_MEMORY_SCOPE_THREADGROUP__\)/atomic_fetch_add_explicit((threadgroup atomic_int *)out_count, 1, memory_order_relaxed)/' \
  "$V/dxmt/src/airconv/shaders/air_tessellation.metal"

# b_ndebug=false keeps airconv's asserts: without them an unsupported shader converts to a wrong one.
cd "$V/dxmt"
[[ -d "$V/airconv-build/meson-info" ]] || uvx --from meson==1.9.1 meson setup \
  -Dnative_llvm_path="$V/llvm" --buildtype release -Db_ndebug=false "$V/airconv-build"
ninja -j "$J" -C "$V/airconv-build" src/airconv/darwin/libairconv.a \
  libs/DXBCParser/libDXBCParserNative.a src/airconv/darwin/airconv
file "$V/airconv-build/src/airconv/darwin/airconv"
