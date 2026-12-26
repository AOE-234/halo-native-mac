#!/bin/zsh
# usage: run_couch.sh BUILD SAMPLES TAG [CASES]   Runs the cases in the private copy of Halo Couch (silent, sandboxed, no game):
#   the original Intel code through its translator, with the chip's Intel order (as shipped) and without,
#   then our converted code inside its signed loader.
B=$1; N=$2; TAG=$3; C=$B/couch; P=$C/runtime/Players; A=$C/runtime/Apple; T=$P/bench
[[ $C == */build/step0-code/couch ]] || { echo "refusing: not the private copy"; exit 2; }
mkdir -p $T $A/Bench/aarch64-unix
cp -c ${4:-$B/bench/cases.bin} $T/cases.bin; cp $B/bench/bench.exe $B/bench/load_library.exe $P/Game/drive_c/Couch/
cp $B/bench/step0.so $A/Bench/aarch64-unix/
wine() {  # extra VAR=value settings, then --, then the Windows program and its arguments
  local extra=(); while [[ $1 != -- ]]; do extra+=$1; shift; done; shift
  (cd $C && /usr/bin/env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin LANG=en_US.UTF-8 USER=$USER LOGNAME=$USER HOME=$P/Home CFFIXED_USER_HOME=$P/Home \
    TMPDIR=$P/tmp/ WINEPREFIX=$P/Game WINEDEBUG=-all WINEARCH=win64 WINEDLLPATH=$A/Bench:$A/Quiet \
    WINEDLLOVERRIDES="nsiproxy.sys,winebus.sys,wineusb.sys,winebth.sys,mscoree,mshtml,winegstreamer,winemenubuilder.exe,winebrowser.exe,winedbg.exe=;dxgi,d3d11,d3d10core,winemetal=b;user32=n,b" \
    WINEESYNC=0 WINEFSYNC=0 $extra /usr/bin/sandbox-exec -D APP=$A -D GAMEDIR=$C/no-game -D STATE=$P -D WTMP=/private/tmp/.wine-$UID \
    -f "$C/Halo Couch.app/Contents/Resources/wine.sb" $A/wine/bin/wine "$@")
}
[[ -e $P/Game/dosdevices/t: ]] || ln -s ../../bench "$P/Game/dosdevices/t:"
wine -- 'C:\Couch\bench.exe' 'T:\cases.bin' "T:\\fex-$TAG.csv" $N couch_as_shipped; echo "translator, as shipped: exit $?"
wine FEX_HARDWARE_TSO=0 -- 'C:\Couch\bench.exe' 'T:\cases.bin' "T:\\fex-soft-$TAG.csv" $N couch_switch_off; echo "translator, switch off: exit $?"
wine STEP0_CASES=$T/cases.bin STEP0_OUT=$T/loader-$TAG.csv STEP0_SAMPLES=$N ${4:+STEP0_WRONG=$T/wrong-$TAG.bin} -- 'C:\Couch\load_library.exe'; echo "our code in the loader: exit $?"
mkdir -p $B/results; cp $T/*-$TAG.csv $B/results/
