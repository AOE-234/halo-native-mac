//! The presenter off screen, through the trait, with pictures made by hand. Opens no window.
use hn_abi::{HostError, Presenter, services::Frame};
use hn_present::{FrameInfo, MetalPresenter, Mode, Order, Queue, Setup, Texture};
use objc2::rc::Retained;
use objc2_metal::*;
use std::{
    ptr::NonNull,
    sync::{Arc, Mutex},
    time::Duration,
};

const W: u32 = 256;
const H: u32 = 64;

/// Number, game step and pixels of every picture the function was given.
type Seen = Arc<Mutex<Vec<(FrameInfo, Vec<u8>)>>>;

fn queue() -> Retained<Queue> {
    MTLCreateSystemDefaultDevice()
        .unwrap()
        .newCommandQueue()
        .unwrap()
}
fn setup(queue: &Retained<Queue>, format: MTLPixelFormat) -> Setup {
    Setup {
        width: W,
        height: H,
        format,
        ..Setup::new(queue.clone())
    }
}
fn off_screen(setup: Setup) -> (MetalPresenter, Seen) {
    let seen = Seen::default();
    let out = seen.clone();
    let presenter = MetalPresenter::off_screen(setup, move |p| {
        assert_eq!((p.width, p.height), (W, H));
        out.lock().unwrap().push((p.info, p.bgra.to_vec()));
    });
    (presenter.unwrap(), seen)
}
fn texture(
    queue: &Queue,
    w: u32,
    h: u32,
    format: MTLPixelFormat,
    usage: MTLTextureUsage,
) -> Retained<Texture> {
    // SAFETY: a plain 2D size.
    let d = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            format, w as usize, h as usize, false,
        )
    };
    d.setUsage(usage);
    d.setStorageMode(MTLStorageMode::Shared);
    queue.device().newTextureWithDescriptor(&d).unwrap()
}
/// Every value of every channel, alpha included, different for each `n`.
fn pixels(n: u8) -> Vec<u8> {
    (0..H)
        .flat_map(|y| {
            (0..W).flat_map(move |x| {
                [
                    x as u8,
                    (x + 85 * y) as u8 ^ n,
                    (255 - x) as u8,
                    (x * 7 + y) as u8,
                ]
            })
        })
        .collect()
}
fn fill(t: &Texture, bytes: &[u8]) {
    let region = MTLRegion {
        origin: MTLOrigin { x: 0, y: 0, z: 0 },
        size: MTLSize {
            width: W as usize,
            height: H as usize,
            depth: 1,
        },
    };
    assert_eq!(bytes.len(), (W * H * 4) as usize);
    // SAFETY: the bytes cover the region.
    unsafe {
        t.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
            region,
            0,
            NonNull::from(bytes).cast(),
            W as usize * 4,
        );
    }
}
fn frame(t: &Texture, number: u64) -> Frame {
    Frame {
        texture: NonNull::from(t).cast(),
        width: W,
        height: H,
        number,
        game_step: number / 2,
        turn: Duration::from_millis(3),
        encode: Duration::from_millis(2),
    }
}
/// The same picture as the screen wants it.
fn as_screen(bytes: &[u8], swap: bool) -> Vec<u8> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[a, b, c, _]| if swap { [c, b, a, 255] } else { [a, b, c, 255] })
        .collect()
}

#[test]
fn every_picture_reaches_the_function_exactly_and_in_order() {
    let q = queue();
    let (presenter, seen) = off_screen(setup(&q, MTLPixelFormat::RGBA8Unorm));
    let screen: &dyn Presenter = &presenter;
    let t = texture(
        &q,
        W,
        H,
        MTLPixelFormat::RGBA8Unorm,
        MTLTextureUsage::ShaderRead,
    );
    for n in 0..20 {
        fill(&t, &pixels(n));
        screen.present(frame(&t, u64::from(n))).unwrap();
        // Off screen the picture has arrived when `present` returns.
        let seen = seen.lock().unwrap();
        let (info, bgra) = seen.last().unwrap();
        assert_eq!(
            (seen.len(), info.number, info.game_step),
            (usize::from(n) + 1, u64::from(n), u64::from(n) / 2)
        );
        assert!(
            *bgra == as_screen(&pixels(n), true),
            "picture {n} changed on its way"
        );
    }
    let log = screen.take_log();
    assert_eq!(log.len(), 20);
    for (n, r) in (0..).zip(&log) {
        assert_eq!((r.number, r.game_step), (n, n / 2));
        assert_eq!(
            (r.turn, r.encode),
            (Duration::from_millis(3), Duration::from_millis(2))
        );
        assert_eq!(
            r.presented_at, 0.0,
            "nothing was shown, so the log may not say so"
        );
        assert!(r.gpu > Duration::ZERO);
    }
    assert!(
        screen.take_log().is_empty(),
        "each picture is given out once"
    );
    let c = presenter.counts();
    assert_eq!(
        (c.handed_over, c.distinct, c.gpu_errors, c.no_drawable),
        (20, 20, 0, 0)
    );
}

#[test]
fn a_picture_in_the_screens_own_order_is_copied_as_it_is() {
    let q = queue();
    let (presenter, seen) = off_screen(setup(&q, MTLPixelFormat::BGRA8Unorm));
    // No special usage is needed for a plain copy.
    let t = texture(
        &q,
        W,
        H,
        MTLPixelFormat::BGRA8Unorm,
        MTLTextureUsage::RenderTarget,
    );
    fill(&t, &pixels(5));
    presenter.present(frame(&t, 0)).unwrap();
    assert!(seen.lock().unwrap()[0].1 == pixels(5));
}

#[test]
fn the_composited_mode_never_lets_the_games_alpha_through() {
    let q = queue();
    for format in [MTLPixelFormat::BGRA8Unorm, MTLPixelFormat::RGBA8Unorm] {
        let (presenter, seen) = off_screen(Setup {
            mode: Mode::SpaceComposited,
            ..setup(&q, format)
        });
        let t = texture(&q, W, H, format, MTLTextureUsage::ShaderRead);
        fill(&t, &pixels(9));
        presenter.present(frame(&t, 0)).unwrap();
        assert!(
            seen.lock().unwrap()[0].1
                == as_screen(&pixels(9), format == MTLPixelFormat::RGBA8Unorm)
        );
    }
}

#[test]
fn a_picture_that_was_not_agreed_on_is_refused_by_name() {
    let q = queue();
    let (presenter, seen) = off_screen(setup(&q, MTLPixelFormat::RGBA8Unorm));
    let refused = |f: Frame, word: &str| {
        let HostError(why) = presenter.present(f).unwrap_err();
        assert!(why.contains(word), "{why}");
    };
    let read = MTLTextureUsage::ShaderRead;
    let small = texture(&q, W, H / 2, MTLPixelFormat::RGBA8Unorm, read);
    refused(frame(&small, 0), "256 x 32");
    refused(
        Frame {
            height: H / 2,
            ..frame(&small, 0)
        },
        "a frame of 256 x 32",
    );
    refused(
        frame(&texture(&q, W, H, MTLPixelFormat::BGRA8Unorm, read), 0),
        "format 80",
    );
    refused(
        frame(
            &texture(
                &q,
                W,
                H,
                MTLPixelFormat::RGBA8Unorm,
                MTLTextureUsage::RenderTarget,
            ),
            0,
        ),
        "ShaderRead",
    );
    assert!(seen.lock().unwrap().is_empty() && presenter.counts().handed_over == 0);
}

#[test]
fn a_presenter_that_cannot_work_is_not_made() {
    let q = queue();
    let good = || setup(&q, MTLPixelFormat::RGBA8Unorm);
    for (bad, word) in [
        (Setup { width: 0, ..good() }, "0 x 64"),
        (
            Setup {
                height: 20_000,
                ..good()
            },
            "256 x 20000",
        ),
        (
            Setup {
                format: MTLPixelFormat::RGBA16Float,
                ..good()
            },
            "format 115",
        ),
        (Setup { hz: 0.0, ..good() }, "not a screen rate"),
        (
            Setup {
                hz: f64::NAN,
                ..good()
            },
            "not a screen rate",
        ),
    ] {
        let why = MetalPresenter::on_screen(bad)
            .err()
            .expect("must be refused")
            .0;
        assert!(why.contains(word), "{why}");
    }
}

/// The layer decides how macOS shows pictures. A layer in no window shows nothing.
#[test]
fn each_mode_gets_its_layer() {
    let q = queue();
    for mode in Mode::ALL {
        for (format, plain_copy) in [
            (MTLPixelFormat::RGBA8Unorm, false),
            (MTLPixelFormat::BGRA8Unorm, mode.opaque()),
        ] {
            let presenter = MetalPresenter::on_screen(Setup {
                mode,
                ..setup(&q, format)
            })
            .unwrap();
            let layer = presenter.layer().unwrap();
            assert_eq!(
                (layer.maximumDrawableCount(), layer.isOpaque()),
                (3, mode.opaque())
            );
            assert!(layer.displaySyncEnabled() && !layer.presentsWithTransaction());
            assert_eq!(layer.framebufferOnly(), !plain_copy);
            assert_eq!(
                (layer.drawableSize().width, layer.drawableSize().height),
                (256.0, 64.0)
            );
        }
    }
    let (off, _) = off_screen(setup(&q, MTLPixelFormat::RGBA8Unorm));
    assert!(off.layer().is_none() && off.next_drawable().is_none());
}

/// For a Metal 4 queue, which does not keep the order by itself.
#[test]
fn with_an_order_a_picture_is_read_only_when_it_is_ready() {
    let q = queue();
    let event = || q.device().newSharedEvent().unwrap();
    let (ready, copied) = (event(), event());
    let order = Some(Order {
        ready: ready.clone(),
        copied: copied.clone(),
    });
    let (presenter, seen) = off_screen(Setup {
        order,
        ..setup(&q, MTLPixelFormat::RGBA8Unorm)
    });
    let t = texture(
        &q,
        W,
        H,
        MTLPixelFormat::RGBA8Unorm,
        MTLTextureUsage::ShaderRead,
    );
    fill(&t, &pixels(1));
    std::thread::scope(|s| {
        // Plays the game's queue, which finishes the picture late.
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            // Let go first and complain afterwards, or a failure would leave the other thread waiting for ever.
            let early = !seen.lock().unwrap().is_empty() || copied.signaledValue() != 0;
            ready.setSignaledValue(1);
            assert!(!early, "it did not wait");
        });
        presenter.present(frame(&t, 0)).unwrap();
    });
    assert!(seen.lock().unwrap()[0].1 == as_screen(&pixels(1), true));
    assert!(copied.waitUntilSignaledValue_timeoutMS(1, 1000));
}

#[test]
fn a_pipeline_from_the_archive_is_used_as_it_is() {
    let q = queue();
    let d = hn_present::convert_descriptor(&q.device()).unwrap();
    let built = q
        .device()
        .newRenderPipelineStateWithDescriptor_error(&d)
        .unwrap();
    let (presenter, seen) = off_screen(Setup {
        convert: Some(built),
        ..setup(&q, MTLPixelFormat::RGBA8Unorm)
    });
    let t = texture(
        &q,
        W,
        H,
        MTLPixelFormat::RGBA8Unorm,
        MTLTextureUsage::ShaderRead,
    );
    fill(&t, &pixels(3));
    presenter.present(frame(&t, 0)).unwrap();
    assert!(seen.lock().unwrap()[0].1 == as_screen(&pixels(3), true));
}
