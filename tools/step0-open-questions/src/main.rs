//! Step 0 job 5: what a Metal 4 archive does on a hit, a miss, foreign GPU code and code-free input.
use objc2::{rc::Retained, runtime::ProtocolObject, AnyThread};
use objc2_foundation::{NSString, NSURL};
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDisplayLink, CAMetalLayer};
use std::time::Instant;

type Dev = Retained<ProtocolObject<dyn MTLDevice>>;
type Lib = Retained<ProtocolObject<dyn MTLLibrary>>;

fn url(p: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(p))
}

fn desc(lib: &Lib, label: &str, fmt: MTLPixelFormat, blend: MTL4BlendState) -> Retained<MTL4RenderPipelineDescriptor> {
    let f = |n: &str| {
        let d = MTL4LibraryFunctionDescriptor::new();
        d.setName(Some(&NSString::from_str(n)));
        d.setLibrary(Some(lib));
        d
    };
    let d = MTL4RenderPipelineDescriptor::new();
    d.setLabel(Some(&NSString::from_str(label)));
    d.setVertexFunctionDescriptor(Some(&f("vs")));
    d.setFragmentFunctionDescriptor(Some(&f("fs")));
    let c = unsafe { d.colorAttachments().objectAtIndexedSubscript(0) };
    c.setPixelFormat(fmt);
    c.setBlendingState(blend);
    d
}

fn compiler(dev: &Dev, ser: Option<&ProtocolObject<dyn MTL4PipelineDataSetSerializer>>) -> Retained<ProtocolObject<dyn MTL4Compiler>> {
    let cd = MTL4CompilerDescriptor::new();
    cd.setPipelineDataSetSerializer(ser);
    dev.newCompilerWithDescriptor_error(&cd).expect("compiler")
}

fn report<T>(what: &str, t: Instant, r: Result<T, Retained<objc2_foundation::NSError>>) -> Option<T> {
    let us = t.elapsed().as_micros();
    match r {
        Ok(v) => {
            println!("{what:<34} OK    {us:>7} us");
            Some(v)
        }
        Err(e) => {
            let m = e.localizedDescription().to_string().replace('\n', " ");
            println!("{what:<34} FAIL  {us:>7} us  [{} {}] {}", e.domain(), e.code(), m.chars().take(170).collect::<String>());
            None
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dev: Dev = MTLCreateSystemDefaultDevice().expect("device");
    let lib: Lib = dev.newLibraryWithURL_error(&url(&a[2])).expect("library");
    let known = [
        ("rgba8", MTLPixelFormat::RGBA8Unorm, MTL4BlendState::Disabled),
        ("bgra8-blend", MTLPixelFormat::BGRA8Unorm, MTL4BlendState::Enabled),
        ("unspecialized", MTLPixelFormat::Unspecialized, MTL4BlendState::Unspecialized),
    ];
    match a[1].as_str() {
        "capture" => {
            // a[3] = script or archive to write, a[4] = "script" | "archive"
            let script = a[4] == "script";
            let sd = MTL4PipelineDataSetSerializerDescriptor::new();
            sd.setConfiguration(if script {
                MTL4PipelineDataSetSerializerConfiguration::CaptureDescriptors
            } else {
                MTL4PipelineDataSetSerializerConfiguration::CaptureBinaries
            });
            let ser = dev.newPipelineDataSetSerializerWithDescriptor(&sd);
            let c = compiler(&dev, Some(&ser));
            for (n, f, b) in known {
                let t = Instant::now();
                report(&format!("compiler {n}"), t, c.newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&desc(&lib, n, f, b), None));
            }
            if script {
                let d = ser.serializeAsPipelinesScriptWithError().expect("script");
                std::fs::write(&a[3], d.to_vec()).unwrap();
            } else {
                ser.serializeAsArchiveAndFlushToURL_error(&url(&a[3])).expect("archive");
            }
        }
        "load" => {
            let t = Instant::now();
            let Some(ar) = report("open archive", t, dev.newArchiveWithURL_error(&url(&a[3]))) else { return };
            // a[4] = "specified": only fully specified pipelines. Otherwise the unspecialized one is loaded too.
            let specified = a.get(4).is_some_and(|m| m == "specified");
            let order = if specified { known[..2].to_vec() } else { known.to_vec() };
            let mut base = None;
            for (n, f, b) in order {
                let t = Instant::now();
                base = report(&format!("archive {n}"), t, ar.newRenderPipelineStateWithDescriptor_error(&desc(&lib, n, f, b)));
            }
            let miss = desc(&lib, "never-built", MTLPixelFormat::RGBA16Float, MTL4BlendState::Disabled);
            let t = Instant::now();
            report("archive MISSING rgba16f", t, ar.newRenderPipelineStateWithDescriptor_error(&miss));
            let c = compiler(&dev, None);
            if let Some(b) = base.filter(|_| !specified) {
                let t = Instant::now();
                report("specialize -> rgba16f", t, c.newRenderPipelineStateBySpecializationWithDescriptor_pipeline_error(&miss, &b));
            }
            let t = Instant::now();
            report("compiler control rgba16f", t, c.newRenderPipelineStateWithDescriptor_compilerTaskOptions_error(&miss, None));
        }
        "link" => {
            // Only proves the display-link and layer bindings exist and link.
            let layer = CAMetalLayer::new();
            layer.setDevice(Some(&dev));
            layer.setDisplaySyncEnabled(true);
            let l = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), &layer);
            l.setPreferredFrameLatency(1.0);
            let _ = layer.residencySet();
            println!("display link latency {}", l.preferredFrameLatency());
            l.invalidate();
        }
        m => panic!("unknown mode {m}"),
    }
}
