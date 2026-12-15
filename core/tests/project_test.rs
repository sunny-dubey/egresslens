//! What counts as the project's own code.

use std::process::Command;

/// A script imports a module beside it (`from _guard import check`). The module is committed, but a
/// `.gitignore` pattern hides it from the scan: it is still the project's own, never a package "not checked".
#[test]
fn sibling_module_hidden_by_gitignore_is_own() {
    let dir = std::env::temp_dir().join(format!("egresslens-sibling-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(dir.join(".gitignore"), "scripts/*.py\n!scripts/run.py\n").unwrap();
    std::fs::write(dir.join("scripts/_guard.py"), "def check():\n    return True\n").unwrap();
    std::fs::write(dir.join("scripts/run.py"), "from _guard import check\nimport not_installed_pkg\n\ncheck()\nnot_installed_pkg.go()\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_egresslens"))
        .args(["scan", dir.to_str().unwrap()])
        .env("EGRESSLENS_CACHE", dir.join(".cache"))
        .env_remove("VIRTUAL_ENV")
        .output()
        .expect("run egresslens");
    let _ = std::fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let deps = stdout.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|d| d["type"] == "deps").expect("a deps record");
    let unchecked: Vec<&str> = deps["unchecked"].as_array().unwrap().iter().map(|u| u["name"].as_str().unwrap()).collect();
    assert_eq!(unchecked, ["not_installed_pkg"], "only the missing package is unchecked");
}
