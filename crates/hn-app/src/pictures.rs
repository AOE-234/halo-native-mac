//! Where finished pictures go when nothing is shown: to PNG files at chosen game steps, and to the referee's recorder.
use hn_abi::{HostError, HostResult};
use hn_present::Picture;
use std::{fs, path::PathBuf};

/// The pictures to keep. A picture is due at the first frame at or after its step, as in the referee's recordings.
pub struct Album {
    folder: PathBuf,
    /// Rising.
    due: Vec<u32>,
}

impl Album {
    pub fn new(folder: PathBuf, mut due: Vec<u32>) -> HostResult<Self> {
        due.sort_unstable();
        due.dedup();
        if !due.is_empty() {
            fs::create_dir_all(&folder)
                .map_err(|e| HostError(format!("{}: {e}", folder.display())))?;
        }
        Ok(Self { folder, due })
    }

    /// Called for every finished picture, in order, without the turn.
    pub fn see(&mut self, picture: &Picture<'_>) -> HostResult<()> {
        let step = picture.info.game_step as u32;
        #[cfg(not(feature = "default-hooks"))]
        tell_the_referee(step, picture);
        while self.due.first().is_some_and(|&due| step >= due) {
            let due = self.due.remove(0);
            let file = self.folder.join(format!("tick-{due:04}.png"));
            let data = png(picture)?;
            fs::write(&file, data).map_err(|e| HostError(format!("{}: {e}", file.display())))?;
            println!(
                "picture {} at step {step}: {}",
                picture.info.number,
                file.display()
            );
        }
        Ok(())
    }
}

#[cfg(not(feature = "default-hooks"))]
fn tell_the_referee(step: u32, picture: &Picture<'_>) {
    unsafe extern "C" {
        fn hn_referee_wants_frame(tick: u32) -> bool;
        fn hn_referee_frame(
            tick: u32,
            width: u32,
            height: u32,
            row_bytes: usize,
            pixels: *const u8,
            rgba: bool,
        );
    }
    // SAFETY: the referee's two functions; the picture has `height` rows of `width` pixels.
    unsafe {
        if step > 0 && hn_referee_wants_frame(step) {
            let row = picture.width as usize * 4;
            let pixels = picture.bgra.as_ptr();
            hn_referee_frame(step, picture.width, picture.height, row, pixels, false);
        }
    }
}

#[link(name = "z")]
unsafe extern "C" {
    // macOS' own zlib.
    fn compress2(to: *mut u8, room: *mut u64, from: *const u8, len: u64, level: i32) -> i32;
    fn compressBound(len: u64) -> u64;
    fn crc32(before: u64, data: *const u8, len: u32) -> u64;
}

/// The picture as a PNG file, without its alpha.
fn png(picture: &Picture<'_>) -> HostResult<Vec<u8>> {
    let mut rows = Vec::with_capacity((picture.width as usize * 3 + 1) * picture.height as usize);
    for row in picture.bgra.chunks_exact(picture.width as usize * 4) {
        rows.push(0); // no filter
        for &[b, g, r, _] in row.as_chunks::<4>().0 {
            rows.extend([r, g, b]);
        }
    }
    // SAFETY: valid pointers with the lengths given; zlib says how much room it needs at most.
    let packed = unsafe {
        let mut room = compressBound(rows.len() as u64);
        let mut packed = vec![0; room as usize];
        if compress2(
            packed.as_mut_ptr(),
            &mut room,
            rows.as_ptr(),
            rows.len() as u64,
            6,
        ) != 0
        {
            return Err(HostError("zlib did not pack a picture".into()));
        }
        packed.truncate(room as usize);
        packed
    };
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(name);
        out.extend(data);
        // SAFETY: a live slice.
        let sum = unsafe { crc32(0, out[start..].as_ptr(), (out.len() - start) as u32) };
        out.extend((sum as u32).to_be_bytes());
    };
    let size = [picture.width.to_be_bytes(), picture.height.to_be_bytes()].concat();
    // 8 bits for each of red, green and blue.
    chunk(b"IHDR", &[&size[..], &[8, 2, 0, 0, 0]].concat());
    chunk(b"IDAT", &packed);
    chunk(b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_is_whole() {
        let bgra = [1, 2, 3, 0, 4, 5, 6, 0];
        let picture = Picture {
            info: Default::default(),
            width: 2,
            height: 1,
            bgra: &bgra,
        };
        let file = png(&picture).unwrap();
        assert_eq!(file[..8], *b"\x89PNG\r\n\x1a\n");
        assert_eq!(file[16..24], [0, 0, 0, 2, 0, 0, 0, 1]);
        // The checksum every PNG ends with.
        assert_eq!(file[file.len() - 8..], *b"IEND\xae\x42\x60\x82");
    }
}
