//! From a file to an image in memory that converted code can use.
use crate::{
    call, environment,
    pe::{Bytes, Export, Headers, Import, ThreadData},
};
use hn_abi::{
    GuestFn, HostError, HostFunction, HostResult, ImageLoader, Win32Host,
    image::{ConvertedFunction, ConvertedImage},
    loud_stop,
    memory::{IMAGE_SLOT, IMAGES, MemoryRange, image_base},
    services::InFront,
};
use std::{
    ffi::c_void,
    mem::{offset_of, size_of},
    path::Path,
    ptr::{NonNull, null_mut},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering},
    },
};

const SLOTS: usize = ((IMAGES.end - IMAGES.start) / IMAGE_SLOT) as usize;
static LOADED: [AtomicPtr<LoadedImage>; SLOTS] = [const { AtomicPtr::new(null_mut()) }; SLOTS];
static LOADING: Mutex<()> = Mutex::new(());

/// Read-only view of a loaded image's dense function lookup table, for inline indirect-call dispatch in converted code.
/// Populated once inside `Loader::load_checked` before the image is published into `LOADED[slot]`.
#[repr(C)]
pub struct SlotTable {
    pub dense: AtomicPtr<u32>,
    pub base: AtomicU64,
    pub first: AtomicU32,
    pub len: AtomicU32,
}

const _: () = {
    assert!(size_of::<SlotTable>() == 24);
    assert!(offset_of!(SlotTable, dense) == 0);
    assert!(offset_of!(SlotTable, base) == 8);
    assert!(offset_of!(SlotTable, first) == 16);
    assert!(offset_of!(SlotTable, len) == 20);
    assert!(size_of::<ConvertedImage>() == 80);
};

#[unsafe(no_mangle)]
pub static hn_slot_tables: [SlotTable; SLOTS] = [const {
    SlotTable {
        dense: AtomicPtr::new(null_mut()),
        base: AtomicU64::new(0),
        first: AtomicU32::new(0),
        len: AtomicU32::new(0),
    }
}; SLOTS];

/// Windows' page size.
pub const PAGE: u64 = 0x1000;
/// macOS' page size on every arm64 Mac.
pub const HOST_PAGE: u64 = 0x4000;

/// Windows' words for what may be done with a page. "Execute" is only ever remembered, never given (plan 1.2).
pub mod page_flags {
    use super::{HOST_PAGE, PAGE};
    use hn_abi::loud_stop;
    use std::{ffi::c_void, ops::Range};

    pub const NO_ACCESS: u32 = 0x01;
    pub const READ_ONLY: u32 = 0x02;
    pub const READ_WRITE: u32 = 0x04;
    pub const WRITE_COPY: u32 = 0x08;
    pub const EXECUTE: u32 = 0x10;
    pub const EXECUTE_READ: u32 = 0x20;
    pub const EXECUTE_READ_WRITE: u32 = 0x40;
    pub const EXECUTE_WRITE_COPY: u32 = 0x80;

    /// The macOS protection for these flags. There is no way to get PROT_EXEC out of it.
    pub fn host(flags: u32) -> i32 {
        match flags & 0xff {
            READ_ONLY | EXECUTE | EXECUTE_READ => libc::PROT_READ,
            READ_WRITE | WRITE_COPY | EXECUTE_READ_WRITE | EXECUTE_WRITE_COPY => {
                libc::PROT_READ | libc::PROT_WRITE
            }
            _ => libc::PROT_NONE,
        }
    }

    /// Gives macOS the protections of the pages in `changed`, for memory that starts at `base` and has these flags. One
    /// macOS page covers four of Windows', so it gets what the most open one needs. Flags of 0 are for "not in use".
    ///
    /// # Safety
    /// The caller owns all of that memory, up to the next whole macOS page.
    pub unsafe fn apply(base: u64, pages: &[u32], changed: Range<usize>) {
        const PER_HOST: usize = (HOST_PAGE / PAGE) as usize;
        let wanted = |host: usize| {
            let group = &pages[host * PER_HOST..pages.len().min((host + 1) * PER_HOST)];
            group.iter().fold(0, |all, &flags| all | self::host(flags))
        };
        let end = changed.end.div_ceil(PER_HOST);
        let mut from = changed.start / PER_HOST;
        while from < end {
            let protection = wanted(from);
            let same = (from..end).take_while(|&n| wanted(n) == protection).count();
            // SAFETY: the caller's promise. PROT_EXEC cannot come out of `host`.
            let result = unsafe {
                libc::mprotect(
                    (base + from as u64 * HOST_PAGE) as *mut c_void,
                    same * HOST_PAGE as usize,
                    protection,
                )
            };
            if result != 0 {
                loud_stop("macOS refused to change the protection of game memory");
            }
            from += same;
        }
    }
}

/// An image in its slot. Images stay for as long as the program runs.
pub struct LoadedImage {
    name: String,
    base: u64,
    headers: Headers,
    imports: Vec<Import>,
    moved: usize,
    thread_data: Option<(u32, ThreadData)>,
    functions: &'static [ConvertedFunction],
    /// Offset of `dense[0]`.
    first: u32,
    /// From code offset to place in `functions`, plus 1. macOS gives a page of it only where a function starts.
    dense: Vec<u32>,
    /// Windows' protection of every page.
    pages: Mutex<Vec<u32>>,
}

/// Pages next to each other with the same protection, for `VirtualQuery`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImagePages {
    pub image: u64,
    pub range: MemoryRange,
    pub flags: u32,
}

pub(crate) fn image_at(address: u64) -> Option<&'static LoadedImage> {
    let slot = LOADED.get((address.wrapping_sub(IMAGES.start) / IMAGE_SLOT) as usize)?;
    // SAFETY: null or an image that is never freed, stored after it was complete.
    let image = unsafe { slot.load(Ordering::Acquire).as_ref() }?;
    (address - image.base < u64::from(image.headers.size)).then_some(image)
}

impl LoadedImage {
    /// File name in lower case.
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn base(&self) -> u64 {
        self.base
    }
    pub fn headers(&self) -> &Headers {
        &self.headers
    }
    pub fn imports(&self) -> &[Import] {
        &self.imports
    }
    /// How many addresses were moved.
    pub fn moved(&self) -> usize {
        self.moved
    }
    /// The number its code finds its thread data by, for `hn_thread_block`.
    pub fn thread_index(&self) -> Option<u32> {
        self.thread_data.as_ref().map(|t| t.0)
    }
    /// What Windows runs when it loads the image, in order: the thread-data callbacks, then the start-up code. Each is
    /// called with (image, reason, reserved).
    pub fn start_code(&self) -> Vec<u64> {
        let callbacks = self.thread_data.iter().flat_map(|t| &t.1.callbacks);
        callbacks
            .copied()
            .chain((self.headers.entry != 0).then_some(self.headers.entry))
            .map(|rva| self.base + u64::from(rva))
            .collect()
    }

    pub(crate) fn function_at(&self, target: u64) -> Option<GuestFn> {
        let offset = ((target - self.base) as u32).checked_sub(self.first)?;
        let place = self.dense.get(offset as usize)?.checked_sub(1)?;
        Some(self.functions[place as usize].call)
    }

    fn bytes(&self) -> Bytes<'static> {
        // SAFETY: the whole image stays mapped. Only its headers, export table and names are read through this, and the
        // game does not write there.
        Bytes(unsafe {
            std::slice::from_raw_parts(self.base as *const u8, self.headers.size as usize)
        })
    }

    pub fn pages_at(&self, address: u64) -> ImagePages {
        let pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let first = ((address - self.base) / PAGE) as usize;
        let flags = pages[first];
        let same = pages[first..].iter().take_while(|&&f| f == flags).count();
        ImagePages {
            image: self.base,
            range: MemoryRange {
                address: self.base + first as u64 * PAGE,
                size: same as u64 * PAGE,
            },
            flags,
        }
    }

    /// `VirtualProtect` inside an image. Gives back the old flags of the first page, or `None` if the range is not all
    /// inside. The caller has checked the flags.
    pub fn protect(&self, address: u64, size: u64, flags: u32) -> Option<u32> {
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let first = (address.checked_sub(self.base)? / PAGE) as usize;
        let end = (address - self.base)
            .checked_add(size.max(1))?
            .div_ceil(PAGE) as usize;
        let old = *pages.get(first)?;
        pages.get_mut(first..end)?.fill(flags);
        // SAFETY: an image we mapped ourselves, in whole macOS pages.
        unsafe { page_flags::apply(self.base, &pages, first..end) };
        Some(old)
    }
}

unsafe extern "C" {
    // CommonCrypto, part of macOS' own libSystem.
    fn CC_SHA256(data: *const c_void, len: u32, digest: *mut u8) -> *mut u8;
}

fn sha256(data: &[u8]) -> HostResult<[u8; 32]> {
    let len = u32::try_from(data.len()).map_err(|_| HostError("a file over 4 GB".into()))?;
    let mut digest = [0; 32];
    // SAFETY: valid pointers and lengths.
    unsafe { CC_SHA256(data.as_ptr().cast(), len, digest.as_mut_ptr()) };
    Ok(digest)
}

/// The program's one loader. All its state is shared, so every copy of this is the same loader.
#[derive(Clone, Copy, Debug, Default)]
pub struct Loader;

impl Loader {
    pub fn image(&self, base: u64) -> Option<&'static LoadedImage> {
        image_at(base).filter(|image| image.base == base)
    }
    /// The image an address lies in.
    pub fn image_at(&self, address: u64) -> Option<&'static LoadedImage> {
        IMAGES
            .contains(&address)
            .then(|| image_at(address))
            .flatten()
    }
    /// By file name, in any case.
    pub fn image_named(&self, name: &str) -> Option<&'static LoadedImage> {
        self.images()
            .find(|image| image.name.eq_ignore_ascii_case(name))
    }
    pub fn images(&self) -> impl Iterator<Item = &'static LoadedImage> {
        (0..SLOTS as u32).filter_map(|slot| image_at(image_base(slot)))
    }

    fn load_checked(
        &self,
        image: &'static ConvertedImage,
        file: &Path,
        windows: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        // SAFETY: made by the converter (or by a test), as `ConvertedImage` says.
        let (name, functions) = unsafe { image.parts() };
        let name = name.to_string_lossy().to_ascii_lowercase();
        let offset = image.base.wrapping_sub(IMAGES.start);
        if !offset.is_multiple_of(IMAGE_SLOT) || !IMAGES.contains(&image.base) {
            return Err(HostError(format!("{:#x} is not an image slot", image.base)));
        }
        let _one_at_a_time = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = &LOADED[(offset / IMAGE_SLOT) as usize];
        if !slot.load(Ordering::Acquire).is_null() {
            return Err(HostError("the slot is taken".into()));
        }
        let data = std::fs::read(file)
            .map_err(|e| HostError(format!("cannot read {}: {e}", file.display())))?;
        if sha256(&data)? != image.file_sha256 {
            return Err(HostError(
                "this is not the file that was converted (another SHA-256)".into(),
            ));
        }
        let headers = Headers::read(Bytes(&data))?;
        if (headers.size, headers.preferred_base, headers.entry)
            != (image.size, image.preferred_base, image.entry_rva)
            || u64::from(headers.size) > IMAGE_SLOT
        {
            return Err(HostError(
                "size, base or start differ from the converter's".into(),
            ));
        }
        let dense = dense_table(functions, headers.size)?;

        // Everything that can go wrong with the file goes wrong in this copy, before any game memory exists.
        let mut memory = vec![0; headers.size as usize];
        headers.lay_out(Bytes(&data), &mut memory)?;
        drop(data);
        let moved = relocate(&headers, &mut memory, image.base)?;
        let imports = headers.imports(Bytes(&memory))?;
        for import in &imports {
            let address = self.bind(import, windows)?;
            memory[import.slot as usize..][..8].copy_from_slice(&address.to_le_bytes());
        }
        let thread_data = headers.thread_data(Bytes(&memory), image.base)?;

        let range = MemoryRange {
            address: image.base,
            size: u64::from(headers.size),
        };
        let mapped = range.size.next_multiple_of(HOST_PAGE);
        environment::map(range.address, mapped)?;
        let thread_data = thread_data
            .map(|data| {
                let template = memory
                    .get(data.template.start as usize..data.template.end as usize)
                    .unwrap_or_default();
                let template = template.to_vec();
                let at = data.index_at as usize;
                let place = memory
                    .get_mut(at..at + 4)
                    .ok_or_else(|| HostError("no place for the thread index".into()))?;
                let index = environment::add_template(template, data.zeros as usize)?;
                place.copy_from_slice(&index.to_le_bytes());
                Ok::<_, HostError>((index, data))
            })
            .transpose()
            .inspect_err(|_| environment::unmap(range.address, mapped))?;
        // SAFETY: just mapped, writable, and nobody else knows of it yet.
        unsafe {
            std::ptr::copy_nonoverlapping(memory.as_ptr(), image.base as *mut u8, memory.len());
        }
        let pages = protections(&headers);
        // SAFETY: just mapped, in whole macOS pages.
        unsafe { page_flags::apply(image.base, &pages, 0..pages.len()) };
        let slot_index = (offset / IMAGE_SLOT) as usize;
        let loaded = Box::new(LoadedImage {
            name,
            base: image.base,
            headers,
            imports,
            moved,
            thread_data,
            functions,
            first: functions.first().map_or(0, |f| f.rva),
            dense,
            pages: Mutex::new(pages),
        });
        let raw = Box::into_raw(loaded);
        // SAFETY: `raw` is leaked for the lifetime of the process, so its `dense` buffer never moves or frees.
        let loaded_ref = unsafe { &*raw };
        let table = &hn_slot_tables[slot_index];
        table
            .dense
            .store(loaded_ref.dense.as_ptr().cast_mut(), Ordering::Relaxed);
        table.base.store(loaded_ref.base, Ordering::Relaxed);
        table.first.store(loaded_ref.first, Ordering::Relaxed);
        table
            .len
            .store(loaded_ref.dense.len() as u32, Ordering::Release);
        slot.store(raw, Ordering::Release);
        Ok(range)
    }

    fn bind(&self, import: &Import, windows: &dyn Win32Host) -> HostResult<u64> {
        if let Some(image) = self.image_named(&import.dll) {
            let name: &str = match windows.in_front_of(&import.dll, &import.name) {
                Some(InFront::Ours(function)) => return Ok(call::address_of(&function)),
                Some(InFront::Export(other)) => other,
                None => &import.name,
            };
            return self
                .export(image.base, name)
                .ok_or_else(|| HostError(format!("{} has no {name}", import.dll)));
        }
        match windows.function(&import.dll, &import.name) {
            Some(function) => Ok(call::address_of(&function)),
            None => Err(HostError(format!(
                "nobody knows {}!{}",
                import.dll, import.name
            ))),
        }
    }
}

fn dense_table(functions: &[ConvertedFunction], size: u32) -> HostResult<Vec<u32>> {
    let (Some(first), Some(last)) = (functions.first(), functions.last()) else {
        return Ok(Vec::new());
    };
    if last.rva >= size || !functions.is_sorted_by(|a, b| a.rva < b.rva) {
        return Err(HostError(
            "the converter's list of functions is not in order".into(),
        ));
    }
    let mut dense = vec![0; (last.rva - first.rva) as usize + 1];
    for (n, function) in functions.iter().enumerate() {
        dense[(function.rva - first.rva) as usize] = n as u32 + 1;
    }
    Ok(dense)
}

fn relocate(headers: &Headers, memory: &mut [u8], base: u64) -> HostResult<usize> {
    let places = headers.relocations(Bytes(memory))?;
    for place in &places {
        let at = place.rva as usize;
        let old = Bytes(memory).u64(at)?;
        // An address in the image, or its end. Anything else would be a number we have no business changing.
        match old.checked_sub(headers.preferred_base) {
            Some(offset) if offset <= u64::from(headers.size) => {
                memory[at..at + 8].copy_from_slice(&(base + offset).to_le_bytes());
            }
            _ => {
                return Err(HostError(format!(
                    "relocation at {at:#x} holds {old:#x}, outside the image"
                )));
            }
        }
    }
    Ok(places.len())
}

fn protections(headers: &Headers) -> Vec<u32> {
    let mut pages = vec![page_flags::READ_ONLY; u64::from(headers.size).div_ceil(PAGE) as usize];
    for section in &headers.sections {
        let first = (u64::from(section.rva) / PAGE) as usize;
        let end = u64::from(section.rva + section.size).div_ceil(PAGE) as usize;
        pages[first..end].fill(match (section.code, section.writable) {
            (true, true) => page_flags::EXECUTE_WRITE_COPY,
            (true, false) => page_flags::EXECUTE_READ,
            (false, true) => page_flags::WRITE_COPY,
            (false, false) => page_flags::READ_ONLY,
        });
    }
    pages
}

impl ImageLoader for Loader {
    fn load(
        &self,
        image: &'static ConvertedImage,
        file: &Path,
        windows: &dyn Win32Host,
    ) -> HostResult<MemoryRange> {
        self.load_checked(image, file, windows)
            .map_err(|e| HostError(format!("{}: {e}", file.display())))
    }
    fn function_at(&self, target: u64) -> Option<GuestFn> {
        call::function_at(target)
    }
    fn address_of(&self, function: &HostFunction) -> u64 {
        call::address_of(function)
    }
    fn export(&self, image_base: u64, name: &str) -> Option<u64> {
        let image = self.image(image_base)?;
        match image.headers.export(image.bytes(), name) {
            Ok(Some(Export::At(rva))) => Some(image.base + u64::from(rva)),
            Ok(Some(Export::Forwarded(to))) => {
                let (dll, name) = to.rsplit_once('.')?;
                match self.image_named(&format!("{dll}.dll")) {
                    Some(other) => self.export(other.base, name),
                    None => loud_stop(&format!("{}!{name} leads to {to}", image.name)),
                }
            }
            Ok(None) => None,
            Err(e) => loud_stop(&format!("the exports of {}: {e}", image.name)),
        }
    }
    fn create_thread_environment(&self, stack: MemoryRange) -> HostResult<NonNull<u8>> {
        environment::create(stack)
    }
    unsafe fn free_thread_environment(&self, block: NonNull<u8>) {
        // SAFETY: the caller's promise.
        unsafe { environment::free(block) }
    }
}
