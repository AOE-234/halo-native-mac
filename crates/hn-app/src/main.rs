//! Halo Native: the converted engine, and every part it needs, in one program.
//!
//! * [`play`]: the start order, and one match.
//! * [`games`]: the seven engines, and what is true of only one of them; [`odst_reach`] and [`classic`] help it.
//! * [`apart`]: Direct3D on a thread of its own, for the engines that need more than one turn.
//! * [`pipelines`]: a game's ready-built pictures, also after macOS has changed.
//! * [`lobby`]: the menu, which starts every match in a process of its own.
//! * [`pause`]: the menu inside a match.
//! * [`live`]: the real controllers and the real screen.
//! * [`settle`]: waits until the driver has finished the warm-up.
//! * [`options`]: the words on the command line.
//! * [`limiter`]: four engines wait for the next picture without the turn.
//! * [`processor`]: what converted code asks for by name.
//! * [`shader_compiler`]: `D3DCOMPILER_47.dll` without a compiler.
//! * [`steps`]: which game step it is, for input scripts and pictures.
//! * [`pace`]: how many steps and pictures there were in each second.
//! * [`pictures`]: where pictures go when nothing is shown.
mod apart;
mod classic;
mod copies;
mod games;
mod limiter;
mod live;
mod lobby;
mod odst_reach;
mod options;
mod pace;
mod pause;
mod pictures;
mod pipelines;
mod play;
mod processor;
mod self_test;
mod settle;
mod shader_compiler;
mod steps;

use hn_abi::{GuestCtx, HostError, HostFunction, HostResult, host_table, install_fault_net};
use hn_turn::Turns;
use options::{Options, USAGE};
use std::{path::Path, process::ExitCode};

// Links the library that defines the hooks. Without it, build.rs links the one named in HN_HOOKS_LIB.
#[cfg(feature = "default-hooks")]
use hn_hooks_default as _;

pub static TURNS: Turns = Turns::new();

/// Stands for any function that is not written yet.
static UNFINISHED: &[HostFunction] = host_table! { "TEST.dll": ; unfinished: NotWrittenYet };

fn note(what: &str) {
    println!("[app] {what}");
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

fn main() -> ExitCode {
    // Before anything else: a mistake ends with a sentence and an exit code.
    install_fault_net();
    hn_eh::install_net();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        // A double click.
        [] => return with_options(&[], |o| lobby::run(o, None)),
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
        ["files", listing, ..] => {
            return with_options(&args[2..], |o| play::check_files(listing, o));
        }
        ["get-ready", ..] => return with_options(&args[1..], play::get_ready),
        ["prepare", ..] => {
            return with_options(&args[1..], |o| {
                pipelines::prepare(o, games::by_id(&o.engine)?)
            });
        }
        ["warm", ..] => {
            return with_options(&args[1..], |o| {
                pipelines::check(o, games::by_id(&o.engine)?)?;
                play::warm(o)
            });
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
