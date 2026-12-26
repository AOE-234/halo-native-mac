//! These nine layout probes have different input signatures and exactly the same body.
//! Encode only this grammar. An additional statement or different type is an error.
use super::*;
use hn_shaders::{
    dxbc::container,
    sha256::sha256,
    texts::{Request, TextShaders},
};
fn signature(params: &[(&str, u32, u32, u32, u32)]) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32(params.len() as u32);
    w.u32(8);
    let mut strings = vec![];
    for (reg, &(name, index, system, component, mask)) in params.iter().enumerate() {
        w.u32((8 + 24 * params.len() + strings.len()) as u32);
        for x in [index, system, component, reg as u32, mask] {
            w.u32(x);
        }
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
    }
    w.raw(&strings);
    while !w.0.len().is_multiple_of(4) {
        w.u8(0xab);
    }
    w.0
}
fn assemble(text: &str) -> Result<Vec<u8>> {
    let body = text
        .trim()
        .strip_prefix("struct VS_INPUT {")
        .and_then(|s| {
            s.strip_suffix("};\n\nfloat4 main(VS_INPUT i) : SV_POSITION {\n   return 0;\n}")
        })
        .ok_or("unexpected CE vertex body")?;
    let mut params = vec![];
    for field in body.trim().split_terminator(';') {
        let mut words = field.split_whitespace();
        let (component, mask) = match words.next() {
            Some("float3") => (3, 7),
            Some("float4") => (3, 15),
            Some("float2") => (3, 3),
            Some("int2") => (2, 3),
            _ => return Err("unexpected CE layout type".into()),
        };
        let _identifier = words.next().ok_or("field")?;
        if words.next() != Some(":") {
            return Err("missing semantic".into());
        }
        let semantic = words.next().ok_or("semantic")?;
        let (name, index) = semantic
            .split_at_checked(semantic.len() - 1)
            .ok_or("invalid semantic")?;
        if !name.bytes().all(|b| b.is_ascii_uppercase()) || words.next().is_some() {
            return Err("invalid declaration".into());
        }
        params.push((name, index.parse()?, 0, component, mask));
    }
    if params.is_empty() {
        return Err("no inputs".into());
    }
    let mut code = Writer::default();
    // vs_5_0; dcl_output_siv o0.xyzw, position; mov o0.xyzw, l(0,0,0,0); ret.
    // Inputs are present in ISGN but none are read or declared by the executable.
    for word in [
        0x10050, 15, 0x04000067, 0x1020f2, 0, 1, 0x08000036, 0x1020f2, 0, 0x4002, 0, 0, 0, 0,
        0x0100003e,
    ] {
        code.u32(word);
    }
    Ok(container(&[
        (*b"ISGN", &signature(&params)),
        (*b"OSGN", &signature(&[("SV_POSITION", 0, 1, 3, 15)])),
        (*b"SHEX", &code.0),
    ]))
}
pub fn build(prep: &Path) -> Result<TextShaders> {
    let inventory: serde_json::Value =
        serde_json::from_slice(&fs::read(prep.join("inventory.json"))?)?;
    let mut table = TextShaders::default();
    for row in inventory["compile_routes"]["halo1"]["fixed_texts"]
        .as_array()
        .ok_or("no fixed texts")?
    {
        let id = row["at"]
            .as_str()
            .and_then(|s| s.strip_prefix("halo1-0x"))
            .ok_or("text address")?;
        let rva = u32::from_str_radix(id, 16)?;
        let text = fs::read(prep.join(format!("hlsl/halo1-{rva:#x}.hlsl")))?;
        if row["sha256"] != sha256(&text).to_string()
            || row["profile"] != "vs_5_0"
            || row["entry"] != "main"
        {
            return Err("fixed text changed".into());
        }
        let code = assemble(std::str::from_utf8(&text)?)?;
        table.add(&Request::plain(&text, "vs_5_0"), code)?;
    }
    if table.len() != 9 {
        return Err("expected nine vertex texts".into());
    }
    Ok(table)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuse_other_code() {
        assert!(assemble("float4 main() { return 1; }").is_err());
    }
}
