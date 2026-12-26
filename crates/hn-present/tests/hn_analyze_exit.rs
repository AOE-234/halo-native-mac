//! The judge on made-up files: Step 0's `tests/analyze_exit.rs` with the same files and the same demands, asking the
//! library where Step 0 started its program. An error is what `hn-present-check analyze` turns into exit code 1.
use std::{fmt::Write, fs, path::PathBuf};

const P: f64 = 1.0 / 120.0;

/// A perfect ten seconds at 120 Hz, judged from second 1 to second 9.
struct Made {
    valid: &'static str,
    hz: &'static str,
    from: &'static str,
    to: &'static str,
    /// Frame number, committed, presented.
    rows: Vec<(String, f64, f64)>,
}

fn perfect() -> Made {
    let rows = (0..1200)
        .map(|i| {
            (
                i.to_string(),
                100.0 + f64::from(i) * P - 0.02,
                100.0 + f64::from(i) * P,
            )
        })
        .collect();
    Made {
        valid: "yes",
        hz: "120",
        from: "101.004",
        to: "109.004",
        rows,
    }
}

fn made(change: impl FnOnce(&mut Made)) -> Made {
    let mut m = perfect();
    change(&mut m);
    m
}

impl Made {
    fn save(&self, dir: &str, name: &str) -> PathBuf {
        let mut s = format!(
            "# mode=made\n# valid={}\n# hz={}\n# window_from={}\n# window_to={}\n",
            self.valid, self.hz, self.from, self.to
        );
        s += "frame,wake,target,target_present,drawable_wait_ms,committed,gpu_start,gpu_end,presented,drawable_id\n";
        for (frame, committed, presented) in &self.rows {
            let _ = writeln!(
                s,
                "{frame},{committed:.9},0,0,0,{committed:.9},{:.9},{:.9},{presented:.9},0",
                committed + 0.001,
                committed + 0.002
            );
        }
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.csv"));
        fs::write(&path, s).unwrap();
        path
    }
}

/// Exit code and what is printed.
fn analyze(files: &[PathBuf]) -> (i32, String) {
    let files: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    let mut out = Vec::new();
    let code = i32::from(hn_present::analyze::table(&files, &mut out).is_err());
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn sound_runs_exit_0() {
    let files = [
        perfect().save("sound", "perfect"),
        made(|m| m.rows[400].2 = 0.0).save("sound", "one_never_shown"),
        made(|m| (m.rows[400].2, m.rows[401].2) = (0.0, 0.0)).save("sound", "two_missed_in_a_row"),
    ];
    let (code, text) = analyze(&files);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("0 of 3 runs not counted")
            && text.contains("made | all 3 | 2880 | 3 | 2 | 2 |"),
        "{text}"
    );
}

#[test]
fn every_bad_file_exits_1_and_says_why() {
    let cases = [
        (
            "frozen_frame",
            "1199 repeated frame numbers",
            made(|m| m.rows.iter_mut().for_each(|r| r.0 = "42".into())),
        ),
        (
            "one_repeated_frame",
            "1 repeated frame numbers",
            made(|m| m.rows[400].0 = "399".into()),
        ),
        (
            "frame_backward",
            "1 frame numbers going backward",
            made(|m| m.rows[400].0 = "10".into()),
        ),
        (
            "frame_nan",
            "bad frame number",
            made(|m| m.rows[400].0 = "NaN".into()),
        ),
        (
            "swapped_times",
            "1 screen times going backward",
            made(|m| (m.rows[400].2, m.rows[401].2) = (m.rows[401].2, m.rows[400].2)),
        ),
        (
            "same_time_twice",
            "1 pictures with the same screen time",
            made(|m| m.rows[401].2 = m.rows[400].2),
        ),
        (
            "under_half",
            "1 pictures less than half a refresh apart",
            made(|m| m.rows[401].2 = m.rows[400].2 + 0.4 * P),
        ),
        (
            "half_rate_as_120",
            "not the stated screen rate",
            made(|m| m.rows.iter_mut().skip(1).step_by(2).for_each(|r| r.2 = 0.0)),
        ),
        (
            "half_rate_padded",
            "480 pictures less than half a refresh apart",
            made(|m| {
                (1..1200)
                    .step_by(2)
                    .for_each(|i| m.rows[i].2 = m.rows[i - 1].2 + 0.001)
            }),
        ),
        (
            "half_rate_hz_0",
            "hz=0 is not a screen rate",
            made(|m| {
                m.hz = "0";
                m.rows.iter_mut().skip(1).step_by(2).for_each(|r| r.2 = 0.0)
            }),
        ),
        ("hz_0", "hz=0 is not a screen rate", made(|m| m.hz = "0")),
        (
            "hz_negative",
            "hz=-120 is not a screen rate",
            made(|m| m.hz = "-120"),
        ),
        (
            "hz_nan",
            "hz=NaN is not a screen rate",
            made(|m| m.hz = "NaN"),
        ),
        (
            "hz_inf",
            "hz=inf is not a screen rate",
            made(|m| m.hz = "inf"),
        ),
        ("hz_word", "no hz in the file", made(|m| m.hz = "fast")),
        (
            "window_inverted",
            "not a stretch of time",
            made(|m| (m.from, m.to) = (m.to, m.from)),
        ),
        (
            "window_zero_long",
            "not a stretch of time",
            made(|m| m.to = m.from),
        ),
        (
            "window_nan",
            "not a stretch of time",
            made(|m| m.to = "NaN"),
        ),
        (
            "window_inf",
            "not a stretch of time",
            made(|m| m.to = "inf"),
        ),
        (
            "window_empty",
            "no picture inside the window",
            made(|m| (m.from, m.to) = ("101.001", "101.005")),
        ),
        (
            "truncated",
            "does not cover its window",
            made(|m| m.rows.truncate(600)),
        ),
        (
            "no_rows",
            "does not cover its window",
            made(|m| m.rows.clear()),
        ),
        (
            "hole_over_the_end",
            "refreshes seen where the window holds 960",
            made(|m| m.rows[900..1150].iter_mut().for_each(|r| r.2 = 0.0)),
        ),
        (
            "presented_nan",
            "1 pictures macOS never answered for",
            made(|m| m.rows[400].2 = f64::NAN),
        ),
        (
            "committed_and_presented_nan",
            "1 pictures macOS never answered for",
            made(|m| (m.rows[400].1, m.rows[400].2) = (f64::NAN, f64::NAN)),
        ),
        (
            "committed_nan",
            "1 impossible times",
            made(|m| m.rows[400].1 = f64::NAN),
        ),
        (
            "presented_negative",
            "1 impossible times",
            made(|m| m.rows[400].2 = -1.0),
        ),
        (
            "presented_inf",
            "1 impossible times",
            made(|m| m.rows[400].2 = f64::INFINITY),
        ),
        (
            "presented_all_0",
            "does not cover its window",
            made(|m| m.rows.iter_mut().for_each(|r| r.2 = 0.0)),
        ),
        (
            "presented_mostly_0",
            "only 160 pictures in 960 refreshes",
            made(|m| m.rows[200..1000].iter_mut().for_each(|r| r.2 = 0.0)),
        ),
        ("valid_no", "not marked valid", made(|m| m.valid = "no")),
    ];
    let mut files = vec![perfect().save("bad", "perfect")];
    for (name, reason, m) in &cases {
        let file = m.save("bad", name);
        let (code, text) = analyze(std::slice::from_ref(&file));
        assert_eq!(code, 1, "{name}: {text}");
        let row = text.lines().find(|l| {
            l.starts_with(&format!("made | {name} | NOT COUNTED: "))
                || l.starts_with(&format!(" | {name} | NOT COUNTED: "))
        });
        assert!(row.is_some_and(|l| l.contains(reason)), "{name}: {text}");
        assert!(
            text.contains("1 of 1 runs not counted") && !text.contains("| all "),
            "{name}: {text}"
        );
        files.push(file);
    }
    // One bad file neither hides the others nor gets into their numbers.
    files.push(PathBuf::from("/nonexistent/missing.csv"));
    let (code, text) = analyze(&files);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "{} of {} runs not counted",
            files.len() - 1,
            files.len()
        )),
        "{text}"
    );
    assert!(
        text.contains("made | all 1 | 960 | 0 | 0 | 0 | 0 | 0 |"),
        "{text}"
    );
}

/// `checks/P2.4.zsh` gives this file to Step 0's own program, which will judge the live runs.
#[test]
fn a_log_of_ours_for_step_0s_program() {
    use hn_present::framelog::{Columns, Entry, write_csv};
    let entries: Vec<Entry> = perfect()
        .rows
        .iter()
        .zip(0..)
        .map(|((_, committed, presented), number)| Entry {
            number,
            wake: *committed,
            drawable_wait_ms: 1.0,
            committed: *committed,
            gpu_start: committed + 0.001,
            gpu_end: committed + 0.002,
            presented: if number == 400 { 0.0 } else { *presented },
            ..Entry::default()
        })
        .collect();
    let meta = [
        ("mode", "ours"),
        ("valid", "yes"),
        ("hz", "120"),
        ("window_from", "101.004"),
        ("window_to", "109.004"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()));
    let mut file = Vec::new();
    write_csv(&mut file, &meta, &entries, Columns::Step0).unwrap();
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ours.csv");
    fs::write(&path, file).unwrap();
    let (code, text) = analyze(&[path]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("ours | all 1 | 960 | 1 | 1 | 1 |"), "{text}");
}
