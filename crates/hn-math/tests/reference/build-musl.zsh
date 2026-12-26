#!/bin/zsh
# Compiles musl 1.2.3's own C of the 22 functions, for comparison only. Nothing of it goes into the app.
# usage: build-musl.zsh MUSL_SOURCE OUT_PROGRAM [CLANG_FLAG...]
set -eu
here=${0:A:h}; musl=${1:A}; out=$2; shift 2
work=$(mktemp -d); trap 'rm -rf $work' EXIT
touch $work/features.h $work/endian.h # musl's own would replace the system's; `hidden` is in musl-names.h
files=(acosf asinf atan2f atanf ceilf cosf expf floor floorf fmod fmodf ldexp scalbn log log_data log10f logf logf_data
  pow pow_data powf powf_data exp_data exp2f_data sin sinf sqrt sqrtf sqrt_data tanf __cos __cosdf __rem_pio2
  __rem_pio2_large __rem_pio2f __sin __sindf __tandf __math_divzero __math_divzerof __math_invalid __math_invalidf
  __math_oflow __math_oflowf __math_uflow __math_uflowf __math_xflow __math_xflowf)
# -O2 and clang's normal rule for fused steps (within one statement), as for today's app.
for f in $files; do
  xcrun clang -arch arm64 -std=c99 -O2 -ffp-contract=on -fno-builtin -w "$@" -include $here/musl-names.h \
    -I$work -I$musl/src/internal -I$musl/arch/aarch64 -c $musl/src/math/$f.c -o $work/$f.o &
done
wait
xcrun clang -arch arm64 -O2 -fno-builtin -Wall -Wno-incompatible-library-redeclaration -Werror $here/musl.c $work/*.o -o $out
