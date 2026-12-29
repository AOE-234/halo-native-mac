//! The fixed list of everything the app may ask the GPU to do besides drawing: which attachments a render pass has and
//! what happens to them, which formats are copied, and which are resolved.
//!
//! Apple's driver compiles small programs of its own the first time it meets a new kind of clear, copy, resolve or pass
//! (work/reports/02b). While playing, that must not happen, and with the compiler out of reach it might abort. So an
//! encoder needs an [`Allowed`], only [`ShapeList::allow`] makes one, and that looks at our own list and nothing else: a
//! shape that is not on it ends the program with exit code 71 before Metal hears of it.
use hn_abi::{EXIT_MISSING_PIPELINE, pipeline::PipelineDesc, stop};
use hn_shaders::{
    Res, formats,
    package::{Package, Recipe},
};
use objc2_metal::MTLPixelFormat;
use std::collections::BTreeSet;

/// What a pass does with an attachment before drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Load {
    Keep,
    Clear,
    /// Everything will be drawn over, so what was there is not even read.
    DontCare,
}

/// What a pass does with an attachment after drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Store {
    Keep,
    /// Nobody looks at it again, or nothing was drawn into it: memory stays as it is.
    DontCare,
}

/// Both, for one attachment.
pub type Use = (Load, Store);

/// `MTLPixelFormat`, in a form that can be sorted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Format(pub u32);

impl From<MTLPixelFormat> for Format {
    fn from(f: MTLPixelFormat) -> Self {
        Self(f.0 as u32)
    }
}
impl From<Format> for MTLPixelFormat {
    fn from(f: Format) -> Self {
        Self(f.0 as usize)
    }
}
impl std::fmt::Debug for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MTLPixelFormat {}", self.0)
    }
}

/// Depth with an 8-bit stencil: what a game gets that asks for 24 bits or for a stencil (plan 1.4).
pub const DEPTH: Format = Format(MTLPixelFormat::Depth32Float_Stencil8.0 as u32);
/// The same depth without a stencil, in half the memory.
pub const DEPTH_ALONE: Format = Format(MTLPixelFormat::Depth32Float.0 as u32);

/// A depth attachment, and its stencil if the format has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Depth {
    /// [`DEPTH`]
    WithStencil(Use, Use),
    /// [`DEPTH_ALONE`]
    Alone(Use),
}

impl Depth {
    pub fn format(&self) -> Format {
        match self {
            Self::WithStencil(..) => DEPTH,
            Self::Alone(_) => DEPTH_ALONE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyShape {
    FillBuffer,
    BufferToBuffer,
    BufferToTexture(Format),
    TextureToBuffer(Format),
    TextureToTexture(Format),
    Mipmaps(Format),
}

/// One thing the driver may have to compile for. Sizes, mip levels, slices and clear colours are no part of it:
/// `checks/P1.6.zsh` runs the list with others after the warm-up and counts 0 compiles.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shape {
    Render {
        /// By slot; `None` for an empty one. No empty ones at the end.
        colors: Vec<Option<(Format, Use)>>,
        depth: Option<Depth>,
        samples: u32,
    },
    /// A pass that keeps one colour target and resolves it into another: `ResolveSubresource`.
    Resolve {
        format: Format,
        samples: u32,
    },
    Copy(CopyShape),
}

/// Proof that a shape is on the list. There is no other way to get one.
#[derive(Clone, Copy, Debug)]
pub struct Allowed<'a>(&'a Shape);

impl Allowed<'_> {
    pub fn shape(&self) -> &Shape {
        self.0
    }
}

pub struct ShapeList(BTreeSet<Shape>);

/// Every combination of loads for one set of targets, and every combination of stores. Not each with each: the driver has
/// one program for the start of a pass and another for its end. 9,183 passes with both mixed made none that these had
/// not made (work/reports/66).
fn all_uses(
    formats: &[Option<Format>],
    depth: Option<Format>,
    samples: u32,
) -> impl Iterator<Item = Shape> {
    let colors = formats.iter().flatten().count();
    let count = colors
        + match depth {
            Some(DEPTH) => 2,
            Some(_) => 1,
            None => 0,
        };
    // The digits of `n`, one for each attachment.
    let digit = |n: usize, base: usize, place: usize| n / base.pow(place as u32) % base;
    let loads = (0..2usize.pow(count as u32)).map(move |n| {
        let one = |place| {
            let load = [Load::Keep, Load::Clear][digit(n, 2, place)];
            (load, Store::Keep)
        };
        (0..count).map(one).collect::<Vec<Use>>()
    });
    let stores = (1..1usize << count).map(move |n| {
        let one = |place| {
            (
                Load::Keep,
                [Store::Keep, Store::DontCare][digit(n, 2, place)],
            )
        };
        (0..count).map(one).collect()
    });
    loads.chain(stores).map(move |uses| {
        let mut next = uses.iter().copied();
        Shape::Render {
            colors: formats
                .iter()
                .map(|f| f.and_then(|f| next.next().map(|u| (f, u))))
                .collect(),
            depth: depth.map(|_| match uses[colors..] {
                [depth, stencil] => Depth::WithStencil(depth, stencil),
                _ => Depth::Alone(uses[colors]),
            }),
            samples,
        }
    })
}

/// Formats a game may resolve from several samples to one.
const RESOLVED: [MTLPixelFormat; 6] = [
    MTLPixelFormat::RGBA8Unorm,
    MTLPixelFormat::RGBA8Unorm_sRGB,
    MTLPixelFormat::BGRA8Unorm,
    MTLPixelFormat::RGB10A2Unorm,
    MTLPixelFormat::RGBA16Float,
    MTLPixelFormat::RG16Float,
];

/// Metal makes no mipmaps for these: whole numbers, 32-bit floats on some GPUs, compressed and depth formats.
fn has_mipmaps(dxgi: u32) -> bool {
    matches!(
        dxgi,
        10 | 11
            | 13
            | 24
            | 26
            | 28
            | 29
            | 31
            | 34
            | 35
            | 37
            | 49
            | 51
            | 54
            | 56
            | 58
            | 61
            | 63
            | 87
            | 91
    )
}

impl ShapeList {
    /// The list for one package: every target set its pipelines draw to, with every way to begin and to end a pass; every
    /// colour format and both depth formats alone; every copy of every texture format; the resolves.
    pub fn for_package(package: &Package) -> Res<Self> {
        Self::for_packages(std::slice::from_ref(package))
    }

    /// The same for a game whose pipelines are in several packages.
    pub fn for_packages(packages: &[Package]) -> Res<Self> {
        let mut all = BTreeSet::new();
        // Tens of thousands of pipelines draw to a few dozen sets of targets.
        let mut targets = BTreeSet::new();
        for entry in packages.iter().flat_map(|p| &p.entries) {
            let (
                Recipe::Render {
                    colors, samples, ..
                },
                PipelineDesc::Render(desc),
            ) = (&entry.recipe, &entry.desc)
            else {
                continue;
            };
            let formats: Vec<_> = colors
                .iter()
                .map(|c| (c.format != 0).then_some(Format(c.format)))
                .collect();
            let (depth, _) = formats::depth_format(desc.dsv_format)?;
            // A list names one depth format, and the game may draw with the other one, or without a depth buffer: they
            // have the same pipelines (`archive::other_depths`).
            let depths: &[_] = match Format::from(depth) {
                _ if depth == MTLPixelFormat::Invalid => &[None],
                DEPTH | DEPTH_ALONE if formats.iter().any(Option::is_some) => {
                    &[Some(DEPTH), Some(DEPTH_ALONE), None]
                }
                DEPTH | DEPTH_ALONE => &[Some(DEPTH), Some(DEPTH_ALONE)],
                _ => {
                    return Err(format!(
                        "{}: only 32-bit depth has passes, not {depth:?}",
                        entry.names.join(", ")
                    ));
                }
            };
            targets.extend(depths.iter().map(|d| (formats.clone(), *d, *samples)));
        }
        targets.extend([DEPTH, DEPTH_ALONE].map(|d| (vec![], Some(d), 1)));
        for (formats, depth, samples) in &targets {
            all.extend(all_uses(formats, *depth, *samples));
        }
        // Every number there is: those without a mapping are skipped.
        for dxgi in 1..=132 {
            let Ok(texture) = formats::texture_format(dxgi) else {
                continue;
            };
            let format = Format::from(texture.metal);
            use CopyShape as C;
            all.extend(
                [
                    C::BufferToTexture(format),
                    C::TextureToBuffer(format),
                    C::TextureToTexture(format),
                ]
                .map(Shape::Copy),
            );
            if formats::color_format(dxgi).is_ok() {
                all.extend(all_uses(&[Some(format)], None, 1));
            }
            if has_mipmaps(dxgi) {
                all.insert(Shape::Copy(C::Mipmaps(format)));
            }
        }
        for format in RESOLVED.map(Format::from) {
            for samples in [2, 4, 8] {
                all.extend(all_uses(&[Some(format)], None, samples));
                all.insert(Shape::Resolve { format, samples });
            }
        }
        all.extend([CopyShape::FillBuffer, CopyShape::BufferToBuffer].map(Shape::Copy));
        Ok(Self(all))
    }

    pub fn iter(&self) -> impl Iterator<Item = Allowed<'_>> {
        self.0.iter().map(Allowed)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn find(&self, shape: &Shape) -> Option<Allowed<'_>> {
        self.0.get(shape).map(Allowed)
    }

    /// The way to an encoder. Touches no Metal object.
    pub fn allow(&self, shape: &Shape) -> Allowed<'_> {
        self.find(shape).unwrap_or_else(|| {
            stop(
                EXIT_MISSING_PIPELINE,
                &format!("a pass that is not on the warm-up list: {shape:?}"),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: Use = (Load::Keep, Store::Keep);

    #[test]
    fn all_ways_to_begin_and_end_a_pass() {
        let (a, b) = (Format(71), Format(90));
        let of = |depth| -> BTreeSet<_> { all_uses(&[Some(a), None, Some(b)], depth, 1).collect() };
        let count = |k: u32| 2usize.pow(k) + 2usize.pow(k) - 1;
        assert_eq!(of(None).len(), count(2));
        assert_eq!(of(Some(DEPTH_ALONE)).len(), count(3));
        assert_eq!(of(Some(DEPTH)).len(), count(4));
        let shape = |a_use, b_use, depth| Shape::Render {
            colors: vec![Some((a, a_use)), None, Some((b, b_use))],
            depth: Some(depth),
            samples: 1,
        };
        let begin = |load| (load, Store::Keep);
        let end = (Load::Keep, Store::DontCare);
        let clear = begin(Load::Clear);
        let any = begin(Load::DontCare);
        assert!(!of(Some(DEPTH)).contains(&shape(any, any, Depth::WithStencil(clear, any))));
        assert!(!of(Some(DEPTH_ALONE)).contains(&shape(any, clear, Depth::Alone(any))));
        for one in [
            shape(clear, KEEP, Depth::WithStencil(KEEP, clear)),
            shape(KEEP, KEEP, Depth::WithStencil(KEEP, KEEP)),
            shape(clear, clear, Depth::WithStencil(clear, KEEP)),
            // A pass that only looks at the depth.
            shape(KEEP, KEEP, Depth::WithStencil(end, end)),
        ] {
            assert!(of(Some(DEPTH)).contains(&one), "{one:?}");
        }
        for one in [
            shape(KEEP, clear, Depth::Alone(clear)),
            shape(KEEP, end, Depth::Alone(end)),
        ] {
            assert!(of(Some(DEPTH_ALONE)).contains(&one), "{one:?}");
        }
    }

    /// Both depth formats, for a list that names only one of them, and alone. And two colours without any depth buffer: one
    /// colour alone is in every list anyway.
    #[test]
    fn depth_with_and_without_a_stencil() {
        let list = ShapeList::for_package(&crate::archive::tests::package(&[20])).unwrap();
        let color = Format::from(MTLPixelFormat::RGBA8Unorm);
        for colors in [vec![], vec![Some((color, KEEP))]] {
            for depth in [Depth::WithStencil(KEEP, KEEP), Depth::Alone(KEEP)] {
                let shape = Shape::Render {
                    colors: colors.clone(),
                    depth: Some(depth),
                    samples: 1,
                };
                assert!(list.find(&shape).is_some(), "{shape:?}");
            }
        }
        let mut two = crate::archive::tests::package(&[20]);
        let Recipe::Render { colors, .. } = &mut two.entries[0].recipe else {
            unreachable!()
        };
        colors.push(colors[0]);
        let flat = Shape::Render {
            colors: vec![Some((color, KEEP)); 2],
            depth: None,
            samples: 1,
        };
        let list = ShapeList::for_package(&two).unwrap();
        assert!(list.find(&flat).is_some(), "{flat:?}");
        let sixteen = crate::archive::tests::package(&[55]);
        assert!(ShapeList::for_package(&sixteen).is_err());
    }

    #[test]
    fn a_list_knows_its_own_shapes_only() {
        let package = Package::new(vec![], vec![]).unwrap();
        let list = ShapeList::for_package(&package).unwrap();
        assert!(list.iter().all(|a| list.find(a.shape()).is_some()));
        let rgba8 = Format::from(MTLPixelFormat::RGBA8Unorm);
        let pair = |samples| Shape::Render {
            colors: vec![Some((rgba8, KEEP)); 2],
            depth: None,
            samples,
        };
        assert!(
            list.find(&pair(1)).is_none(),
            "no pipeline draws to two targets here"
        );
        assert!(
            list.find(&Shape::Resolve {
                format: rgba8,
                samples: 4
            })
            .is_some()
        );
        assert!(
            list.find(&Shape::Resolve {
                format: rgba8,
                samples: 1
            })
            .is_none()
        );
        assert!(
            list.find(&Shape::Resolve {
                format: DEPTH,
                samples: 4
            })
            .is_none()
        );
    }
}
