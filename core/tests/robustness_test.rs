//! Inputs that must never stop a scan. One file the scanner can't handle must not cost the user every other result.

use std::process::Command;

fn scan(dir: &std::path::Path) -> (bool, String) {
    let cache = dir.join(".cache");
    let out = Command::new(env!("CARGO_BIN_EXE_egresslens"))
        .args(["scan", dir.to_str().unwrap()])
        .env("EGRESSLENS_CACHE", &cache)
        .env_remove("VIRTUAL_ENV")
        .output()
        .expect("run egresslens");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Text before a URL scheme can be any script: "请访问https://…" once crashed the whole scan.
#[test]
fn non_ascii_text_around_urls() {
    let dir = std::env::temp_dir().join(format!("egresslens-unicode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), "import urllib.request\nurllib.request.urlopen(\"请访问https://api.one.io/x\")\nurllib.request.urlopen(\"ühttps://api.two.io\")\nurllib.request.urlopen(\"🚀https://api.three.io\")\n").unwrap();
    std::fs::write(dir.join("b.ts"), "fetch(`データhttps://api.four.io/${id}`);\n").unwrap();
    std::fs::write(dir.join("c.go"), "package c\n\nimport \"net/http\"\n\nfunc f() { http.Get(\"Привет https://api.five.io\") }\n").unwrap();
    let (ok, out) = scan(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "the scan must finish");
    for host in ["api.one.io", "api.two.io", "api.three.io", "api.four.io", "api.five.io"] {
        assert!(out.contains(host), "{host} not found in:\n{out}");
    }
}

/// Deeply nested code (generated data tables, long builder chains) once overflowed the stack and aborted the
/// whole scan: the syntax tree is walked without recursion.
#[test]
fn deeply_nested_code() {
    let dir = std::env::temp_dir().join(format!("egresslens-deep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let depth = 100_000;
    let nested = format!("{}1{}", "[\n".repeat(depth), "\n]".repeat(depth));
    std::fs::write(dir.join("deep.py"), format!("import os\n\nKEY = os.environ[\"DEEP_KEY\"]\nTABLE = {nested}\n")).unwrap();
    let (ok, out) = scan(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "the scan must finish");
    assert!(out.contains("DEEP_KEY"), "DEEP_KEY not found in:\n{out}");
}
