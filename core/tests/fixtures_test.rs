//! Known answers for the fixture project. Every third-party package it uses is a small fake installed in
//! the fixture (.venv, node_modules, gomodcache) with the same shape as the real one, so these answers
//! come from following code to the built-in network functions: there is no list of services.
//! Regenerate deliberately, after checking every changed line by hand.

use std::process::Command;

#[test]
fn fixtures_match_expected() {
    let bin = env!("CARGO_BIN_EXE_egresslens");
    let cache = std::env::temp_dir().join(format!("egresslens-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let out = Command::new(bin)
        .args(["scan", "tests/fixtures/mixed"])
        .env("GOMODCACHE", std::fs::canonicalize("tests/fixtures/gomodcache").unwrap())
        .env("EGRESSLENS_CACHE", &cache) // fresh: summaries cached by an earlier run must not mask changes
        .env_remove("VIRTUAL_ENV")
        .output()
        .expect("run egresslens");
    let _ = std::fs::remove_dir_all(&cache);
    let mut rows = vec![];
    let mut unchecked = 0;
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        let d: serde_json::Value = serde_json::from_str(line).unwrap();
        if d["type"] == "deps" {
            unchecked = d["unchecked"].as_array().unwrap().len();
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
    let expected = std::fs::read_to_string("tests/fixtures/mixed.expected").unwrap().replace("\r\n", "\n");
    let got = rows.join("\n");
    assert_eq!(got.trim(), expected.trim(), "\n--- got ---\n{got}\n");
    assert_eq!(unchecked, 0, "every fixture package is installed");
}

/// Strictly deterministic: two cold runs give byte-identical results (file order aside, which streams as threads finish).
#[test]
fn same_input_same_output() {
    let bin = env!("CARGO_BIN_EXE_egresslens");
    let run = |n: u32| {
        let cache = std::env::temp_dir().join(format!("egresslens-det-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let out = Command::new(bin)
            .args(["scan", "tests/fixtures/mixed"])
            .env("GOMODCACHE", std::fs::canonicalize("tests/fixtures/gomodcache").unwrap())
            .env("EGRESSLENS_CACHE", &cache)
            .env_remove("VIRTUAL_ENV")
            .output()
            .expect("run egresslens");
        let _ = std::fs::remove_dir_all(&cache);
        let mut lines: Vec<String> = String::from_utf8(out.stdout).unwrap().lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|d| d["type"] != "done") // timings
            .map(|d| d.to_string()).collect();
        lines.sort();
        lines
    };
    let first = run(1);
    for n in 2..=4 {
        assert_eq!(first, run(n), "run {n} differs from run 1");
    }
}
