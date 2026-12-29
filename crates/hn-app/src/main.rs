//! Halo Native: the converted engine, and every part it needs, in one program.
//!
//! * [`play`]: the start order, and one match.
//! * [`games`]: the seven engines, and what is true of only one of them; [`odst_reach`] and [`classic`] help it.
//! * [`ahead`]: the match that loads while the players still choose.
//! * [`apart`]: Direct3D on a thread of its own, for the engines that need more than one turn.
//! * [`pipelines`]: a game's ready-built pictures, also after macOS has changed.
//! * [`helpers`]: the programs that get ready end with the app, and two never work side by side.
//! * [`lobby`]: the menu, which starts every match in a process of its own.
//! * [`only`]: one lobby at a time. A second start brings the first one to the front.
//! * [`pause`]: the menu inside a match.
//! * [`live`]: the real controllers and the real screen.
//! * [`class`]: a match that opens is no background app to macOS.
//! * [`awake`]: the screen stays on for those who only touch controllers.
//! * [`others`]: which app is in front of ours, and whether it may be a game.
//! * [`behind`]: brings the menu back from behind another app, by controller.
//! * [`left_out`]: what was not built ahead costs that piece of the picture, not the match.
//! * [`settle`]: waits until the driver has finished the warm-up.
//! * [`options`]: the words on the command line.
//! * [`limiter`]: four engines wait for the next picture without the turn.
//! * [`processor`]: what converted code asks for by name.
//! * [`shader_compiler`]: `D3DCOMPILER_47.dll` without a compiler.
//! * [`spare`]: whether the Mac is on the charger and has memory left.
//! * [`steps`]: which game step it is, for input scripts and pictures.
//! * [`pace`]: how many steps and pictures there were in each second.
//! * [`pictures`]: where pictures go when nothing is shown.
mod ahead;
mod apart;
mod awake;
mod bar;
mod behind;
mod class;
mod classic;
mod copies;
mod forward;
mod games;
mod helpers;
mod last_words;
mod left_out;
mod limiter;
mod live;
mod lobby;
mod odst_reach;
mod only;
mod onscreen;
mod options;
mod others;
mod pace;
mod pause;
mod pictures;
mod pipelines;
mod play;
mod processor;
mod self_test;
mod settle;
mod shader_compiler;
mod spare;
mod steps;

use hn_abi::{GuestCtx, HostError, HostFunction, HostResult, host_table, install_fault_net};
use hn_turn::Turns;
use options::{Options, USAGE};
use std::{io::Write, path::Path, process::ExitCode};

// Links the library that defines the hooks. Without it, build.rs links the one named in HN_HOOKS_LIB.
#[cfg(feature = "default-hooks")]
use hn_hooks_default as _;

pub static TURNS: Turns = Turns::new();

/// Stands for any function that is not written yet.
static UNFINISHED: &[HostFunction] = host_table! { "TEST.dll": ; unfinished: NotWrittenYet };

fn note(what: &str) {
    // Nobody may be there to read it, which is no reason to stop.
    let _ = writeln!(std::io::stdout(), "[app] {what}");
}
fn metal(e: String) -> HostError {
    HostError(e)
}
fn read(path: &Path) -> HostResult<Vec<u8>> {
    std::fs::read(path).map_err(|e| HostError(format!("{}: {e}", path.display())))
}

fn with_options(words: &[String], run: impl FnOnce(&Options) -> HostResult<()>) -> ExitCode {
    let options = match Options::read(words) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("{why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match objc2::rc::autoreleasepool(|_| run(&options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("stopped: {why}");
            ExitCode::FAILURE
        }
    }
}

/// The menu. Nobody sees what is written when it cannot start, so a window says it.
fn double_click() -> ExitCode {
    let done = match Options::read(&[]) {
        Ok(o) => objc2::rc::autoreleasepool(|_| lobby::run(&o, None))
            .map_err(|e| lobby::excuse(&o.folders.game, &e.0)),
        Err(why) => Err(lobby::excuse(Path::new(""), &why)),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(words) => {
            eprintln!("stopped: {words}");
            lobby::say(&words);
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    // Before anything else: a mistake ends with a sentence and an exit code.
    install_fault_net();
    hn_eh::install_net();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A match leaves in order when the menu is gone.
    if args.first().is_none_or(|verb| verb != "play") {
        helpers::end_with_parent();
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] => return double_click(),
        ["lobby", ..] => {
            return with_options(&args[1..], |o| {
                lobby::run(o, (o.seconds > 0).then_some(o.seconds.into()))
            });
        }
        ["--help"] => println!("{USAGE}"),
        ["--version"] => println!("Halo Native {}", env!("CARGO_PKG_VERSION")),
        ["--self-test"] => match self_test::run() {
            Ok(()) => println!("self-test passed"),
            Err(what) => {
                eprintln!("self-test failed: {what}");
                return ExitCode::FAILURE;
            }
        },
        // Calls it the way game code would. It never comes back.
        // SAFETY: the function looks at nothing.
        ["--test-loud-stop"] => unsafe { (UNFINISHED[0].call)(&mut GuestCtx::new()) },
        ["play", ..] => return with_options(&args[1..], play::play),
        ["offers", ..] => return with_options(&args[1..], lobby::offers),
        ["files", listing, ..] => {
            return with_options(&args[2..], |o| play::check_files(listing, o));
        }
        ["get-ready", ..] => return with_options(&args[1..], play::get_ready),
        ["prepare", ..] => {
            return with_options(&args[1..], |o| {
                pipelines::prepare(o, games::by_id(&o.engine)?)
            });
        }
        ["index", folder] => {
            if let Err(why) = pipelines::write_index(Path::new(folder)) {
                eprintln!("stopped: {why}");
                return ExitCode::FAILURE;
            }
        }
        ["warm", ids, ..] => {
            return with_options(&args[2..], |o| {
                let games = ids.split(',').map(games::by_id);
                play::warm(o, &games.collect::<HostResult<Vec<_>>>()?)
            });
        }
        ["look-up", pieces, ..] => {
            return with_options(&args[2..], |o| {
                let pieces = pieces.split(',').map(str::parse);
                pipelines::look_up(o, &pieces.collect::<HostResult<Vec<_>>>()?)
            });
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
