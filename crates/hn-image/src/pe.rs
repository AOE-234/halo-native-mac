//! Reads the parts of a 64-bit Windows image that loading needs. Works on the bytes of the file or on the mapped image;
//! every read is checked, so a damaged file is an error in words and never a fault.
use hn_abi::{
    HostError, HostResult,
    memory::{Relocation, RelocationKind},
};
use std::ops::Range;

const AMD64: u16 = 0x8664;
const PE32_PLUS: u16 = 0x20b;

fn err<T>(text: impl Into<String>) -> HostResult<T> {
    Err(HostError(text.into()))
}

/// Little-endian numbers at checked places.
#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn slice(self, at: usize, len: usize) -> HostResult<&'a [u8]> {
        match at.checked_add(len).and_then(|end| self.0.get(at..end)) {
            Some(bytes) => Ok(bytes),
            None => err(format!(
                "the file ends before {at:#x}+{len:#x} (it has {:#x} bytes)",
                self.0.len()
            )),
        }
    }
    pub fn u16(self, at: usize) -> HostResult<u16> {
        let b = self.slice(at, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(self, at: usize) -> HostResult<u32> {
        let b = self.slice(at, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn u64(self, at: usize) -> HostResult<u64> {
        Ok(u64::from(self.u32(at)?) | u64::from(self.u32(at + 4)?) << 32)
    }
    /// A C string of plain letters, as names in images are.
    pub fn name(self, at: usize) -> HostResult<&'a str> {
        let rest = self.0.get(at..).unwrap_or_default();
        let Some(len) = rest.iter().take(4096).position(|&b| b == 0) else {
            return err(format!("no end to the name at {at:#x}"));
        };
        std::str::from_utf8(&rest[..len])
            .or_else(|_| err(format!("the name at {at:#x} is not text")))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub rva: u32,
    pub size: u32,
    pub writable: bool,
    /// Code for the original processor. To us it is data like any other (plan 1.2).
    pub code: bool,
    file: Range<usize>,
}

/// A directory of the image: offset and size, both 0 when there is none.
pub type Directory = Range<u32>;

#[derive(Clone, Debug)]
pub struct Headers {
    pub preferred_base: u64,
    pub size: u32,
    pub entry: u32,
    headers_size: u32,
    pub sections: Vec<Section>,
    exports: Directory,
    imports: Directory,
    relocations: Directory,
    tls: Directory,
    delay_imports: Directory,
}

/// What an import asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub dll: String,
    /// The name, or `#5` for number 5.
    pub name: String,
    /// Where the address goes.
    pub slot: u32,
    /// Windows looks a delayed one up at its first call; we bind it with the others.
    pub delayed: bool,
}

/// The image's template for thread data. Addresses are offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadData {
    pub template: Range<u32>,
    pub zeros: u32,
    pub index_at: u32,
    pub callbacks: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Export {
    At(u32),
    /// `DLL.name`: another file has it.
    Forwarded(String),
}

impl Headers {
    pub fn read(file: Bytes) -> HostResult<Self> {
        if file.slice(0, 2)? != b"MZ" {
            return err("not a Windows program: no MZ at the start");
        }
        let pe = file.u32(0x3c)? as usize;
        if file.slice(pe, 4)? != b"PE\0\0" {
            return err("not a Windows program: no PE header");
        }
        let machine = file.u16(pe + 4)?;
        let optional = pe + 24;
        if machine != AMD64 || file.u16(optional)? != PE32_PLUS {
            return err(format!("not a 64-bit Intel image (machine {machine:#x})"));
        }
        let size = file.u32(optional + 56)?;
        let directories = file.u32(optional + 108)?;
        let directory = |n: u32| -> HostResult<Directory> {
            if n >= directories {
                return Ok(0..0);
            }
            let at = optional + 112 + 8 * n as usize;
            let (start, len) = (file.u32(at)?, file.u32(at + 4)?);
            match start.checked_add(len) {
                Some(end) if end <= size => Ok(start..end),
                _ => err(format!("directory {n} lies outside the image")),
            }
        };
        let mut sections = Vec::new();
        let table = optional + file.u16(pe + 20)? as usize;
        for n in 0..file.u16(pe + 6)? as usize {
            let at = table + 40 * n;
            let raw = file.slice(at, 8)?;
            let name = String::from_utf8_lossy(raw)
                .trim_end_matches('\0')
                .to_string();
            let (virtual_size, rva) = (file.u32(at + 8)?, file.u32(at + 12)?);
            let (raw_size, raw_at) = (file.u32(at + 16)?, file.u32(at + 20)? as usize);
            let section_size = if virtual_size == 0 {
                raw_size
            } else {
                virtual_size
            };
            if rva
                .checked_add(section_size)
                .is_none_or(|end| end > size || !rva.is_multiple_of(4096))
            {
                return err(format!("section {name} lies outside the image"));
            }
            let in_file = raw_size.min(section_size) as usize;
            file.slice(raw_at, in_file)?;
            let flags = file.u32(at + 36)?;
            sections.push(Section {
                name,
                rva,
                size: section_size,
                writable: flags & 0x8000_0000 != 0,
                code: flags & 0x2000_0000 != 0,
                file: raw_at..raw_at + in_file,
            });
        }
        let headers_size = file.u32(optional + 60)?;
        file.slice(0, headers_size as usize)?;
        if headers_size > size {
            return err("the headers are larger than the image");
        }
        Ok(Self {
            preferred_base: file.u64(optional + 24)?,
            size,
            entry: file.u32(optional + 16)?,
            headers_size,
            sections,
            exports: directory(0)?,
            imports: directory(1)?,
            relocations: directory(5)?,
            tls: directory(9)?,
            delay_imports: directory(13)?,
        })
    }

    /// Copies headers and sections to where Windows puts them. `image` has [`size`](Self::size) bytes, all zero.
    pub fn lay_out(&self, file: Bytes, image: &mut [u8]) -> HostResult<()> {
        let headers = self.headers_size as usize;
        image[..headers].copy_from_slice(file.slice(0, headers)?);
        for section in &self.sections {
            let bytes = file.slice(section.file.start, section.file.len())?;
            let at = section.rva as usize;
            image[at..at + bytes.len()].copy_from_slice(bytes);
        }
        Ok(())
    }

    /// Every place that holds an address, in file order.
    pub fn relocations(&self, image: Bytes) -> HostResult<Vec<Relocation>> {
        let mut found = Vec::new();
        let mut at = self.relocations.start;
        while at < self.relocations.end {
            let (page, size) = (image.u32(at as usize)?, image.u32(at as usize + 4)?);
            if size < 8 || size % 2 != 0 || size > self.relocations.end - at {
                return err(format!("damaged relocation block at {at:#x}"));
            }
            for entry in (at + 8..at + size).step_by(2) {
                let entry = image.u16(entry as usize)?;
                let rva = page.saturating_add(u32::from(entry & 0xfff));
                match entry >> 12 {
                    0 => {} // filler
                    10 if self.size.checked_sub(8).is_some_and(|last| rva <= last) => {
                        found.push(Relocation {
                            rva,
                            kind: RelocationKind::Address64,
                        })
                    }
                    kind => return err(format!("relocation of kind {kind} at {rva:#x}")),
                }
            }
            at += size;
        }
        Ok(found)
    }

    pub fn imports(&self, image: Bytes) -> HostResult<Vec<Import>> {
        let mut found = Vec::new();
        if !self.imports.is_empty() {
            for n in 0.. {
                let at = self.imports.start as usize + 20 * n;
                let (names, dll, slots) =
                    (image.u32(at)?, image.u32(at + 12)?, image.u32(at + 16)?);
                if dll == 0 {
                    break;
                }
                let names = if names == 0 { slots } else { names };
                read_names(image, dll, names, slots, false, &mut found)?;
            }
        }
        if !self.delay_imports.is_empty() {
            for n in 0.. {
                let at = self.delay_imports.start as usize + 32 * n;
                let (flags, dll) = (image.u32(at)?, image.u32(at + 4)?);
                if dll == 0 {
                    break;
                }
                if flags & 1 == 0 {
                    return err("a delayed import from before 2003, with whole addresses");
                }
                let (slots, names) = (image.u32(at + 12)?, image.u32(at + 16)?);
                read_names(image, dll, names, slots, true, &mut found)?;
            }
        }
        Ok(found)
    }

    /// `base` is where the image lies, because this table holds whole addresses.
    pub fn thread_data(&self, image: Bytes, base: u64) -> HostResult<Option<ThreadData>> {
        if self.tls.is_empty() {
            return Ok(None);
        }
        let at = self.tls.start as usize;
        let offset = |address: u64| match address.checked_sub(base) {
            Some(rva) if rva <= u64::from(self.size) => Ok(rva as u32),
            _ => err(format!("thread data at {address:#x}, outside the image")),
        };
        let template = offset(image.u64(at)?)?..offset(image.u64(at + 8)?)?;
        if template.start > template.end {
            return err("thread data ends before it starts");
        }
        let mut callbacks = Vec::new();
        if image.u64(at + 24)? != 0 {
            let mut list = offset(image.u64(at + 24)?)? as usize;
            loop {
                let callback = image.u64(list)?;
                if callback == 0 {
                    break;
                }
                callbacks.push(offset(callback)?);
                list += 8;
            }
        }
        Ok(Some(ThreadData {
            template,
            zeros: image.u32(at + 32)?,
            index_at: offset(image.u64(at + 16)?)?,
            callbacks,
        }))
    }

    /// Looks for `name`, or for a number written `#5`.
    pub fn export(&self, image: Bytes, name: &str) -> HostResult<Option<Export>> {
        if self.exports.is_empty() {
            return Ok(None);
        }
        let table = self.exports.start as usize;
        let first_number = image.u32(table + 16)?;
        let functions = image.u32(table + 20)?;
        let index = if let Some(number) = name.strip_prefix('#') {
            match number.parse::<u32>().ok() {
                Some(n) if n >= first_number => n - first_number,
                _ => return Ok(None),
            }
        } else {
            let names = image.u32(table + 32)? as usize;
            // The names are sorted by their bytes.
            let (mut low, mut high) = (0, image.u32(table + 24)? as usize);
            loop {
                if low >= high {
                    return Ok(None);
                }
                let middle = low.midpoint(high);
                let here = image.name(image.u32(names + 4 * middle)? as usize)?;
                match here.cmp(name) {
                    std::cmp::Ordering::Less => low = middle + 1,
                    std::cmp::Ordering::Greater => high = middle,
                    std::cmp::Ordering::Equal => {
                        let numbers = image.u32(table + 36)? as usize;
                        break u32::from(image.u16(numbers + 2 * middle)?);
                    }
                }
            }
        };
        if index >= functions {
            return Ok(None);
        }
        let rva = image.u32(image.u32(table + 28)? as usize + 4 * index as usize)?;
        Ok(match rva {
            0 => None,
            rva if self.exports.contains(&rva) => {
                Some(Export::Forwarded(image.name(rva as usize)?.to_string()))
            }
            rva => Some(Export::At(rva)),
        })
    }
}

fn read_names(
    image: Bytes,
    dll: u32,
    names: u32,
    slots: u32,
    delayed: bool,
    found: &mut Vec<Import>,
) -> HostResult<()> {
    let dll = image.name(dll as usize)?;
    for n in 0.. {
        let entry = image.u64(names as usize + 8 * n as usize)?;
        if entry == 0 {
            break;
        }
        let name = if entry >> 63 != 0 {
            format!("#{}", entry & 0xffff)
        } else {
            image.name(entry as u32 as usize + 2)?.to_string()
        };
        let slot = slots + 8 * n;
        image.slice(slot as usize, 8)?;
        found.push(Import {
            dll: dll.to_string(),
            name,
            slot,
            delayed,
        });
    }
    Ok(())
}

#[test]
fn address_relocation_cannot_fit_in_a_tiny_image() {
    let headers = Headers {
        size: 7,
        entry: 0,
        preferred_base: 0,
        headers_size: 0,
        sections: Vec::new(),
        exports: 0..0,
        imports: 0..0,
        relocations: 0..10,
        tls: 0..0,
        delay_imports: 0..0,
    };
    assert!(
        headers
            .relocations(Bytes(&[0, 0, 0, 0, 10, 0, 0, 0, 0, 0xa0]))
            .is_err()
    );
}
