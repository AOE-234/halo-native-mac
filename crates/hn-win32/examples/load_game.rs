//! Loads an engine and its companions from the player's own files and says what became of every import. Runs none of
//! their code. For `checks/P1.4.zsh`.
//!
//! ```text
//! load_game [--dump FOLDER] [--wait] COMPANION.dll... ENGINE.dll    loads, prints, with --wait stays until stdin ends
//! load_game --stop DLL NAME | --unknown-target | --wrong-rsp        shows one loud stop
//! ```
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, ImageLoader, Win32Host,
    hooks::call_guest_at,
    image::{ConvertedFunction, ConvertedImage},
    install_fault_net, loud_stop,
    memory::{HOST_FUNCTIONS, image_base},
};
use hn_image::{Loader, pe};
use hn_win32::{Windows, all_functions};
use std::{collections::BTreeMap, error::Error, ffi::CString, io::Read, path::Path};

unsafe extern "C" {
    fn CC_SHA256(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
}

unsafe extern "C-unwind" fn not_converted(_: *mut GuestCtx) {
    loud_stop("this code is not converted yet")
}

/// What the converter will write, with one stand-in function at the start.
fn converted(file: &Path, slot: u32) -> Result<&'static ConvertedImage, Box<dyn Error>> {
    let bytes = std::fs::read(file)?;
    let headers = pe::Headers::read(pe::Bytes(&bytes))?;
    let mut file_sha256 = [0; 32];
    // SAFETY: a live slice and room for 32 bytes.
    unsafe { CC_SHA256(bytes.as_ptr(), bytes.len() as u32, file_sha256.as_mut_ptr()) };
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let start = ConvertedFunction {
        rva: headers.entry,
        reserved: 0,
        call: not_converted,
    };
    Ok(Box::leak(Box::new(ConvertedImage {
        name: CString::new(name.to_ascii_lowercase())?.into_raw(),
        file_sha256,
        base: image_base(slot),
        preferred_base: headers.preferred_base,
        size: headers.size,
        entry_rva: headers.entry,
        functions: Box::leak(Box::new([start])).as_ptr(),
        function_count: 1,
    })))
}

fn call(target: u64) {
    let mut stack = vec![0u128; 1024];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    // SAFETY: fresh registers and a fresh stack; the target only stops, or changes rsp.
    unsafe { call_guest_at(&raw mut ctx, target, &[]) };
}
unsafe extern "C-unwind" fn forgets_the_return_address(_: *mut GuestCtx) {}

fn main() -> Result<(), Box<dyn Error>> {
    install_fault_net();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let texts: Vec<&str> = args.iter().map(String::as_str).collect();
    match texts[..] {
        ["--stop", dll, name] => {
            let function = Windows.function(dll, name).ok_or("no such function")?;
            call(Loader.address_of(&function));
            return Err("it came back".into());
        }
        ["--unknown-target"] => call(HOST_FUNCTIONS.start + 0x5000),
        ["--wrong-rsp"] => {
            let call_it: GuestFn = forgets_the_return_address;
            call(Loader.address_of(&HostFunction {
                dll: "TEST.dll",
                name: "Wrong",
                call: call_it,
                finished: true,
            }));
        }
        _ => {}
    }
    let wait = args.first().is_some_and(|a| a == "--wait");
    if wait {
        args.remove(0);
    }
    let dump = (args.first().is_some_and(|a| a == "--dump")).then(|| args.drain(..2).nth(1));
    let Some((engine, companions)) = args.split_last() else {
        return Err("no files".into());
    };

    let files = companions.iter().zip(1..).chain([(engine, 0)]);
    let functions: BTreeMap<u64, HostFunction> = all_functions()
        .into_iter()
        .map(|function| (Loader.address_of(&function), function))
        .collect();
    for (file, slot) in files {
        let range = Loader.load(converted(file.as_ref(), slot)?, file.as_ref(), &Windows)?;
        let image = Loader.image(range.address).ok_or("not there")?;
        let (mut real, mut stops, mut inside) = (0, Vec::new(), 0);
        for import in image.imports() {
            // SAFETY: a slot of a loaded image.
            let to = unsafe { ((range.address + u64::from(import.slot)) as *const u64).read() };
            match functions.get(&to) {
                Some(function) if function.finished => real += 1,
                Some(function) => stops.push(format!("{}!{}", function.dll, function.name)),
                None if Loader.image_at(to).is_some() => inside += 1,
                None => return Err(format!("{}!{} leads nowhere", import.dll, import.name).into()),
            }
        }
        let delayed = image
            .imports()
            .iter()
            .filter(|import| import.delayed)
            .count();
        println!(
            "{} at {:#x}, {} addresses moved, {} imports ({delayed} delayed): {real} real, {} stop by name, {inside} in \
             another image",
            image.name(),
            range.address,
            image.moved(),
            image.imports().len(),
            stops.len(),
        );
        if slot == 0 {
            stops.iter().for_each(|stop| println!("stop {stop}"));
        }
        if let Some(Some(folder)) = &dump {
            // SAFETY: a whole loaded image, which only this thread knows.
            let bytes = unsafe {
                std::slice::from_raw_parts(range.address as *const u8, range.size as usize)
            };
            std::fs::write(Path::new(folder).join(image.name()), bytes)?;
        }
    }
    let stack = hn_abi::memory::MemoryRange {
        address: 0x1000,
        size: 0x1000,
    };
    Loader.create_thread_environment(stack)?;
    Windows.allocate(None, 0x1_0000, hn_abi::memory::Protection::ReadWrite)?;
    println!("ready");
    if wait {
        std::io::stdin().read_to_end(&mut Vec::new())?;
    }
    Ok(())
}
