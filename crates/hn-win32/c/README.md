# Borrowed C

From [decanter](https://github.com/arnavbonigala/decanter) `host/`, commit `d248e554d430b8c0b844cd409f4d3b158ebddd95`, MIT (`LICENSE`). Each file keeps
only what the engine and its companions import. `glue.c` and `host.h` are ours.

| File | What it is | Changed besides cutting |
| --- | --- | --- |
| `k32_obj.c`, `k32.h` | threads, events, locks, thread slots | waits give the turn up; threads come from the turn scheduler; no signals; critical sections are in `critical.rs` |
| `k32_file.c` | files | no devices, pipes, sockets; reads and writes run without the turn; writing only in the player's folder |
| `kernel32.c` | environment, start-up information | no macOS priorities, no Steam or environment settings |
| `k32_nls.c` | languages, code pages | locale from macOS only; clocks are in `src/time.rs` |
| `crt.c` | C runtime | no maths, memory or exceptions; game memory from `memory.rs`; ends with our exit codes; files as above |
| `advapi.c`, `gdi.c`, `ole.c` | registry, text pictures, COM start-up | bitmaps in game memory; an unknown COM class stops by name; hashes and keys are in `bcrypt.rs` and `rsa.rs` |

Left out on purpose: graphics, sound, FFmpeg, Steam, Mono and Discord files, `ws2.c` (real sockets), `k32_mem.c`, `user32.m`,
`winmm.c`, the loader, and exceptions.
