//! Known answers for the fixture project: every service, kind, recognition path and env var.
//! Regenerate deliberately (after checking the diff by hand) with:
//!   cargo run --release -- scan tests/fixtures/mixed | <the formatter in this file's helper>

use std::process::Command;

#[test]
fn fixtures_match_expected() {
    let bin = env!("CARGO_BIN_EXE_egresslens");
    let out = Command::new(bin).args(["scan", "tests/fixtures/mixed"]).output().expect("run egresslens");
    let mut rows = vec![];
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        let d: serde_json::Value = serde_json::from_str(line).unwrap();
        if d["type"] == "deps" {
            // calls into installed packages the catalog doesn't know, found by scanning those packages
            for (path, calls) in d["calls"].as_object().unwrap() {
                for c in calls.as_array().unwrap() {
                    rows.push(format!("{}:{} {} [{}] via {}", path, c["line"], c["service"].as_str().unwrap(),
                                      c["kind"].as_str().unwrap(), c["via"].as_str().unwrap()));
                }
            }
            continue;
        }
        if d["type"] != "file" {
            continue;
        }
        let path = d["path"].as_str().unwrap();
        for c in d["calls"].as_array().unwrap() {
            rows.push(format!("{}:{} {} [{}] via {}", path, c["line"], c["service"].as_str().unwrap(),
                              c["kind"].as_str().unwrap(), c["via"].as_str().unwrap()));
        }
        for e in d["env"].as_array().unwrap() {
            let dflt = if e["default"].as_bool().unwrap_or(false) { " (has default)" } else { "" };
            rows.push(format!("{}:{} env {} via {}{}", path, e["line"], e["name"].as_str().unwrap(), e["via"].as_str().unwrap(), dflt));
        }
    }
    rows.sort();
    // Git may check this file out with CRLF on Windows; the findings themselves are platform-independent
    let expected = std::fs::read_to_string("tests/fixtures/mixed.expected").unwrap().replace("\r\n", "\n");
    let got = rows.join("\n");
    assert_eq!(got.trim(), expected.trim(), "\n--- got ---\n{got}\n");
}
