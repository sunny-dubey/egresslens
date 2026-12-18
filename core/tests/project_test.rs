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

/// The file cache trusts size and mtime only for files that were last written well before they were read.
/// An edit that keeps the size, landing in the same timestamp tick (or with its mtime restored, as `tar`
/// and `rsync -a` do), is caught by comparing the content.
#[test]
fn same_size_edit_with_same_mtime_is_rescanned() {
    let dir = std::env::temp_dir().join(format!("egresslens-racy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    let app = dir.join("app.py");
    let cache = dir.join(".cache/files.json");
    let scan = || {
        let out = Command::new(env!("CARGO_BIN_EXE_egresslens"))
            .args(["scan", dir.to_str().unwrap(), "--cache", cache.to_str().unwrap()])
            .env("EGRESSLENS_CACHE", dir.join(".cache/pkgs"))
            .env_remove("VIRTUAL_ENV")
            .output()
            .expect("run egresslens");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        stdout.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|d| d["type"] == "file")
            .flat_map(|d| d["env"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    std::fs::write(&app, "import os\n\nkey = os.environ[\"AAAA_KEY\"]\n").unwrap();
    let mtime = std::fs::metadata(&app).unwrap().modified().unwrap();
    assert_eq!(scan(), ["AAAA_KEY"]);
    std::fs::write(&app, "import os\n\nkey = os.environ[\"BBBB_KEY\"]\n").unwrap();
    std::fs::File::options().write(true).open(&app).unwrap().set_modified(mtime).unwrap();
    let after = scan();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(after, ["BBBB_KEY"], "the cached facts of the old content were served");
}

/// A repo with several go.mod files that require one module at different versions: the highest version is read
/// (v1.10.0 is after v1.9.0, though not as text), whatever order the folders are listed in. Here the calling file's
/// own module requires the highest, so that is also the version its build uses.
#[test]
fn go_module_required_twice_uses_highest_version() {
    let dir = std::env::temp_dir().join(format!("egresslens-gomods-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let modcache = dir.join("modcache/github.com/acme");
    for (v, body) in [("v1.9.0", "func Fetch(u string) { _ = u }\n"), ("v1.10.0", "func Fetch(u string) { http.Get(u) }\n")] {
        let m = modcache.join(format!("netlib@{v}"));
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("go.mod"), "module github.com/acme/netlib\n\ngo 1.22\n").unwrap();
        std::fs::write(m.join("netlib.go"), format!("package netlib\n\nimport \"net/http\"\n\nvar _ = http.Get\n\n{body}")).unwrap();
    }
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::create_dir_all(proj.join("svc")).unwrap();
    std::fs::write(proj.join("go.mod"), "module example.com/app\n\ngo 1.22\n\nrequire (\n\tgithub.com/acme/netlib v1.10.0\n)\n\nreplace github.com/acme/other v1.0.0 => ../other\n").unwrap();
    std::fs::write(proj.join("svc/go.mod"), "module example.com/app/svc\n\ngo 1.22\n\nrequire github.com/acme/netlib v1.9.0\n").unwrap();
    std::fs::write(proj.join("main.go"), "package main\n\nimport \"github.com/acme/netlib\"\n\nfunc main() {\n\tnetlib.Fetch(\"https://api.example.com/v1\")\n}\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_egresslens"))
        .args(["scan", proj.to_str().unwrap()])
        .env("GOMODCACHE", dir.join("modcache"))
        .env("EGRESSLENS_CACHE", dir.join(".cache"))
        .env_remove("VIRTUAL_ENV")
        .output()
        .expect("run egresslens");
    let _ = std::fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let records: Vec<serde_json::Value> = stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let calls: Vec<String> = records.iter().filter(|d| d["type"] == "file")
        .flat_map(|d| d["calls"].as_array().unwrap().iter().map(|c| format!("{} via {}", c["service"], c["package"])).collect::<Vec<_>>())
        .collect();
    assert_eq!(calls.len(), 1, "netlib.Fetch reaches the network in v1.10.0: {calls:?}\n{stdout}");
    let deps = records.iter().find(|d| d["type"] == "deps").expect("a deps record");
    let version = deps["packages"].as_array().unwrap().iter().find(|p| p["name"].as_str().unwrap_or("").contains("netlib"))
        .map(|p| p["version"].as_str().unwrap_or("").to_string());
    assert_eq!(version.as_deref(), Some("v1.10.0"), "{deps}");
}

/// A JS monorepo: its workspace packages, and a package importing its own name, are the project's own code,
/// never packages "not checked". A package that is only a test fixture is not a workspace package.
#[test]
fn js_workspace_packages_are_own() {
    let dir = std::env::temp_dir().join(format!("egresslens-workspace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    write(".git/HEAD", "");
    write("package.json", r#"{"name": "acme-root", "private": true}"#);
    write("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n  - '!packages/fixture-*'\n");
    write("packages/api/package.json", r#"{"name": "@acme/api"}"#);
    write("packages/api/index.ts", "export function get(u: string) { return fetch(u); }\n");
    write("packages/web/package.json", r#"{"name": "@acme/web"}"#);
    write("packages/web/app.ts", "import { get } from '@acme/api';\nimport { util } from '@acme/web/util';\nimport left from 'left-pad';\nget('/a'); left(util());\n");
    write("packages/fixture-lodash/package.json", r#"{"name": "lodash"}"#);
    write("packages/web/more.ts", "import _ from 'lodash';\n_.get({}, 'a');\n");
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
    let mut unchecked: Vec<&str> = deps["unchecked"].as_array().unwrap().iter().map(|u| u["name"].as_str().unwrap()).collect();
    unchecked.sort();
    assert_eq!(unchecked, ["left-pad", "lodash"], "workspace packages and self-imports are own; the excluded fixture is not");
}

/// With `"baseUrl": "."` in tsconfig.json, `import 'modules/sdk'` is the project's own `modules/sdk`: TypeScript
/// looks there before node_modules. It must not be treated (or downloaded) as an npm package named `modules`. A
/// folder without anything TypeScript could import (`webpack/` holding only config) doesn't hide the npm package.
/// A `paths` alias into the project (`@components/*`) is the project's own too; one into node_modules isn't.
#[test]
fn ts_base_url_and_paths_imports_are_own() {
    let dir = std::env::temp_dir().join(format!("egresslens-baseurl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in [".git", "modules/sdk", "examples", "webpack", "web/src/components/Card"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("tsconfig.json"), "{\n  // comments are allowed here\n  \"compilerOptions\": { \"baseUrl\": \".\", },\n}\n").unwrap();
    std::fs::write(dir.join("modules/sdk/index.ts"), "export function get(u: string) { return fetch(u); }\n").unwrap();
    std::fs::write(dir.join("webpack/base.config.js"), "module.exports = {};\n").unwrap();
    std::fs::write(dir.join("examples/run.ts"),
        "import { get } from 'modules/sdk';\nimport { thing } from 'not-installed-pkg';\nimport webpack from 'webpack';\n\nget('x');\nthing();\nwebpack();\n").unwrap();
    std::fs::write(dir.join("web/tsconfig.json"), r#"{ "compilerOptions": { "baseUrl": "./", "paths": {
        "@components/*": ["src/components/*"], "lodash": ["../node_modules/lodash/index"] } } }"#).unwrap();
    std::fs::write(dir.join("web/src/components/Card/index.tsx"), "export const Card = () => null;\n").unwrap();
    std::fs::write(dir.join("web/src/app.tsx"),
        "import { Card } from '@components/Card';\nimport { get } from 'lodash';\n\nCard();\nget({}, 'x');\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_egresslens"))
        .args(["scan", dir.to_str().unwrap()])
        .env("EGRESSLENS_CACHE", dir.join(".cache"))
        .output()
        .expect("run egresslens");
    let _ = std::fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let deps = stdout.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|d| d["type"] == "deps").expect("a deps record");
    let mut unchecked: Vec<&str> = deps["unchecked"].as_array().unwrap().iter().map(|u| u["name"].as_str().unwrap()).collect();
    unchecked.sort();
    assert_eq!(unchecked, ["lodash", "not-installed-pkg", "webpack"]);
}
