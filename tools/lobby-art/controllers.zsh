#!/bin/zsh
# Pack only the controller pictures and their masks into a new Resources folder.
# The pictures are not in this repository. They are those of Smash Native's controller guide, `assets/guide` in
# https://github.com/AOE-234/smash-native: put that folder where `src` points, or name it in HN_PAD_GUIDE.
# Needs ImageMagick (`magick`).
emulate -L zsh
set -euo pipefail
src=${HN_PAD_GUIDE:-"$HOME/Desktop/Projects/Smash Native/assets/guide"}
out=$1/Controllers
mkdir "$out"
cp -c "$src"/{xbox,playstation,switch_pro,joycon1_pair,xbox_top,switch_pro_top,joycon1_rail_sync}.png "$out"/
export MAGICK_THREAD_LIMIT=2

magick -size 300x300 xc:black -fx 'exp(-((i-150)^2+(j-150)^2)/4200)' -attenuate 0.005 +noise Uniform -depth 8 "$out"/soft.png
magick "$src/playstation.png" -alpha extract -bordercolor black -border 12 -threshold 50% -morphology Close Disk:3 -morphology Open Disk:2 -morphology Erode Disk:2 -blur 0x2.2 -level 21%,79% -shave 12 "$out"/mask.png
magick "$out"/mask.png -morphology Erode Disk:4 "$out"/inside.png
magick "$src/playstation.png" "$out"/inside.png -compose CopyOpacity -composite -channel RGBA -blur 0x3.2 +channel -alpha off "$src/playstation.png" "$out"/inside.png -compose over -composite "$out"/mask.png -compose CopyOpacity -composite "$out"/ps-cut.png
magick "$out"/ps-cut.png -alpha off \( +clone -modulate 100,100,174 \) \( -clone 0 -colorspace HSL -channel G -separate +channel -level 20%,58% \) -compose over -composite "$out"/mask.png -compose CopyOpacity -composite "$out"/dualsense-red.png
for shell in xbox ps-cut switch_pro joycon1_pair; do
  magick "$out/$shell.png" -alpha extract -bordercolor black -border 288 \( +clone -blur 0x27 -evaluate multiply 0.30 -roll +0+14 \) \( -clone 0 -blur 0x6 -evaluate multiply 0.45 -roll +0+6 \) -delete 0 -compose Plus -composite -background '#010914' -alpha Shape "$out/shade-$shell.png"
done
for color in 8cb8ff ff9a96 86f0ab ffdd82 ffffff 76ee61 ff5548 38bbff ffd553 61baff ff89d1 55efce; do magick -size 300x300 xc:"#$color" "$out"/soft.png -compose CopyOpacity -composite "$out/halo-$color.png"; done
magick -size 914x618 xc:white \( "$out"/xbox.png -alpha off -fx 'max(0,min(1,(max(r,max(g,b))-min(r,min(g,b))-.06)/.15))' \) -compose CopyOpacity -composite "$out"/xbox-ink.png

# Lift the clean previews in linear light once, when packing.
MAGICK_THREAD_LIMIT=2 magick mogrify -colorspace RGB -evaluate multiply 1.7411 -colorspace sRGB -quality 94 "$1"/Assets/wide-map-*.jpg
