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

/// One scan of the fixture project, records sorted (files stream as threads finish), timings left out.
/// `cache` is the per-project file cache (`--cache`); package summaries get a fresh cache unless `pkg_cache` is given.
fn scan(tag: &str, args: &[&str], envs: &[(&str, &str)], pkg_cache: Option<&std::path::Path>) -> Vec<String> {
    scan_with_stats(tag, args, envs, pkg_cache).0
}

/// Like `scan`, plus the closing `done` record (counters such as `prefiltered` and `cached`).
fn scan_with_stats(tag: &str, args: &[&str], envs: &[(&str, &str)], pkg_cache: Option<&std::path::Path>) -> (Vec<String>, serde_json::Value) {
    let fresh = std::env::temp_dir().join(format!("egresslens-det-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fresh);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_egresslens"));
    cmd.args(["scan", "tests/fixtures/mixed"]).args(args)
        .env("GOMODCACHE", std::fs::canonicalize("tests/fixtures/gomodcache").unwrap())
        .env("EGRESSLENS_CACHE", pkg_cache.unwrap_or(&fresh))
        .env_remove("VIRTUAL_ENV")
        .env_remove("EGRESSLENS_NO_PREFILTER");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run egresslens");
    let _ = std::fs::remove_dir_all(&fresh);
    assert!(out.status.success(), "scan {tag} failed: {}", String::from_utf8_lossy(&out.stderr));
    let records: Vec<serde_json::Value> = String::from_utf8(out.stdout).unwrap().lines()
        .map(|l| serde_json::from_str(l).unwrap()).collect();
    let done = records.iter().find(|d| d["type"] == "done").cloned().expect("a done record");
    let mut lines: Vec<String> = records.iter()
        .filter(|d| d["type"] != "done") // timings and cache counters
        .map(|d| d.to_string()).collect();
    lines.sort();
    assert!(!lines.is_empty(), "scan {tag} printed nothing");
    (lines, done)
}

/// Strictly deterministic: repeated cold runs give byte-identical results.
#[test]
fn same_input_same_output() {
    let first = scan("cold-1", &[], &[], None);
    for n in 2..=4 {
        assert_eq!(first, scan(&format!("cold-{n}"), &[], &[], None), "run {n} differs from run 1");
    }
}

/// Thread count changes scheduling only, never the result.
#[test]
fn thread_count_does_not_change_output() {
    let one = scan("t1", &["--threads", "1"], &[], None);
    for n in ["2", "8"] {
        assert_eq!(one, scan(&format!("t{n}"), &["--threads", n], &[], None), "--threads {n} differs from --threads 1");
    }
}

/// Results served from the caches (file facts and package summaries) equal a cold scan.
#[test]
fn warm_caches_match_cold_scan() {
    let dir = std::env::temp_dir().join(format!("egresslens-warm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = dir.join("files.json");
    let files = files.to_str().unwrap();
    let pkgs = dir.join("pkgs");
    let cold = scan("warm-0", &[], &[], None);
    let first = scan("warm-1", &["--cache", files], &[], Some(&pkgs));
    let (second, done) = scan_with_stats("warm-2", &["--cache", files], &[], Some(&pkgs));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(done["cached"], done["files"], "the second scan reads every file from the cache: {done}");
    assert_eq!(done["deps_scanned"], 0, "the second scan reads every package summary from the cache: {done}");
    assert_eq!(cold, first, "a scan that fills the caches differs from a cold scan");
    assert_eq!(cold, second, "a scan served from warm caches differs from a cold scan");
}

/// The prefilter only saves work: parsing every file finds exactly the same things.
#[test]
fn prefilter_changes_nothing() {
    let (with, done) = scan_with_stats("pf-on", &[], &[], None);
    assert!(done["prefiltered"].as_u64().unwrap() > 0, "the fixture must include files the prefilter skips: {done}");
    let without = scan("pf-off", &[], &[("EGRESSLENS_NO_PREFILTER", "1")], None);
    assert_eq!(with, without, "EGRESSLENS_NO_PREFILTER=1 finds something the prefilter skipped");
}
