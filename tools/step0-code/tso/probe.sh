#!/bin/zsh
# Asks macOS for the chip's Intel memory order from ordinary programs, which simply get "no".
# The versions signed WITH the entitlement are never launched here: macOS kills them at start, and
# the project rule is that nothing expected to be killed or to crash is run.
# They were launched once each before that rule; build/step0-code/logs/tso-permission.log has the result.
here=${0:A:h}; out=${1:?output folder}; mkdir -p $out
for v in plain adhoc; do
  clang -arch arm64 -O1 $here/tso_probe.c -o $out/probe-$v || exit 2
done
codesign -f -s - $out/probe-adhoc 2>&1
for v in plain adhoc; do echo "== $v"; $out/probe-$v; echo "exit status: $?"; done
