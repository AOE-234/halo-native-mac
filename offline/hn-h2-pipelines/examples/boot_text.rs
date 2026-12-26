//! Re-key the original constant-output DXBC for the actual request observed
//! at startup. 0x1000 is backwards compatibility (the source uses COLOR).
use hn_shaders::texts::{Request, TextShaders};
use std::{
    fs,
    path::{Path, PathBuf},
};
#[allow(dead_code)]
#[path = "../src/asked.rs"]
mod asked;
#[allow(dead_code)]
#[path = "../src/cache.rs"]
mod cache;
#[path = "../src/v13.rs"]
mod v13;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    hn_abi::install_fault_net();
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let root = args.next().ok_or("need build folder")?;
    let output = args.next().ok_or("need output folder")?;
    let source = fs::read(root.join("games-prep/hlsl/halo2-0xb5cf50.hlsl"))?;
    let mut request = Request::plain(&source, "ps_5_0");
    let file = fs::read(root.join("h2-archive/startup.texts"))?;
    let sealed = TextShaders::read(&file)?;
    let blob = sealed.find(&request).ok_or("wrong startup shader")?;
    request.flags1 = 0x1000;
    if request.key().to_string()
        != "673aaac3caa6aea7be87ed59f74712f499204f8d6b0374ac0f9b6a015e4ab9f7"
    {
        return Err("wrong Halo 2 compile key".into());
    }
    let mut table = TextShaders::default();
    table.add(&request, blob.to_vec())?;
    let compiled = asked::read(&root.join("boot-h1-h2/texts/h2"), &mut table)?.len();
    println!("{compiled} compiled shader variants in the startup table");
    fs::write(output.join("h2.texts"), table.write())?;
    loading(&root, &output)?;
    Ok(())
}

// Lockout's first loading pass, ID3D11DeviceContext::Draw at +9653f0.
// Only the vertex layout matches fixed-yellow-0. The pixel shader, blend
// and color attachment must all come from the actual draw.
fn loading(root: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use hn_shaders::{bytes::Writer, dxbc::Dxbc, sha256::sha256};
    use serde_json::{Value, json};
    let dll = fs::read(
        root.join("step0-reference/Library/Halo The Master Chief Collection/halo2/halo2.dll"),
    )?;
    if sha256(&dll).to_string()
        != "de65b4f4fdbf3f0a5eab7431fe530da17dd815599182dfd6ae9b7e21cf171946"
    {
        return Err("wrong Halo 2 release".into());
    }
    let mut shaders = Writer::default();
    let vs = "d0f051ddbff9a29527393d1213a37811";
    // The four pixel shaders created together at +95850c. First two
    // additive pairs seen in Lockout, remaining two from the same table.
    let pixels = [
        (0xb5bdb0, "32719268097a54d17285937d579d8bbf"),
        (0xb5c160, "7f1566de7cbe10924e8a832f76a5734a"),
        (0xb5c5c0, "5bd207b90f58b9f7940b3c0e617769c5"),
        (0xb5ca90, "9a3f94f1cd9092b1ac2065af83fa286b"),
    ];
    for (at, id) in std::iter::once((0xb6b530, vs)).chain(pixels) {
        let n = u32::from_le_bytes(dll[at + 24..at + 28].try_into()?) as usize;
        let b = dll.get(at..at + n).ok_or("bad embedded shader")?;
        if Dxbc::parse(b)?.id.to_string() != id {
            return Err("wrong loading shader".into());
        }
        shaders.bytes(b);
    }
    let list: Value = serde_json::from_slice(&fs::read(root.join("h2-archive/pipelines.json"))?)?;
    let mut desc = list["pipelines"]
        .as_array()
        .ok_or("missing rules")?
        .iter()
        .find(|p| p["name"] == "fixed-yellow-0")
        .ok_or("missing quad")?["desc"]
        .clone();
    if desc["vs"] != vs {
        return Err("wrong quad layout".into());
    }
    desc["rtv_formats"] = json!([28]);
    desc["blend"]["targets"][0] = json!({"enable":true,"src":2,"dst":2,"op":1,"src_alpha":2,"dst_alpha":1,"op_alpha":1,"write_mask":7});
    let mut pipelines = vec![];
    // The glow passes add, the mask multiplies by destination color.
    // Keep separate descriptors even where the shader functions are shared.
    for (src, dst) in [(2, 2), (9, 1), (5, 6), (2, 6), (5, 2)] {
        desc["blend"]["targets"][0]["src"] = json!(src);
        desc["blend"]["targets"][0]["dst"] = json!(dst);
        for (_, ps) in pixels {
            desc["ps"] = json!(ps);
            pipelines.push(json!({"name":format!("h2-loading-{ps}-{src}-{dst}"),"desc":desc}));
        }
    }
    // Lockout's post-loading pass combines a map vertex shader with a
    // DLL pixel shader. Verify the exact container, including its checksum.
    let heap=v13::tags(&fs::read(root.join("step0-reference/Library/Halo The Master Chief Collection/halo2/h2_maps_win64_dx11/shared.map"))?)?;
    let at = 0x119d540;
    let code = v13::slice(&heap, at, v13::word(&heap, at + 24)?)?;
    let id = Dxbc::parse(code)?.id.to_string();
    if id != "ad4754bd2352c9fe6f257e318146e790" {
        return Err("wrong shared loading vertex".into());
    }
    shaders.bytes(code);
    desc["vs"] = json!(id);
    desc["ps"] = json!(pixels[3].1);
    desc["dsv_format"] = json!(20);
    desc["input_layout"]
        .as_array_mut()
        .ok_or("layout")?
        .remove(2);
    desc["input_layout"][0]["format"] = json!(6);
    desc["input_layout"][1]["offset"] = json!(12);
    desc["input_layout"][2]["offset"] = json!(20);
    desc["blend"]["targets"][0] = json!({"enable":false,"src":2,"dst":1,"op":1,"src_alpha":2,"dst_alpha":1,"op_alpha":1,"write_mask":15});
    pipelines.push(json!({"name":"lockout-shared-quad","desc":desc}));
    let map_vs = 0x119e40c;
    let dll_ps = 0xb5dd20;
    let mut add = |data: &[u8], at: usize, id: &str| -> Result<(), Box<dyn std::error::Error>> {
        let code = v13::slice(data, at, v13::word(data, at + 24)?)?;
        if Dxbc::parse(code)?.id.to_string() != id {
            return Err("wrong shared quad shader".into());
        }
        shaders.bytes(code);
        Ok(())
    };
    let vs = "f53db7deb9382c6faf497c49a710ac78";
    let ps = "d539048986f7fcf546c442fbceb4abf4";
    add(&heap, map_vs, vs)?;
    add(&dll, dll_ps, ps)?;
    desc["vs"] = json!(vs);
    desc["ps"] = json!(ps);
    desc["input_layout"][0]["format"] = json!(16);
    desc["input_layout"][1]["offset"] = json!(8);
    desc["input_layout"][2]["offset"] = json!(16);
    desc["blend"]["targets"][0] = json!({"enable":true,"src":5,"dst":6,"op":1,"src_alpha":2,"dst_alpha":1,"op_alpha":1,"write_mask":7});
    pipelines.push(json!({"name":"lockout-shared-alpha","desc":desc}));
    fs::write(output.join("loading.pack"), shaders.0)?;
    let doc = json!({"schema":1,"source":"Lockout loading draw at 9653f0, DLL table at 95850c and shared.map quads","pipelines":pipelines});
    fs::write(output.join("loading.json"), serde_json::to_vec(&doc)?)?;
    Ok(())
}
