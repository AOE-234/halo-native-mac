#!/bin/zsh
# compile_texts.zsh BUILD [h1|h2]
# Compiles the shader variants that halo1.dll or halo2.dll (the default) asks for and its own cache lacks
# (BUILD/boot-h1-h2/texts/GAME/*/ask.json, from
# the `discover` action) once, ahead of play, with the d3dcompiler_47.dll that comes with the game. That is the file the
# Windows version asks, so the result is what Windows shows. First it compiles a few variants that the game does ship
# and stops unless they come out the same.
#
# Offline tool only, like offline/hn-build/windows/ask-compiler.sh, whose private clone and sandbox it uses: no network, no
# Rosetta, no window, no game, writes only to the clone and Wine's socket folder. Nothing of it is in the app.
set -eu
B=${1:A} game=${2:-h2} here=${0:A:h}
REF=$B/step0-reference D=$B/boot-h1-h2 CC=$B/toolchain/bin/x86_64-w64-mingw32-clang
W=$D/target/compile-texts
[[ $game == h[12] ]] || exit 2
DLL="$REF/Library/Halo The Master Chief Collection/d3dcompiler_47.dll"
[[ $(shasum -a 256 "$DLL" | cut -d' ' -f1) == 8c4376413d887947468b2008de3c2fa7b8c59707881dd2589ee9f2adea7cd694 ]] || { print -u2 "not the d3dcompiler_47.dll we know"; exit 2 }
! ps -Axo comm= | grep -qE 'match\.exe|HaloCouch$' || { print -u2 "NOT RUN: Halo is running"; exit 75 }
[[ ! -e $W ]] || { print -u2 "$W exists already"; exit 2 }
mkdir -p $W/runtime
cp -cR $REF/runtime/Apple $W/runtime/Apple
S=$W/runtime/Players; cp -cR $REF/runtime/Players $S; rm "$S/Game/dosdevices/g:"
C=$S/Game/drive_c/microsoft; mkdir $C
env=(PATH=/usr/bin:/bin:/usr/sbin:/sbin LANG=en_US.UTF-8 USER=$USER HOME=$S/Home CFFIXED_USER_HOME=$S/Home TMPDIR=$S/tmp/
  WINEPREFIX=$S/Game WINEDEBUG=-all WINEARCH=win64 WINEESYNC=0 WINEFSYNC=0)
off="nsiproxy.sys,winebus.sys,wineusb.sys,winebth.sys,mscoree,mshtml,winegstreamer,winemenubuilder.exe,winebrowser.exe,winedbg.exe,winemac.drv,winecoreaudio.drv,winemetal="
box=(/usr/bin/sandbox-exec -D APP=$W/runtime/Apple -D GAMEDIR=$S -D STATE=$S -D WTMP=/private/tmp/.wine-$(id -u)
  -f "$REF/Halo Couch.app/Contents/Resources/wine.sb")
trap 'env -i $env $box $W/runtime/Apple/wine/bin/wineserver -k 2>/dev/null || true; rm -rf $W' EXIT
$CC -O1 -Wall -Werror -o $C/ms-compiler.exe $here/../hn-build/windows/ms-compiler.c
cp "$DLL" $C/
python3 -I $here/texts.py lay-out $B $C $game > $W/jobs
while IFS=$'\t' read -rA job; do # NAME PROFILE ENTRY FLAGS MACROS...
  said=$(cd $C; env -i $env "WINEDLLOVERRIDES=$off" $box $W/runtime/Apple/wine/bin/wine 'C:\microsoft\ms-compiler.exe' variant \
    $job[1].hlsl $job[2] $job[3] $job[4] $job[1].dxbc ${job[5,-1]} < /dev/null 2>/dev/null) || { print -u2 -r -- "$job: $said"; exit 1 }
  [[ ${(L)said} == *'compiler: c:\microsoft\d3dcompiler_47.dll'* ]] || { print -u2 "the wrong compiler answered: $said"; exit 1 }
done < $W/jobs
python3 -I $here/texts.py collect $B $C $game
