//! Every program that Apple's driver has for copies between memory and textures.
//!
//! The driver does not make one program for all copies. Which one a copy gets depends on how its size lies on tiles of
//! 16 and 32 blocks; and up to 32 blocks a side, as with the letters of a page of text, on the exact size. So a list of
//! copies that matches were seen to make always lacks some: a readback of 28 rows had a program that one of 27 rows has
//! not. But there is an end to them. Found by copying with a pause after each, in an app that had never run, and
//! counting Metal's "Compiling Shader" lines (work/reports/57).
//!
//! What is left out: tiny levels of textures whose sides are no powers of two. Those come out of the game's own files,
//! and the games' lists have them.
use crate::{
    Res,
    gpu::{Buffer, Copy, Gpu, Part, Rows, Texture, size},
    shapes::{CopyShape, Shape, ShapeList},
    warmup::{Sheet, Solid, layout},
};
use hn_shaders::formats::TextureFormat;
use objc2::rc::autoreleasepool;
use objc2_metal::{MTLBlitOption, MTLTextureUsage};

/// Sides in blocks that lie differently on the tiles: less than one, one, more than one, two, more, three, four.
const SIDES: [usize; 8] = [1, 7, 16, 17, 32, 33, 48, 64];
/// From here on the exact number of blocks no longer matters.
const EXACT: usize = 33;
/// Whole textures with all their levels.
const CHAINS: [(usize, usize); 12] = [
    (256, 256),
    (256, 32),
    (32, 256),
    (37, 91),
    (101, 57),
    (291, 35),
    (23, 201),
    (199, 250),
    (20, 281),
    (17, 17),
    (16, 128),
    (128, 16),
];

/// One copy: the level, how many blocks wide and high, and whether it is a readback too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    level: usize,
    blocks: (usize, usize),
    back: bool,
}

/// A texture and what is copied into it and out of it.
#[derive(Clone, Debug)]
struct Sized {
    sheet: Sheet,
    usage: MTLTextureUsage,
    side: usize,
    bytes: usize,
    pieces: Vec<Piece>,
}

fn levels(width: usize, height: usize) -> usize {
    width.max(height).ilog2() as usize + 1
}

/// `blocks` is the size of the largest level.
fn sized(
    f: &TextureFormat,
    solid: Solid,
    blocks: (usize, usize),
    levels: usize,
    usage: MTLTextureUsage,
    pieces: Vec<Piece>,
) -> Sized {
    Sized {
        sheet: Sheet {
            format: f.metal.0 as u32,
            solid,
            width: (blocks.0 * f.side) as u16,
            height: (blocks.1 * f.side) as u16,
            levels: levels as u8,
            slices: 1,
        },
        usage,
        side: f.side,
        bytes: f.bytes,
        pieces,
    }
}

const PLAIN: MTLTextureUsage = MTLTextureUsage(0);
/// May be looked at in another format. The driver then packs it in another way.
const VIEWED: MTLTextureUsage = MTLTextureUsage::PixelFormatView;

fn list(formats: &[TextureFormat]) -> Vec<Sized> {
    let mut all = vec![];
    let whole = |level, blocks, back| {
        vec![Piece {
            level,
            blocks,
            back,
        }]
    };
    for f in formats {
        // Parts of a larger texture, one or two layers deep, and every number of rows.
        let pairs = SIDES.iter().flat_map(|&w| SIDES.map(|h| (w, h)));
        let rows = [16, 32, 33]
            .into_iter()
            .flat_map(|w| (1..=EXACT + 1).map(move |h| (w, h)));
        let part = |blocks| Piece {
            level: 0,
            blocks,
            back: true,
        };
        let parts: Vec<_> = pairs.clone().map(part).collect();
        let more: Vec<_> = pairs.chain(rows).map(part).collect();
        for usage in [PLAIN, VIEWED] {
            all.push(sized(f, Solid::Flat, (64, 64), 1, usage, more.clone()));
            all.push(sized(f, Solid::Deep(2), (64, 64), 1, usage, parts.clone()));
        }
        for (w, h) in CHAINS {
            let n = levels(w * f.side, h * f.side);
            let each = |level: usize| {
                let blocks =
                    |side: usize| -> usize { ((side * f.side) >> level).max(1).div_ceil(f.side) };
                Piece {
                    level,
                    blocks: (blocks(w), blocks(h)),
                    back: false,
                }
            };
            let pieces = (0..n).map(each).collect();
            all.push(sized(f, Solid::Flat, (w, h), n, PLAIN, pieces));
        }
        if f.side == 1 {
            for side in (0..7).map(|n| 1usize << n) {
                for usage in [PLAIN, VIEWED] {
                    let pieces = whole(0, (side, side), false);
                    let solid = Solid::Deep(side as u16);
                    all.push(sized(f, solid, (side, side), 1, usage, pieces));
                }
            }
        }
    }
    // The exact small sizes: one format stands for all with blocks of as many bytes.
    let mut seen = std::collections::BTreeSet::new();
    for f in formats.iter().filter(|f| seen.insert((f.side, f.bytes))) {
        for (w, h) in (1..=EXACT).flat_map(|w| (1..=EXACT).map(move |h| (w, h))) {
            all.push(sized(
                f,
                Solid::Flat,
                (w, h),
                1,
                PLAIN,
                whole(0, (w, h), true),
            ));
            all.push(sized(
                f,
                Solid::Flat,
                (w, h),
                1,
                VIEWED,
                whole(0, (w, h), false),
            ));
            // The same size as a lower level of a texture that is large enough to be packed.
            let level = if w.max(h) >= 4 { 2 } else { 4 };
            all.push(sized(
                f,
                Solid::Flat,
                (w << level, h << level),
                level + 1,
                PLAIN,
                whole(level, (w, h), false),
            ));
        }
    }
    all
}

impl Sized {
    fn rows(&self, p: Piece, back: bool) -> Rows {
        let depth = match self.sheet.solid {
            Solid::Deep(n) => usize::from(n),
            _ => 1,
        };
        // The game's staging textures begin their rows on 256-byte lines; what it uploads has nothing between them.
        let row = p.blocks.0 * self.bytes;
        let row = if back { row.next_multiple_of(256) } else { row };
        let pixels = |blocks: usize, level: u16| {
            (blocks * self.side).min((usize::from(level) >> p.level).max(1))
        };
        Rows {
            row,
            image: row * p.blocks.1,
            size: size(
                pixels(p.blocks.0, self.sheet.width),
                pixels(p.blocks.1, self.sheet.height),
                depth,
            ),
            plane: MTLBlitOption::None,
        }
    }
}

fn copy(gpu: &Gpu, some: &[Sized]) -> Res<usize> {
    let made = autoreleasepool(|_| {
        let textures = some
            .iter()
            .map(|s| s.sheet.texture(gpu, s.usage))
            .collect::<Res<Vec<Texture>>>()?;
        textures.iter().for_each(|t| gpu.keep_texture(t));
        let mut all = vec![];
        for (s, texture) in some.iter().zip(&textures) {
            for &p in &s.pieces {
                all.push((texture, p.level, s.rows(p, false), false));
                if p.back {
                    all.push((texture, p.level, s.rows(p, true), true));
                }
            }
        }
        let largest = all.iter().map(|(.., r, _)| r.image * r.size.depth).max();
        let largest = largest.unwrap_or(1);
        let (from, to) = (
            Buffer::new(&gpu.device, &[], largest)?,
            Buffer::new(&gpu.device, &[], largest)?,
        );
        gpu.keep(&from);
        gpu.keep(&to);
        let copies: Vec<_> = all
            .iter()
            .map(|&(texture, level, rows, back)| {
                let part = Part {
                    texture,
                    level,
                    slice: 0,
                };
                match back {
                    false => Copy::ToTexture {
                        from: &from,
                        offset: 0,
                        to: part,
                        rows,
                    },
                    true => Copy::ToBuffer {
                        from: part,
                        to: &to,
                        offset: 0,
                        rows,
                    },
                }
            })
            .collect();
        // SAFETY: the buffers are as large as the largest copy, and every piece lies inside its level. Many write to the
        // same place, all of them the same zeros, and nobody reads them.
        gpu.run(|c| unsafe { c.copy(&copies) })?;
        Ok(copies.len())
    });
    gpu.forget_all();
    made
}

/// Makes every one of those copies once. The first time after installing, or after a macOS update, the driver then
/// compiles for about half a minute in the background; afterwards this takes a second or two. Gives their number.
pub fn run(gpu: &Gpu) -> Res<usize> {
    let mut formats = vec![];
    for allowed in gpu.list.iter() {
        if let Shape::Copy(CopyShape::BufferToTexture(format)) = allowed.shape() {
            let f = layout(*format)?;
            // Depth goes over whole and in two planes, which `warmup::run` does.
            if !f.depth {
                formats.push(f);
            }
        }
    }
    let mut done = 0;
    for some in list(&formats).chunks(64) {
        done += copy(gpu, some).map_err(|e| format!("warm-up of copies: {e}"))?;
    }
    Ok(done)
}

/// A list of shapes with every copy and nothing of a game's own.
pub fn shapes() -> Res<ShapeList> {
    ShapeList::for_packages(&[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_shaders::formats::texture_format;

    /// DXGI: 28 R8G8B8A8, 85 B5G6R5, 71 BC1, 77 BC3.
    fn formats() -> Vec<TextureFormat> {
        [28, 85, 71, 77].map(|n| texture_format(n).unwrap()).into()
    }

    fn has(all: &[Sized], f: &TextureFormat, blocks: (usize, usize), back: bool) -> bool {
        all.iter().any(|s| {
            s.sheet.format == f.metal.0 as u32
                && s.pieces
                    .iter()
                    .any(|p| p.blocks == blocks && (p.back || !back))
        })
    }

    /// Halo 4 read 28 rows of an R5G6B5 texture back, and no list had that number of rows.
    #[test]
    fn every_number_of_rows_goes_both_ways_in_every_format() {
        let formats = formats();
        let all = list(&formats);
        for f in &formats {
            for (w, h) in [16, 32, 33]
                .iter()
                .flat_map(|&w| (1..=33).map(move |h| (w, h)))
            {
                assert!(has(&all, f, (w, h), true), "{w} x {h} of {:?}", f.metal);
            }
        }
    }

    /// A letter on a page of text is up to 32 x 32, and each size has a program of its own.
    #[test]
    fn every_small_size_is_there_for_blocks_of_as_many_bytes() {
        let all = list(&formats());
        for (bytes, side) in [(4, 1), (2, 1), (8, 4), (16, 4)] {
            let same = |s: &&Sized| (s.bytes, s.side) == (bytes, side);
            let there: std::collections::BTreeSet<_> = all
                .iter()
                .filter(same)
                .flat_map(|s| s.pieces.iter().map(|p| p.blocks))
                .collect();
            for (w, h) in (1..=32).flat_map(|w| (1..=32).map(move |h| (w, h))) {
                assert!(there.contains(&(w, h)), "{w} x {h}, {bytes} bytes");
            }
        }
    }

    /// Metal ends the program for a copy past its level, so nothing may leave it, and a buffer must hold what it says.
    #[test]
    fn every_piece_lies_inside_its_level() {
        for s in list(&formats()) {
            for &p in &s.pieces {
                assert!(p.level < s.sheet.levels.into(), "{s:?}");
                let level = |n: u16| (usize::from(n) >> p.level).max(1);
                for back in [false, true] {
                    let r = s.rows(p, back);
                    let (w, h) = (r.size.width, r.size.height);
                    assert!(w > 0 && w <= level(s.sheet.width), "{s:?}");
                    assert!(h > 0 && h <= level(s.sheet.height), "{s:?}");
                    assert!(r.row >= w.div_ceil(s.side) * s.bytes, "{s:?}");
                    assert_eq!(r.image, r.row * h.div_ceil(s.side), "{s:?}");
                    // Metal wants whole blocks, except at the edge of the level.
                    assert!(w % s.side == 0 || w == level(s.sheet.width), "{s:?}");
                    assert!(h % s.side == 0 || h == level(s.sheet.height), "{s:?}");
                }
            }
        }
    }

    #[test]
    fn the_gpu_takes_a_batch_of_every_kind() {
        let gpu = Gpu::new(crate::device().unwrap(), shapes().unwrap()).unwrap();
        let all = list(&formats());
        // Every 97th texture: all kinds, and the test stays short.
        let some: Vec<_> = all.into_iter().step_by(97).collect();
        assert!(some.iter().any(|s| s.side == 4) && some.iter().any(|s| s.side == 1));
        assert!(copy(&gpu, &some).unwrap() > some.len());
    }
}
