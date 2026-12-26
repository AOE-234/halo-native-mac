# Halo CE only

What the seven engines share is in `hn-mcc`; `crates/hn-app/src/classic.rs` starts this engine through its shared host.

* One to four players on one Mac, in the campaign and in multiplayer. All 29 maps and a four-player match have been
  started and played for 5 seconds each (`work/reports/46-boot-h1-h2.md`).
* `verify_all` checks the engine and its two FMOD files. Their converted slots are 11 to 13.
* `imports::install` and `audio::configure` come before the images are bound, because the table of Windows functions
  cannot change afterwards. Silent sound is the default.
* `imports::shaders::configure` takes the sealed fixed texts. A text that is not among them stops by name: nothing is
  compiled during play.
* Its pipelines come from `offline/hn-h1-pipelines` (see the README there).

`checks/BOOT-H1-H2.zsh` builds and plays it. `checks/H1.zsh` checks the files, the archive and this crate.
