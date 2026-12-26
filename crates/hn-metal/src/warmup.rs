//! Runs the whole [`ShapeList`](crate::shapes::ShapeList) once, on small textures nobody sees. The first time after
//! installing or after a macOS update, Apple's driver compiles its own small programs for it; on every launch after that
//! it compiles nothing (work/reports/02b). It runs on every launch all the same: nobody knows whether macOS ever throws
//! those programs away.
use crate::{
    Res,
    gpu::{Buffer, Commands, Copy, Gpu, Part, Pass, Rows, Texture, TextureShape, size},
    shapes::{CopyShape, Depth, Format, Load, Shape, Store, Use},
};
use hn_shaders::formats::{self, TextureFormat};
use objc2::rc::autoreleasepool;
use objc2_metal::{
    MTLBlitOption, MTLDevice, MTLStorageMode, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};

/// The textures of one round.
#[derive(Clone, Copy, Debug)]
pub struct Round {
    pub width: usize,
    pub height: usize,
    /// Work on this level and slice of a bigger texture.
    pub level: usize,
    pub slice: usize,
    pub clear: f64,
    /// Added to what every texture may be used for.
    pub usage: MTLTextureUsage,
}

impl Default for Round {
    fn default() -> Self {
        Self {
            width: 64,
            height: 64,
            level: 0,
            slice: 0,
            clear: 0.0,
            usage: MTLTextureUsage(0),
        }
    }
}

pub(crate) fn layout(format: Format) -> Res<TextureFormat> {
    // Two Direct3D formats can share one of Metal's; as bytes they are the same, except for depth.
    let mut all = (1..=132).filter_map(|n| formats::texture_format(n).ok());
    all.find(|t| Format::from(t.metal) == format)
        .ok_or_else(|| format!("{format:?} is no texture format"))
}

impl Round {
    fn texture(&self, gpu: &Gpu, format: Format, samples: u32, target: bool) -> Res<Texture> {
        let mut s =
            TextureShape::plain(format, self.width << self.level, self.height << self.level);
        s.samples = samples;
        if samples == 1 {
            s.levels = self.level + 1;
            s.slices = self.slice + 1;
        }
        if target {
            s = s.target();
        }
        s.usage |= self.usage;
        let t = Texture::new(&gpu.device, s)?;
        gpu.keep_texture(&t);
        Ok(t)
    }

    fn part<'a>(&self, texture: &'a Texture) -> Part<'a> {
        let single = texture.shape.samples == 1;
        let (level, slice) = if single {
            (self.level, self.slice)
        } else {
            (0, 0)
        };
        Part {
            texture,
            level,
            slice,
        }
    }

    fn render(
        &self,
        gpu: &Gpu,
        c: &Commands,
        colors: &[Option<(Format, Use)>],
        depth: Option<Depth>,
        samples: u32,
    ) -> Res<()> {
        let made = |c: &Option<(Format, Use)>| {
            c.map(|(f, _)| self.texture(gpu, f, samples, true))
                .transpose()
        };
        let textures = colors.iter().map(made).collect::<Res<Vec<_>>>()?;
        let depths = depth
            .map(|d| self.texture(gpu, d.format(), samples, true))
            .transpose()?;
        let pass = Pass {
            colors: textures
                .iter()
                .zip(colors)
                .map(|(t, c)| {
                    t.as_ref()
                        .zip(*c)
                        .map(|(t, (_, how))| (self.part(t), how, [self.clear; 4]))
                })
                .collect(),
            depth: depths
                .as_ref()
                .zip(depth)
                .map(|(t, how)| (self.part(t), how, self.clear, (self.clear * 255.0) as u32)),
            resolve: None,
        };
        c.render(&pass, |_| ())
    }

    fn resolve(&self, gpu: &Gpu, c: &Commands, format: Format, samples: u32) -> Res<()> {
        let from = self.texture(gpu, format, samples, true)?;
        // Several samples have no levels, so both are the size of the level that is written.
        let flat = Self {
            width: self.width,
            height: self.height,
            level: 0,
            slice: 0,
            ..*self
        };
        let to = flat.texture(gpu, format, 1, true)?;
        let from = if self.level == 0 {
            from
        } else {
            flat.texture(gpu, format, samples, true)?
        };
        let pass = Pass {
            colors: vec![Some((
                Part::from(&from),
                (Load::Keep, Store::Keep),
                [0.0; 4],
            ))],
            depth: None,
            resolve: Some(Part::from(&to)),
        };
        c.render(&pass, |_| ())
    }

    /// Bytes, rows and size of the level, for each plane.
    fn rows(&self, format: Format) -> Res<Vec<Rows>> {
        let t = layout(format)?;
        let plane = |bytes: usize, plane| {
            let row = self.width.div_ceil(t.side) * bytes;
            let size = size(self.width, self.height, 1);
            Rows {
                row,
                image: row * self.height.div_ceil(t.side),
                size,
                plane,
            }
        };
        Ok(match t.depth {
            true => vec![
                plane(4, MTLBlitOption::DepthFromDepthStencil),
                plane(1, MTLBlitOption::StencilFromDepthStencil),
            ],
            false => vec![plane(t.bytes, MTLBlitOption::None)],
        })
    }

    fn copy(&self, gpu: &Gpu, c: &Commands, shape: CopyShape) -> Res<()> {
        let buffer = |len: usize| {
            let b = Buffer::new(&gpu.device, &[], len)?;
            gpu.keep(&b);
            Ok::<_, String>(b)
        };
        // SAFETY, for all: every texture and buffer is made for exactly the range that is copied.
        match shape {
            CopyShape::FillBuffer => {
                let b = buffer(self.width * self.height)?;
                unsafe { c.copy(&[Copy::Fill(&b, 7)]) }
            }
            CopyShape::BufferToBuffer => {
                let len = self.width * self.height;
                let (from, to) = (buffer(len)?, buffer(len)?);
                unsafe {
                    c.copy(&[Copy::Buffers {
                        from: &from,
                        to: &to,
                        at: (0, 0),
                        len,
                    }])
                }
            }
            CopyShape::BufferToTexture(f) | CopyShape::TextureToBuffer(f) => {
                let texture = self.texture(gpu, f, 1, false)?;
                let part = self.part(&texture);
                for rows in self.rows(f)? {
                    let b = buffer(rows.image)?;
                    {
                        let one = match shape {
                            CopyShape::BufferToTexture(_) => Copy::ToTexture {
                                from: &b,
                                offset: 0,
                                to: part,
                                rows,
                            },
                            _ => Copy::ToBuffer {
                                from: part,
                                to: &b,
                                offset: 0,
                                rows,
                            },
                        };
                        unsafe { c.copy(&[one]) }
                    }?;
                }
                Ok(())
            }
            CopyShape::TextureToTexture(f) => {
                let (from, to) = (
                    self.texture(gpu, f, 1, false)?,
                    self.texture(gpu, f, 1, false)?,
                );
                let size = size(self.width, self.height, 1);
                let one = Copy::Textures {
                    from: self.part(&from),
                    to: self.part(&to),
                    size,
                };
                unsafe { c.copy(&[one]) }
            }
            CopyShape::Mipmaps(f) => {
                let mut s = TextureShape::plain(f, self.width.max(2), self.height.max(2)).target();
                s.usage |= self.usage;
                s.levels = s.width.max(s.height).ilog2() as usize + 1;
                s.slices = self.slice + 1;
                let t = Texture::new(&gpu.device, s)?;
                gpu.keep_texture(&t);
                unsafe { c.copy(&[Copy::Mipmaps(&t)]) }
            }
        }
    }

    fn one(&self, gpu: &Gpu, c: &Commands, shape: &Shape) -> Res<()> {
        match shape {
            Shape::Render {
                colors,
                depth,
                samples,
            } => self.render(gpu, c, colors, *depth, *samples),
            Shape::Resolve { format, samples } => self.resolve(gpu, c, *format, *samples),
            Shape::Copy(shape) => self.copy(gpu, c, *shape),
        }
    }

    /// Runs every shape on the list once with these textures. Returns how many that were.
    pub fn run(&self, gpu: &Gpu) -> Res<usize> {
        self.run_only(gpu, |_| true)
    }

    pub fn run_only(&self, gpu: &Gpu, wanted: fn(&Shape) -> bool) -> Res<usize> {
        let shapes: Vec<_> = gpu.list.iter().filter(|a| wanted(a.shape())).collect();
        for batch in shapes.chunks(16) {
            let done = autoreleasepool(|_| {
                gpu.run(|c| {
                    for allowed in batch {
                        let shape = allowed.shape();
                        self.one(gpu, c, shape)
                            .map_err(|e| format!("warm-up of {shape:?}: {e}"))?;
                    }
                    Ok(())
                })
            });
            gpu.forget_all();
            done?;
        }
        Ok(shapes.len())
    }
}

/// The kinds of texture for which Apple's driver has programs of their own: plain, large, a lower level of an array, and
/// one that may be looked at in other formats. Found by running the list with one kind after the other.
fn kinds() -> [Round; 4] {
    let plain = Round::default();
    [
        plain,
        Round {
            width: 960,
            height: 360,
            clear: 1.0,
            ..plain
        },
        Round {
            level: 2,
            slice: 3,
            clear: 0.2,
            ..plain
        },
        Round {
            width: 20,
            height: 12,
            usage: MTLTextureUsage::PixelFormatView,
            ..plain
        },
    ]
}

/// A copy into one level of a texture: `MTLPixelFormat`, width, height, levels, and the level.
pub type Upload = (u32, u16, u16, u8, u8);

/// Copies once into each of these textures, batched so the driver sees fewer blocking waits.
pub fn uploads(gpu: &Gpu, all: &[Upload]) -> Res<usize> {
    for some in all.chunks(16) {
        let batch: Vec<Sheet> = some
            .iter()
            .map(|&(format, width, height, levels, _)| Sheet::flat(format, width, height, levels))
            .collect();
        copy_into(gpu, &batch, &|i, _| {
            let level = usize::from(some[i].4);
            level..level + 1
        })
        .map_err(|e| format!("warm-up of copies into {some:?}: {e}"))?;
    }
    Ok(all.len())
}

/// What a texture is made of. The driver's programs for copies differ by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solid {
    /// One picture.
    Flat,
    /// Six sides, `slices` of them.
    Cube,
    /// An array of pictures.
    Array,
    /// With this many layers of depth.
    Deep(u16),
}

/// A texture that a game copies into, whole or level by level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// `MTLPixelFormat`.
    pub format: u32,
    pub solid: Solid,
    pub width: u16,
    pub height: u16,
    pub levels: u8,
    pub slices: u16,
}

impl Sheet {
    pub const fn flat(format: u32, width: u16, height: u16, levels: u8) -> Self {
        Self {
            format,
            solid: Solid::Flat,
            width,
            height,
            levels,
            slices: 1,
        }
    }

    /// `usage` is added to what a texture for reading may be used for.
    pub(crate) fn texture(&self, gpu: &Gpu, usage: MTLTextureUsage) -> Res<Texture> {
        let mut shape = TextureShape::plain(
            Format(self.format),
            usize::from(self.width),
            usize::from(self.height),
        );
        shape.levels = self.levels.into();
        shape.slices = self.slices.into();
        shape.usage |= usage;
        let d = MTLTextureDescriptor::new();
        let (kind, depth, length) = match self.solid {
            Solid::Flat => (MTLTextureType::Type2D, 1, 1),
            Solid::Cube => (MTLTextureType::TypeCube, 1, 1),
            Solid::Array => (MTLTextureType::Type2DArray, 1, shape.slices),
            Solid::Deep(n) => (MTLTextureType::Type3D, usize::from(n), 1),
        };
        d.setTextureType(kind);
        d.setPixelFormat(shape.format.into());
        d.setStorageMode(MTLStorageMode::Private);
        d.setUsage(shape.usage);
        // SAFETY: a size Metal cannot make comes back as no texture.
        unsafe {
            d.setWidth(shape.width);
            d.setHeight(shape.height);
            d.setDepth(depth);
            d.setMipmapLevelCount(shape.levels);
            d.setArrayLength(length);
        }
        let raw = gpu.device.newTextureWithDescriptor(&d);
        let raw = raw.ok_or_else(|| format!("no texture for {self:?}"))?;
        Ok(Texture { raw, shape })
    }

    /// How this level lies in a buffer, with nothing between the rows. One entry for each plane.
    fn rows(&self, level: usize) -> Res<Vec<Rows>> {
        let round = Round {
            width: (usize::from(self.width) >> level).max(1),
            height: (usize::from(self.height) >> level).max(1),
            ..Round::default()
        };
        let mut rows = round.rows(Format(self.format))?;
        if let Solid::Deep(n) = self.solid {
            rows.iter_mut()
                .for_each(|r| r.size.depth = (usize::from(n) >> level).max(1));
        }
        Ok(rows)
    }
}

/// Copies into the given levels of all slices of these textures, in one submission.
fn copy_into(
    gpu: &Gpu,
    all: &[Sheet],
    levels: &dyn Fn(usize, &Sheet) -> std::ops::Range<usize>,
) -> Res<()> {
    let made = autoreleasepool(|_| {
        let mut textures = vec![];
        let mut places = vec![];
        let mut largest = 0;
        for (n, sheet) in all.iter().enumerate() {
            let texture = sheet.texture(gpu, MTLTextureUsage(0))?;
            gpu.keep_texture(&texture);
            textures.push(texture);
            for level in levels(n, sheet) {
                for rows in sheet.rows(level)? {
                    largest = largest.max(rows.image * rows.size.depth);
                    places.extend((0..usize::from(sheet.slices)).map(|s| (n, level, s, rows)));
                }
            }
        }
        // All of them read the same zeros.
        let from = Buffer::new(&gpu.device, &[], largest)?;
        gpu.keep(&from);
        let copies: Vec<_> = places
            .iter()
            .map(|&(n, level, slice, rows)| Copy::ToTexture {
                from: &from,
                offset: 0,
                to: Part {
                    texture: &textures[n],
                    level,
                    slice,
                },
                rows,
            })
            .collect();
        // SAFETY: the buffer is as large as the largest level, and no two copies write to the same place.
        gpu.run(|c| unsafe { c.copy(&copies) })
    });
    gpu.forget_all();
    made
}

/// Copies once into every level and slice of each of these textures, many in one submission.
pub fn sheets(gpu: &Gpu, all: &[Sheet]) -> Res<usize> {
    // Enough to be quick, few enough for the memory: 16 of 2048 x 2048 with 4 bytes are 0.4 GB.
    for some in all.chunks(16) {
        copy_into(gpu, some, &|_, s| 0..s.levels.into())
            .map_err(|e| format!("warm-up of copies into {some:?}: {e}"))?;
    }
    Ok(all.len())
}

/// Reads back render targets of these sizes, as games do with small pictures they have drawn: `MTLPixelFormat`, width
/// and height.
pub fn readbacks(gpu: &Gpu, all: &[(u32, u16, u16)]) -> Res<usize> {
    for batch in all.chunks(16) {
        let done = autoreleasepool(|_| {
            gpu.run(|c| {
                for &(format, width, height) in batch {
                    let round = Round {
                        width: width.into(),
                        height: height.into(),
                        usage: MTLTextureUsage::RenderTarget,
                        ..Round::default()
                    };
                    round
                        .copy(gpu, c, CopyShape::TextureToBuffer(Format(format)))
                        .map_err(|e| format!("warm-up of reading {width} x {height} back: {e}"))?;
                }
                Ok(())
            })
        });
        gpu.forget_all();
        done?;
    }
    Ok(all.len())
}

/// Lengths and places, `(length, from, to)`, for which the driver has different programs: by the largest of 1, 2, 4, 8
/// and 16 bytes that divides both the length and the place the bytes go to (work/reports/57). The games copy buffers of
/// 6, 12 or 4776 bytes to anywhere.
fn buffer_places() -> impl Iterator<Item = (usize, usize, usize)> {
    let lengths = (1..=32).chain(4096..4112);
    lengths.flat_map(|n| (0..16).flat_map(move |to| [(n, 0, to), (n, 1, to)]))
}

fn buffers(gpu: &Gpu) -> Res<usize> {
    let from = Buffer::new(&gpu.device, &[], 8192)?;
    let to = Buffer::new(&gpu.device, &[], 8192)?;
    gpu.keep(&from);
    gpu.keep(&to);
    let copies: Vec<_> = buffer_places()
        .map(|(len, a, b)| Copy::Buffers {
            from: &from,
            to: &to,
            at: (a, b),
            len,
        })
        .collect();
    // SAFETY: at most 4111 bytes from place 15 of 8192. They overlap, but all bytes are zeros and nobody reads them.
    let done = gpu.run(|c| unsafe { c.copy(&copies) });
    gpu.forget_all();
    done.map_err(|e| format!("warm-up of copies between buffers: {e}"))?;
    Ok(copies.len())
}

/// The warm-up before the menu: the whole list for every kind of texture. That covers render passes of any size.
///
/// Copies between buffers are all covered. Those into and out of textures are not: the driver chooses among more programs
/// by size and level. [`every_copy`](crate::every_copy) has those, and [`uploads`] the sizes that a game is known to copy.
///
/// Metal stores a new program a moment after it
/// made it, so a program that ends within that moment makes its last one again next time.
pub fn run(gpu: &Gpu) -> Res<usize> {
    let shapes: usize = kinds().iter().map(|r| r.run(gpu)).sum::<Res<_>>()?;
    Ok(shapes + buffers(gpu)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::ShapeList;
    use hn_shaders::package::Package;

    #[test]
    fn batched_uploads_run_across_multiple_chunks() {
        let device = crate::device().unwrap();
        let format = Format::from(objc2_metal::MTLPixelFormat::RGBA8Unorm);
        let empty = Package::new(vec![], vec![]).unwrap();
        let list = ShapeList::for_package(&empty).unwrap();
        let gpu = Gpu::new(device, list).unwrap();
        let raw_fmt = format.0;
        let all: Vec<Upload> = (0..20)
            .map(|i| {
                let level = (i % 3) as u8;
                (raw_fmt, 32, 32, 3, level)
            })
            .collect();
        assert_eq!(uploads(&gpu, &all).unwrap(), 20);
        assert_eq!(readbacks(&gpu, &[(raw_fmt, 32, 32); 20]).unwrap(), 20);
        assert_eq!(Round::default().run(&gpu).unwrap(), gpu.list.len());
    }

    /// Halo CE's first picture and Halo 2's first map copied buffers whose length or place 16 does not divide. The
    /// warm-up had one copy, of 4096 bytes to place 0.
    #[test]
    fn buffers_are_copied_at_every_alignment() {
        let class = |(n, _, to): (usize, usize, usize)| 1 << (n | to | 16).trailing_zeros();
        for short in [true, false] {
            let there: std::collections::BTreeSet<i32> = buffer_places()
                .filter(|p| (p.0 < 64) == short)
                .map(class)
                .collect();
            assert_eq!(there.into_iter().collect::<Vec<_>>(), [1, 2, 4, 8, 16]);
        }
        assert!(buffer_places().all(|(n, from, to)| n > 0 && n + from.max(to) <= 8192));
        let empty = Package::new(vec![], vec![]).unwrap();
        let list = ShapeList::for_package(&empty).unwrap();
        let gpu = Gpu::new(crate::device().unwrap(), list).unwrap();
        assert_eq!(buffers(&gpu).unwrap(), buffer_places().count());
    }

    /// A copy between buffers goes where it says, and touches nothing beside it.
    #[test]
    fn a_copy_between_buffers_keeps_to_its_places() {
        let empty = Package::new(vec![], vec![]).unwrap();
        let list = ShapeList::for_package(&empty).unwrap();
        let gpu = Gpu::new(crate::device().unwrap(), list).unwrap();
        let from = Buffer::new(&gpu.device, &(1..=32).collect::<Vec<u8>>(), 32).unwrap();
        let to = Buffer::new(&gpu.device, &[], 32).unwrap();
        gpu.keep(&from);
        gpu.keep(&to);
        let one = Copy::Buffers {
            from: &from,
            to: &to,
            at: (3, 9),
            len: 5,
        };
        // SAFETY: both ranges are inside their 32 bytes.
        gpu.run(|c| unsafe { c.copy(&[one]) }).unwrap();
        let mut wanted = [0; 32];
        wanted[9..14].copy_from_slice(&[4, 5, 6, 7, 8]);
        assert_eq!(to.read(), wanted);
    }
}
