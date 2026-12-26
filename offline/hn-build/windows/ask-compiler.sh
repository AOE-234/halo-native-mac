#!/bin/zsh
# ask-compiler.sh WORK_DIR PACK HLSL_DIR
# Asks Microsoft's own d3dcompiler_47.dll (from the game's folder) about every shader in PACK, and compiles the fixed
# texts in HLSL_DIR twice: with Microsoft's compiler and with the one today's app uses.
# Writes WORK_DIR/reflect/N.txt, WORK_DIR/texts-microsoft/*.dxbc and WORK_DIR/texts-today/*.dxbc.
#
# Test tool only. It runs in a private clone of the reference copy of today's app, inside that app's own sandbox: no
# network, no Rosetta, writes only to the clone and Wine's socket folder. No window, no sound, no game.
set -eu
W=${1:A} PACK=${2:A} TEXTS=${3:A} here=${0:A:h}
main=${here:h:h:h}; main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
REF=$main/build/step0-reference CC=$main/build/toolchain/bin/x86_64-w64-mingw32-clang PARTS=${PARTS:-6}
DLL="$HOME/Desktop/Projects/Halo/Library/Halo The Master Chief Collection/d3dcompiler_47.dll"
[[ $(shasum -a 256 "$DLL" | cut -d' ' -f1) == 8c4376413d887947468b2008de3c2fa7b8c59707881dd2589ee9f2adea7cd694 ]] || { print -u2 "not the d3dcompiler_47.dll we know"; exit 2 }
! ps -Axo comm= | grep -qE 'match\.exe|HaloCouch$' || { print -u2 "NOT RUN: Halo is running"; exit 75 }
[[ ! -e $W/runtime ]] || { print -u2 "$W/runtime exists already"; exit 2 }
mkdir -p $W/reflect $W/texts-microsoft $W/texts-today $W/runtime
cp -cR $REF/runtime/Apple $W/runtime/Apple
S=$W/runtime/Players; cp -cR $REF/runtime/Players $S; rm "$S/Game/dosdevices/g:"
# The runtime takes a DLL that lies beside the program first, and its own if there is none.
C=$S/Game/drive_c/microsoft T=$S/Game/drive_c/today; mkdir $C $T
$CC -O1 -Wall -Werror -o $C/ms-compiler.exe $here/ms-compiler.c
cp $C/ms-compiler.exe $T/; cp "$DLL" $C/; cp $TEXTS/*.hlsl $C/; cp $TEXTS/*.hlsl $T/
python3 -I - $PACK $C $PARTS <<'P'
import struct, sys
raw, parts = open(sys.argv[1], "rb").read(), int(sys.argv[3])
out, at, n = [open(f"{sys.argv[2]}/{i}.pack", "wb") for i in range(parts)], 0, 0
while at < len(raw):
    size = 4 + struct.unpack_from("<I", raw, at)[0]
    out[n % parts].write(raw[at : at + size])
    at, n = at + size, n + 1
P
env=(PATH=/usr/bin:/bin:/usr/sbin:/sbin LANG=en_US.UTF-8 USER=$USER HOME=$S/Home CFFIXED_USER_HOME=$S/Home TMPDIR=$S/tmp/
  WINEPREFIX=$S/Game WINEDEBUG=-all WINEARCH=win64 WINEESYNC=0 WINEFSYNC=0)
off="nsiproxy.sys,winebus.sys,wineusb.sys,winebth.sys,mscoree,mshtml,winegstreamer,winemenubuilder.exe,winebrowser.exe,winedbg.exe,winemac.drv,winecoreaudio.drv,winemetal="
box=(/usr/bin/sandbox-exec -D APP=$W/runtime/Apple -D GAMEDIR=$S -D STATE=$S -D WTMP=/private/tmp/.wine-$(id -u)
  -f "$REF/Halo Couch.app/Contents/Resources/wine.sb")
ask() { # microsoft or today, then the arguments. Fails unless the right compiler answered.
  local dir=$S/Game/drive_c/$1 want='C:\microsoft\' said
  [[ $1 == today ]] && want='C:\windows\system32\'
  said=$(cd $dir; env -i $env "WINEDLLOVERRIDES=$off" $box $W/runtime/Apple/wine/bin/wine "C:\\$1\\ms-compiler.exe" ${@:2} \
    < /dev/null 2>/dev/null) || { print -r -- "$said"; return 1 }
  print -r -- "$said"
  [[ ${(L)said} == *"compiler: ${(L)want}d3dcompiler_47.dll"* ]] || { print "the wrong compiler answered"; return 1 }
}
bad=0; pids=()
trap 'env -i $env $box $W/runtime/Apple/wine/bin/wineserver -k 2>/dev/null || true; rm -rf $W/runtime' EXIT
for text in $TEXTS/*.hlsl; do
  name=${text:t:r}
  ask microsoft compile $name.hlsl ${name%%-*} $name.dxbc || bad=1
  ask today compile $name.hlsl ${name%%-*} $name.dxbc || bad=1
done
for i in {0..$((PARTS - 1))}; do ask microsoft reflect $i.pack $i.txt & pids+=($!); done
for p in $pids; do wait $p || bad=1; done
for i in {0..$((PARTS - 1))}; do mv $C/$i.txt $W/reflect/; done
mv $C/*.dxbc $W/texts-microsoft/; mv $T/*.dxbc $W/texts-today/
exit $bad
