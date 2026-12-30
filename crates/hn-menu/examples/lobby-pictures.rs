//! Render the five lobby studies without a window, event loop, controller or profile.
use hn_input::Kind;
use hn_menu::{
    CollectionData, Control, Device, MatchField, MatchPlan, Party,
    ui::{Artwork, study},
};
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::*;
use objc2_core_graphics::CGContext;
use objc2_foundation::NSDictionary;
use std::{env, path::PathBuf};

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1).map(PathBuf::from);
    let resources = args
        .next()
        .ok_or("Expected a Resources folder with mode art")?;
    let out = args
        .next()
        .ok_or("Expected a destination for the pictures")?;
    let art = Artwork::new(&resources)?;
    let catalog = CollectionData::load(resources.join("Content.json"))?;
    let base = MatchPlan::new(catalog, Default::default(), None, Default::default());
    for (name, count, mission, choosing) in [
        ("1 Slayer on Guardian", 2, false, false),
        ("2 Before anyone joins", 0, false, false),
        ("3 Four players", 4, false, false),
        ("4 The Covenant", 2, true, false),
        ("5 Choose a mode", 2, false, true),
    ] {
        let mut plan = base.clone();
        if mission {
            let i = plan
                .game()
                .modes
                .iter()
                .position(|m| m.id == "campaign")
                .ok_or("Campaign missing")?;
            plan.set(MatchField::Mode, i);
            let i = plan
                .maps
                .iter()
                .position(|m| m.name == "The Covenant")
                .ok_or("Mission missing")?;
            plan.set(MatchField::Map, i);
            plan.set(MatchField::Difficulty, 2);
        }
        plan.set_party_size(count);
        if plan.game().id != "halo3"
            || (!mission
                && (plan.mode().id != "slayer" || !plan.rule().detail.contains("25 points to win")))
        {
            return Err("Initial match has changed".into());
        }
        let mut party = Party::default();
        let mut pads = [Kind::Xbox, Kind::DualSense, Kind::SwitchPro, Kind::Xbox]
            .into_iter()
            .enumerate()
            .take(count)
            .map(|(place, kind)| {
                let mut d = Device {
                    place,
                    kind: Some(kind),
                    name: kind.name().into(),
                    twin: usize::from(place == 3),
                    ..Default::default()
                };
                d.pad.buttons = Control::START;
                d
            })
            .collect::<Vec<_>>();
        if count == 4 {
            pads[3].pad.buttons = Control::SOUTH;
        }
        party.update(&pads, 1., false, true, true);
        for d in &mut pads {
            if d.place != 3 {
                d.pad.buttons = 0;
            }
        }
        party.update(&pads, 1.2, false, true, true);
        if count == 4 {
            pads[1].pad.buttons = Control::NORTH | Control::WEST;
            party.update(&pads, 2.2, false, true, true);
        }
        if party.connected() != count {
            return Err("Example controllers failed to join".into());
        }
        let png = autoreleasepool(|_| -> Result<Vec<u8>, String> {
            // SAFETY: AppKit allocates and owns the packed bitmap. All painting stays on the main thread.
            let bitmap=unsafe {
                NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                    NSBitmapImageRep::alloc(),std::ptr::null_mut(),3840,2160,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::empty(),0,0)
            }.ok_or("No 4K bitmap")?;
            let cg = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)
                .ok_or("No drawing context")?
                .CGContext();
            let previous = NSGraphicsContext::currentContext();
            let flipped = NSGraphicsContext::graphicsContextWithCGContext_flipped(&cg, true);
            NSGraphicsContext::setCurrentContext(Some(&flipped));
            CGContext::translate_ctm(Some(&cg), 0., 2160.);
            CGContext::scale_ctm(Some(&cg), 1., -1.);
            let result = study::picture(&art, &plan, &party, choosing);
            CGContext::flush(Some(&cg));
            NSGraphicsContext::setCurrentContext(previous.as_deref());
            result?;
            // SAFETY: an empty properties dictionary requests the default PNG representation.
            let bytes = unsafe {
                bitmap.representationUsingType_properties(
                    NSBitmapImageFileType::PNG,
                    &NSDictionary::new(),
                )
            }
            .ok_or("Cannot encode PNG")?;
            Ok(bytes.to_vec())
        })?;
        std::fs::write(out.join(format!("{name}.png")), png).map_err(|e| e.to_string())?;
        println!("{name}: {count} players, 3840 x 2160, all text fits");
    }
    Ok(())
}
