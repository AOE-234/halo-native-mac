//! The game's side of the Windows functions, for the tests and `examples/stress.rs`: every call goes through its address,
//! as a converted import does, and threads and fibers are hn-turn's.
#![allow(dead_code)] // each user takes what it needs
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, ImageLoader, TurnScheduler, Win32Host, hooks::call_guest_at,
    host_fn, host_table, memory::MemoryRange, set_thread_environment,
};
use hn_image::Loader;
use hn_mcc::Folders;
use hn_turn::{Turns, adopt_thread};
use hn_win32::{MappedFolder, Setup, Windows, install, provide};
use std::{
    path::PathBuf,
    sync::{Barrier, Mutex, Once, PoisonError},
};

pub static TURNS: Turns = Turns::new();

/// For this run alone. All tests of a program use it, and it goes when the program ends: [`set_up`].
pub fn user_folder() -> PathBuf {
    std::env::temp_dir().join(format!("hn-win32-{}", std::process::id()))
}
/// The game's own files: one, `game.txt`. Made here, because a built test may outlive the folder it was built in.
pub fn game_folder() -> PathBuf {
    std::env::temp_dir().join(format!("hn-win32-{}-game", std::process::id()))
}
/// Not while a test may still use them: macOS then refuses a new folder in there with "Invalid argument".
extern "C" fn remove_folders() {
    for folder in [user_folder(), game_folder()] {
        let _ = std::fs::remove_dir_all(folder);
    }
}
/// hn-mcc's name for [`private_folder`].
const DRIVE: &str = r"C:\Couch\";
pub fn private_folder() -> PathBuf {
    user_folder().join("private")
}

/// Holds the turn. Gives it back also when a check fails, so that the other tests go on.
pub struct Turn;
impl Turn {
    pub fn take() -> Self {
        adopt_thread();
        TURNS.enter();
        Self
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        if TURNS.holds_turn() {
            TURNS.leave();
        }
    }
}

// Stand-ins for hn-d3d11 and hn-eh, handed in as the app will do it: one in the place of a function that stops, and one
// of a DLL that nobody here knows.
host_fn! { fn D3D11CreateDevice() -> u32 { 0x1234 } }
host_fn! { fn NewFunction() -> u32 { 0x5678 } }
static D3D11: &[HostFunction] = host_table! { "d3d11.dll": D3D11CreateDevice };
static NEW: &[HostFunction] = host_table! { "newpart.dll": NewFunction };

pub fn set_up() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        hn_abi::install_fault_net();
        // SAFETY: a function that stays, and only removes files.
        unsafe { libc::atexit(remove_folders) };
        provide(D3D11);
        provide(NEW);
        let game_folder = game_folder();
        std::fs::create_dir_all(&game_folder).expect("a game folder");
        std::fs::write(game_folder.join("game.txt"), "game file").expect("a game file");
        let folders = Folders::open(&private_folder(), &game_folder).expect("a private folder");
        install(Setup {
            turns: &TURNS,
            name: "Halo".into(),
            game_folder,
            user_folder: user_folder(),
            command_line: "halo.exe -test".into(),
            module_paths: Vec::new(),
            mapped: vec![MappedFolder {
                windows: DRIVE.into(),
                root: folders.private().into(),
                on_this_mac: Box::new(move |path| folders.on_this_mac(path)),
            }],
        })
        .expect("installed");
    });
}

#[derive(Clone, Copy)]
pub struct Game(pub *mut GuestCtx);
impl Game {
    pub fn call(&self, name: &str, args: &[u64]) -> u64 {
        let dlls = [
            "api-ms-win-crt-heap-l1-1-0.dll",
            "GDI32.dll",
            "KERNEL32.dll",
            "MSVCP140.dll",
            "VCRUNTIME140.dll",
            "bcrypt.dll",
            "WS2_32.dll",
            "USER32.dll",
            "WINMM.dll",
            "DINPUT8.dll",
        ];
        let function = dlls
            .iter()
            .find_map(|dll| Windows.function(dll, name))
            .expect(name);
        self.call_at(Loader.address_of(&function), args)
    }
    pub fn call_at(&self, target: u64, args: &[u64]) -> u64 {
        // SAFETY: the running thread's registers, with the turn.
        unsafe { call_guest_at(self.0, target, args) }
    }
    /// Method `slot` of a game object.
    pub fn method(&self, object: u64, slot: u64, args: &[u64]) -> u32 {
        let all: Vec<u64> = [&[object], args].concat();
        self.call_at(word(word(object) + 8 * slot), &all) as u32
    }
    pub fn error(&self) -> u64 {
        self.call("GetLastError", &[])
    }
    /// A C string in game memory.
    pub fn text(&self, what: &str) -> u64 {
        let at = self.call("malloc", &[what.len() as u64 + 1]);
        // SAFETY: a new block with room for it.
        unsafe {
            std::ptr::copy_nonoverlapping(what.as_ptr(), at as *mut u8, what.len());
            ((at + what.len() as u64) as *mut u8).write(0);
        }
        at
    }
}

/// Runs `work` on this macOS thread as a game thread does: with the turn, a game stack and an environment block. One test
/// after the other, also while one waits without the turn, because some count what is left behind.
pub fn game(work: impl FnOnce(&Game)) {
    let _this_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    set_up();
    on_a_game_thread(work);
}
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
/// The same on two game threads at once, `rounds` times: both begin each round together. `work` gets its thread, 0 or 1,
/// and the round.
pub fn two_at_once(rounds: usize, work: impl Fn(&Game, usize, usize) + Sync) {
    let _this_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    set_up();
    let together = Barrier::new(2);
    std::thread::scope(|s| {
        for me in 0..2 {
            let (work, together) = (&work, &together);
            s.spawn(move || {
                on_a_game_thread(|g| {
                    for round in 0..rounds {
                        // Whoever waits for the other one may not keep the turn.
                        TURNS.leave();
                        together.wait();
                        TURNS.enter();
                        work(g, me, round);
                    }
                });
            });
        }
    });
}
fn on_a_game_thread(work: impl FnOnce(&Game)) {
    const SIZE: usize = 0x4_0000;
    let _turn = Turn::take();
    let mut stack = vec![0u128; SIZE / 16];
    let range = stack.as_mut_ptr_range();
    let mut ctx = Box::new(GuestCtx {
        rsp: range.end as u64,
        ..Default::default()
    });
    let stack = MemoryRange {
        address: range.start as u64,
        size: SIZE as u64,
    };
    let block = Loader.create_thread_environment(stack).expect("a block");
    ctx.gs_base = block.as_ptr() as u64;
    // SAFETY: the block stays until it is taken away again below.
    unsafe {
        set_thread_environment(block.as_ptr());
        work(&Game(&raw mut *ctx));
        set_thread_environment(std::ptr::null_mut());
        Loader.free_thread_environment(block);
    }
}

/// The address of a function of the test, for calls back.
pub fn address(name: &'static str, call: GuestFn) -> u64 {
    Loader.address_of(&HostFunction {
        dll: "TEST.dll",
        name,
        call,
        finished: true,
    })
}
pub fn word(at: u64) -> u64 {
    // SAFETY: game memory of the test.
    unsafe { (at as *const u64).read_unaligned() }
}
pub fn put(at: u64, value: u64) {
    // SAFETY: as above.
    unsafe { (at as *mut u64).write_unaligned(value) }
}

/// `FPCR.AH`, which converted code counts on.
pub fn counts_as_intel() -> bool {
    hn_math::settings::read() & hn_math::settings::INTEL_NANS != 0
}

unsafe extern "C" {
    fn thread_policy_get(
        thread: libc::mach_port_t,
        policy: u32,
        info: *mut u32,
        count: *mut u32,
        get_default: *mut i32,
    ) -> i32;
}
/// The period of macOS' class for sound threads that this thread has, in the clock's ticks; `None` for any other class.
pub fn real_time_period() -> Option<u32> {
    let mut policy = [0u32; 4];
    let (mut count, mut only_the_default) = (4, 0);
    // SAFETY: only asks, with room for the four numbers of THREAD_TIME_CONSTRAINT_POLICY.
    let result = unsafe {
        let me = libc::pthread_mach_thread_np(libc::pthread_self());
        thread_policy_get(
            me,
            2,
            policy.as_mut_ptr(),
            &mut count,
            &mut only_the_default,
        )
    };
    (result == 0 && only_the_default == 0).then_some(policy[0])
}
