# How the app behaves

What a player or a check can see, and where it is in the code. "Private folder" means `~/Library/Application Support/Halo Native`, or what `--private DIR` names. The app writes nowhere else, and only reads the collection.

## Starting

- **Getting ready.** At the first start, and after a macOS update, another Mac, a new app or a damaged part, the graphics are built before the menu opens (`hn-menu/src/prepare.rs`). After a new version the driver's own programs are made once for all games, in one process (`warm`), while up to 14 others look up every pipeline (`look-up`); the menu waits for both. An ordinary start only looks whether anything is new. The helper that does all this starts before the lobby's window is made. Holding Back quits.
- **One lobby at a time** for each private folder, whichever copy of the app it is (`hn-app/src/only.rs`). A second start brings the first to the front and ends. If the first does not answer for 10 s, the second says how to force it to quit, and ends.
- A match is a program of its own. A stop of the engine is an exit code with a sentence: 70 a function or text nobody knows, 71 a graphics piece that is not in the archive. The lobby comes back and says why. Logs of stopped matches are kept in `Stopped matches`.

## The lobby's list

- It offers only what the game will play. Reach, Halo 4 and Halo 2: Anniversary refuse some rules on some maps and layouts ("map and game incompatible"), so the lobby reads the same facts from the games' own files (`hn-menu/src/fits.rs`). A file it cannot read counts as playable. `hn-app offers` prints the list as JSON.

## The match that is loaded ahead

- When the choice and everybody's hands have rested for 2 s, the lobby loads the match that Play would start, hidden and silent, at macOS's background priority (`hn-app/src/ahead.rs`). Loaded, it stands before its first step of play, stopped as a whole program: no processor time, only its memory. Play lets it go on, also while it still loads.
- One at most, and only while the lobby is in front. It is ended when another match is chosen, a match starts, the lobby is left, nobody touches anything for 5 minutes, macOS says that memory runs short, or the Mac is on its battery or its battery falls beside a charger (`hn-app/src/spare.rs`).
- Controllers, names, sound and volume may still change. Another game, map, mission, rule, difficulty, team, number of players, screen part or picture size makes it void.
- What its engine writes before Play goes into `Loaded ahead` in the private folder, on copies, and changes places with the real files at Play. If a real file has changed meanwhile, or the match stops, Play starts in the ordinary way; the lobby's log says so.
- If the files cannot change places completely and do not go back either, `Loaded ahead` is not removed: it is kept as `Kept from a match N` in the private folder, and the lobby's log names it (`hn-mcc/src/ahead.rs`).

## From the lobby to the match and back

- The lobby is a window without a frame on the Mac's desktop, with the Dock and the menu bar away while Halo is in front. **The match comes over it in the same way** (`Mode::Over`, `hn-present/src/window.rs`). It has no full-screen Space of its own, so macOS slides nowhere.
- Its window can be seen through until the game's first picture is on the glass: the lobby's loading page stays there. Then the match says so, and the lobby hides (`Unveil`, `hn-app/src/onscreen.rs`).
- It asks for the front, and the lobby agrees. If another app is in front, the match stays behind that, stopped with its menu open; a button brings it back. Behind a question of macOS it waits (`Rise`, `hn-present/src/keeper.rs`).
- On the way back and at "Restart" the lobby's window lies on top first, and the match's goes a tenth of a second after the lobby has the front.
- **A match that was left, or is started again, ends unseen and faster** (`end_unseen`, `hn-app/src/play.rs`): its last picture stays, nothing is heard, and the engine takes its own steps quicker. It still writes its film and a mission's last checkpoint. The next match starts only when that program has ended.
- A question of macOS holds up nothing but the match itself. It loads behind it, then stands still with its menu open. Any button brings it to the front, and "Return to lobby" is there. (Holding "back" while it loads behind a question went with the old window's wait.)
- Beside a MacBook's camera the match leaves the strip black.
- Control-Option-Command-Right and "Move to the Next Screen" move the match, too. Magnet can move it, and it fills the screen it lands on. Hotbar's keys move only full-screen windows of macOS, so they pass it by, as they do the lobby.
- Measured on the television (`tools/window-run/run.py`, report 108): 0.28 s from Play to the game when it is loaded ahead, and never a moment without a window of ours.

## Saved games

- A campaign mission has one place, `Saved games/GAME-MAP.save`, with a note beside it (`GAME-MAP.json`).
- Only a match that went on from that checkpoint writes over it. Any other match first moves it to `Saved games/older`. **Nothing in `older` is ever deleted** (`hn-menu/src/checkpoints.rs`).
- **Several players go on from it as one does**, each in their place with their weapons. Halo 3, ODST, Reach and Halo 4 skip loading a saved game when more than one plays; the `goes-on` rules (`hn-coop/rules.txt`) take that jump out while such a match loads. It needs as many players as the checkpoint has. In Halo 4's Dawn with four nobody arrives later then; a checkpoint of its first 5 seconds begins anew (`arrival.rs`).
- **Halo 2 begins the mission again for several players** (`Progress::begins_again`). The lobby says so on Continue, and their checkpoint goes to `older`.
- Continue offers each unfinished mission once. A run of under a minute gives way to the checkpoint it replaced (`hn-menu/src/places.rs`, `progress`).
- Settings are `Lobby.json`. The lobby and the pause menu write only what was changed in them, so one does not undo the other. A damaged file is set aside under another name, never lost.
- Nothing is written through a symbolic link.

## Screens and sound

- At start the app takes the connected monitor or television, the one with more dots; without one, the Mac's own screen (`hn-present/src/screens.rs`). A television that is switched on within 15 s is still taken. Later the window stays where the player or macOS puts it.
- Control-Option-Command-Right, or "Move to the Next Screen" in the menu bar, moves the lobby. A match opens on the lobby's screen.
- A screen that goes during a match opens the pause menu.
- Sound follows the Mac's output. One exception: while the Mac is on its own speakers although headphones or the screen's speakers are connected, the app plays there. A choice made on the Mac later wins (`hn-audio/src/device.rs`).

## Controllers and Bluetooth

- Everything in the app is reached by controller alone. macOS's own questions (files, Bluetooth) and opening the app need the mouse.
- With no controller for 4 s, the page for connecting one opens by itself and listens.
- **The app finds and pairs controllers itself:** Switch 2, PlayStation, Switch Pro, Joy-Con and Xbox (`PAIRS_CLASSIC = true` in `hn-input/src/finding.rs`; Xbox through macOS's own controller search, `wireless` in `hn-input/src/native.rs`). No page sends anybody to the Mac's settings to pair one. Pairing has not been tried with every real controller; a cable is the other way.
- A controller that the Mac already knows is never paired again, and the app never forgets, removes or disconnects one (`hn-input/src/finding.rs`, top).
- Behind another app the lobby hears one thing: the menu button held for 2 s. Over what may be a game it hears nothing (`hn-app/src/behind.rs`, `others.rs`).

## The app and its archives

`crates/hn-app/bundle.zsh PROGRAM ARCHIVE FONTS APP [MENU COLLECTION]` makes `Halo Native.app`. Its header says what each word is.

- `ARCHIVE` is a `build/` folder with `h1-archive`, `h2-archive`, `halo3-archive`, `odst-archive`, `reach-archive`, `h4-archive` and `gh-archive`: the pipelines built ahead for the seven games.
- **Program and archives must come from the same commit.** A repaired list without its new archive, or an archive older than the list, is a match that stops. After packing run `checks/ARCHIVES.zsh --app APP`; it must pass for all seven games.
- **The archives, lists and texts in the main folder's `build/` are older than `main`** (28 December 2026). The right ones are in `build/next-version-sources-2026-12-28`; its README says where each belongs in the `build/` you pack from.
- **`pipelines.index`** in each game's folder says where each pipeline is, so that a match looks at the few hundred it needs. `hn-app index FOLDER` writes it while the app is packed. Without a right one the app makes it in memory before each match, which takes up to half a second, and says so in the log. An older app does not look for it.
- **The archives are short:** `offline/shorten.zsh FROM TO` leaves out every pipeline that the app's look-up never takes, because another one draws the same. It is neither built nor shipped. After a new list or new pieces run it again, into a new folder; `ARCHIVES.zsh --app` refuses an app with such pipelines. Each piece keeps the list it was asked for as `asked.json`.
- Halo CE and Halo 2 get only their `played` folder. It holds all that is used of their first lists too.
- `checks/final-gate.zsh build` does all of this for `build/final`.

## When something is missing

The graphics files are opened while the engine already loads (`hn-app/src/pipelines.rs`, `open`). The log has two lines: `pipelines listed` when the engine may start, `pipelines ready, 0 missing` when everything is there. No picture is shown before that. Who asks for a piece that is not open yet waits for it.

A graphics piece that is missing is left out of a match and written into `Missing pieces.txt` in the private folder. With `--strict`, as in every check, it ends the match (71), and a missing compute step always does. Adding it: `docs/helpers.md`.
