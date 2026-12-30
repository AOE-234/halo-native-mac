#!/bin/zsh
# Makes `Halo Native.app` from a built program: bundle.zsh PROGRAM ARCHIVE FONTS APP [MENU COLLECTION]
#   PROGRAM  target/release/hn-app, built with HN_GAME_LIBS (see build.rs)
#   ARCHIVE  the main project's build folder: every game that PROGRAM has gets its own pipelines from GAME-archive there.
#            Or Halo 3's alone, the folder with halo3.package, startup.texts and archive/ (checks/P2.7.zsh)
#   FONTS    a folder with the four fonts of the letters pages
#   APP      where to make it; it must not exist yet
#   MENU     Halo Couch's build folder, for the menu: Content.json, Assets and Fonts. Without it a double
#            click has nothing to show, which is enough for the checks that start a match by its words.
#   COLLECTION  the player's collection. The app is told where it is, and only reads it.
# The result holds converted game code and pictures of the game's shaders: it never goes into git or off this Mac.
emulate -L zsh
set -euo pipefail
[[ $# == 4 || $# == 6 ]] || { print -u2 "usage: bundle.zsh PROGRAM ARCHIVE FONTS APP [MENU COLLECTION]"; exit 2 }
program=$1 archive=$2 fonts=$3 app=$4 menu=${5:-} collection=${6:-}
root=${0:A:h:h:h}
[[ ! -e $app ]] || { print -u2 "$app is there already"; exit 2 }
if [[ -n $menu ]]; then
  icon=$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)/../build/icon-round-2/b.icns
  [[ -s "$icon" ]] || { print -u2 "Missing gold Halo icon: $icon"; exit 1; }
fi
version=$($program --version)
version=${version##* }
mkdir -p $app/Contents/{MacOS,Resources/Pipelines,Resources/Fonts}
cp -c $program "$app/Contents/MacOS/Halo Native"
strip -x "$app/Contents/MacOS/Halo Native"
pipelines=$app/Contents/Resources/Pipelines
linked=()
if [[ -f $archive/halo3.package ]]; then
  linked+=(halo3)
  cp -c $archive/halo3.package $archive/startup.texts $pipelines/
  cp -cR $archive/archive $pipelines/
else
  names=(halo1 h1 halo2 h2 groundhog gh halo3 halo3 halo3odst odst haloreach reach halo4 h4)
  symbols=$(nm -gUj $program)
  # ld can localize engine data (five of seven in the current release).
  # Fall back to unsorted defined names if the public set is incomplete.
  for engine short in $names; do
    if ! print -r -- $symbols | grep -Fx "_hn_converted_$engine" > /dev/null; then
      symbols=$(nm -Ujp $program | grep '^_hn_converted_' || true)
      break
    fi
  done
  for engine short in $names; do
    from=$archive/$short-archive to=$pipelines/$engine
    print -r -- $symbols | grep -Fx "_hn_converted_$engine" > /dev/null || { print "without $engine"; continue }
    linked+=($engine)
    typeset -A made=()
    # Halo 1 and 2: `played` has everything, and its last part what is still of use of their first lists. The list
    # builders give the reason for every other one of those (offline/hn-h2-pipelines/src/first.rs; R14-05, N14-01).
    # Without `played` nothing is left out, and the app says what is missing.
    first=()
    [[ $engine != halo[12] || ! -f $from/played/manifest.json ]] || first=($from/(part|shard)-* $from/manifest.json)
    # Not the lists and proofs of the build, nor the whole list in one package from before it was cut into pieces.
    for file in $from/**/*(.); do
      (( ! ${first[(I)$file|${file:h}|${file:h:h}]} )) || continue
      case ${file:t} in
        (pipelines.json|asked.json) continue ;;
        (*.mtl4archive) [[ ${file:h:t} == archive ]] || continue ;;
        (list.json|evidence.json|SHA256SUMS) continue ;;
        (*.package) [[ ${file:h} != $from || ! -f $from/manifest.json ]] || continue ;;
      esac
      part=${file#$from/}
      if [[ -z ${made[${part:h}]:-} ]]; then
        mkdir -p $to/${part:h}
        made[${part:h}]=1
      fi
      cp -c $file $to/$part
    done
  done
  (( $#linked )) || { print -u2 "no linked game in $program"; exit 1 }
  # Verify the source-only lists before omitting them. Schema 2 checks the
  # package's embedded body sum against the manifest, after checking it here
  # against the original whole-file sum. Nothing in the build tree changes.
  python3 -I - $archive $pipelines $names <<'PACK'
import hashlib
import json
import sys
from pathlib import Path

source, bundle = map(Path, sys.argv[1:3])
for game, short in zip(sys.argv[3::2], sys.argv[4::2]):
    for manifest in (bundle / game).rglob("manifest.json"):
        data = json.loads(manifest.read_bytes())
        if data["schema"] != 1:
            raise ValueError(f"unexpected schema in {manifest}")
        for shard in data["shards"]:
            name = shard.get("dir", shard.get("directory"))
            folder = manifest.parent / name
            if folder.resolve().parent != manifest.parent.resolve():
                raise ValueError(f"invalid shard in {manifest}")
            package, = folder.glob("*.package")
            sums = shard["sha256"]
            if isinstance(sums, dict):
                if "pipelines.json" in sums:
                    proof = source / (short + "-archive") / folder.relative_to(bundle / game) / "pipelines.json"
                    if hashlib.sha256(proof.read_bytes()).hexdigest() != sums.pop("pipelines.json"):
                        raise ValueError(f"bad list {proof}")
                key = package.name
            else:
                sums, key = shard, "package_sha256"
            raw = package.read_bytes()
            if hashlib.sha256(raw).hexdigest() != sums[key] or raw[:8] != b"HNSHADE1":
                raise ValueError(f"bad package {package}")
            body = hashlib.sha256(memoryview(raw)[40:]).digest()
            if body != raw[8:40]:
                raise ValueError(f"bad body {package}")
            sums[key] = body.hex()
        data["schema"] = 2
        manifest.write_text(json.dumps(data, separators=(",", ":")))
PACK
fi
# Where each pipeline is, so that a match need not look through all of them.
if [[ -f $archive/halo3.package ]]; then $program index $pipelines
else for engine in $linked; do $program index $pipelines/$engine; done; fi
for font in Eurostile TVNord TVNordBold Mono; do cp -c $fonts/$font.ttf $app/Contents/Resources/Fonts/; done
if [[ -n $menu ]]; then
  found=0
  for engine in $linked; do
    if [[ -f $collection/$engine/$engine.dll ]]; then found=1; break; fi
  done
  (( found )) || { print -u2 "no linked game in $collection"; exit 1 }
  cp -c $menu/Content.json $app/Contents/Resources/
  cp -c "$icon" $app/Contents/Resources/Game.icns
  # Leave the old overhead map diagrams in the source collection.
  mkdir "$app/Contents/Resources/Assets"
  (setopt extendedglob
   cp -cR "$menu"/Assets/^diagram-*.png "$app/Contents/Resources/Assets/")
  uv run --offline --quiet --no-project --with numpy==2.6.0 --with pillow==13.0.0 --with opencv-python-headless==5.1.0.95 \
    python $root/tools/lobby-art/pictures.py $collection $menu/Content.json $app/Contents/Resources/Assets
  zsh $root/tools/lobby-art/controllers.zsh $app/Contents/Resources
  # Only link files within this new bundle. Match every byte, skip symbolic links.
  python3 -I - $app/Contents/Resources/Assets <<'ASSETS'
import os
import sys
from pathlib import Path

assets = Path(sys.argv[1])
by_size = {}
if not assets.is_symlink():
    for png in assets.rglob("*.png"):
        if png.is_symlink() or not png.is_file():
            continue
        peers = by_size.setdefault(png.stat().st_size, [])
        same = next((p for p in peers if p.read_bytes() == png.read_bytes()), None)
        if same is None:
            peers.append(png)
        elif not same.samefile(png):
            # An atomic replacement, only after the new hard link succeeds.
            link = png.with_suffix(".png.link")
            os.link(same, link)
            link.replace(png)
ASSETS
  for font in Blender BlenderThick; do cp -c $menu/Fonts/$font.ttf $app/Contents/Resources/Fonts/; done
  print -r -- $collection > $app/Contents/Resources/Collection.txt
fi
# What others wrote, and the full text of each licence, from the sources that were built.
cp $root/NOTICES.md $app/Contents/Resources/
mkdir $app/Contents/Resources/Licences
CARGO_NET_OFFLINE=true cargo metadata --manifest-path $root/Cargo.toml --locked --format-version 1 --filter-platform aarch64-apple-darwin |
  python3 -I $root/crates/hn-app/licences.py $app/Contents/Resources/Licences
# And of what others wrote inside our own parts.
cp $root/crates/hn-math/LICENSE-musl $app/Contents/Resources/Licences/hn-math-musl-and-Sun.txt
cp $root/crates/hn-win32/c/LICENSE $app/Contents/Resources/Licences/hn-win32-decanter.txt
cp $root/crates/hn-input/NOTICE.md $app/Contents/Resources/Licences/hn-input-notice.txt
cp $root/convert/LICENSE-decanter $app/Contents/Resources/Licences/converter-decanter.txt
# Keep permission text beside the lobby wording. Reject empty or unsafe XML.
usage() {
  local sentence
  sentence=$(sed -n "s/^pub const $1: .* = \"\(.*\)\";/\1/p" "$root/crates/hn-input/src/words.rs")
  [[ -n $sentence && $sentence != *[\<\>\&]* ]] || { print -u2 "Missing or invalid permission text: $1"; return 1; }
  print -r -- "$sentence"
}
bluetooth_usage=$(usage BT_USAGE)
mic_usage=$(usage MIC_USAGE)
speech_usage=$(usage SPEECH_USAGE)
cat > $app/Contents/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Halo Native</string>
<key>CFBundleIdentifier</key><string>native.halo.app</string>
<key>CFBundleIconFile</key><string>Game</string>
<key>CFBundleName</key><string>Halo Native</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>26.0</string>
<key>LSArchitecturePriority</key><array><string>arm64</string></array>
<key>LSRequiresNativeExecution</key><true/>
<key>LSApplicationCategoryType</key><string>public.app-category.games</string>
<key>NSHighResolutionCapable</key><true/>
<key>GCSupportsControllerUserInteraction</key><true/>
<key>NSDesktopFolderUsageDescription</key><string>Halo reads the games in your Master Chief Collection on the Desktop.</string>
<key>NSBluetoothAlwaysUsageDescription</key><string>$bluetooth_usage</string>
<key>NSMicrophoneUsageDescription</key><string>$mic_usage</string>
<key>NSSpeechRecognitionUsageDescription</key><string>$speech_usage</string>
</dict></plist>
PLIST
plutil -lint -s $app/Contents/Info.plist
for key in NSBluetoothAlwaysUsageDescription NSMicrophoneUsageDescription NSSpeechRecognitionUsageDescription; do
  [[ -n $(plutil -extract "$key" raw -expect string "$app/Contents/Info.plist") ]] || { print -u2 "Missing $key"; exit 1; }
done
codesign --force --sign - $app
codesign --verify --strict $app
print "$app: version $version"
