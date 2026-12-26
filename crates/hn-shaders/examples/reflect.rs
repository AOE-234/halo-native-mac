//! reflect SHADERS.pack ANSWERS.txt...: compares our reader with Microsoft's answers (offline/hn-build/windows).
use hn_shaders::{bytes::Reader, dxbc, reflect::reflect};
use std::{collections::HashMap, fmt::Write, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text: String = args[1..]
        .iter()
        .map(|f| std::fs::read_to_string(f).expect("answers") + "\n")
        .collect();
    // Each part starts with a line "shader ID"; the last line of a file is "end COUNT".
    let answers: HashMap<&str, &str> = text
        .split("\nshader ")
        .filter_map(|part| {
            part.strip_prefix("shader ")
                .unwrap_or(part)
                .split_once('\n')
        })
        .map(|(id, rest)| (id, rest.split("\nend ").next().unwrap_or(rest)))
        .collect();
    let raw = std::fs::read(&args[0]).expect("pack");
    let (mut r, mut same, mut all) = (Reader::new(&raw), 0, 0);
    while r.end().is_err() {
        let code = r.bytes().expect("a whole pack");
        let id = dxbc::Dxbc::parse(code)
            .expect("a whole shader")
            .id
            .to_string();
        let mut ours = reflect(code).map_or_else(|e| format!("{e}\n"), |r| r.dump());
        ours += "signature ";
        for b in dxbc::input_signature_blob(code).unwrap_or_default() {
            let _ = write!(ours, "{b:02x}");
        }
        ours.push('\n');
        all += 1;
        match answers.get(id.as_str()) {
            Some(theirs) if theirs.trim_end() == ours.trim_end() => same += 1,
            theirs if all - same <= 3 => {
                let pair = ours
                    .lines()
                    .zip(theirs.unwrap_or(&"").lines())
                    .find(|(a, b)| a != b);
                println!("{id}: {pair:?}");
            }
            _ => {}
        }
    }
    println!("{same} of {all} shaders: the same answers as Microsoft's");
    ExitCode::from(u8::from(same != all || all == 0))
}
