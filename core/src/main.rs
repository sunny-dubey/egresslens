//! egresslens scan <root> [--cache FILE] [--tests] [--only REL ...] [--threads N] [--python-site DIR] [--fetch]
//!
//! Prints one JSON object per line, as results are ready:
//!   {"type":"file", "path", "lang", "calls":[...], "env":[...]}     files with findings
//!   {"type":"deps", "packages":[...], "unchecked":[...], "fetched":[...], "python_site":[...]}
//!   {"type":"done", "languages":[{"name","files"}...], ...stats}
//!
//! With --fetch, file and deps lines come twice: first from the installed packages only (that deps line says
//! "downloading": true), then after downloading. The second time only changed files are sent; a file line
//! replaces the earlier one for its path, and one with no calls and no env means the file has nothing now.
//!
//! No list of services: a call is network if it reaches one of the language's built-in outbound
//! network functions, directly or through the package code it calls (graph.rs, deps.rs).
//!
//!   phase 1  walk (gitignore-aware, parallel) + a byte-level import scan of every file
//!   phase 2  summarise the third-party packages those imports name (cached machine-wide)
//!   phase 3  parse only files that use a network package, a built-in network module or env vars;
//!            classify their calls; stream results

mod classify;
mod deps;
mod extract;
mod fetch;
mod graph;
mod lang;

use classify::{Ctx, FileResult, Project};
use extract::FileFacts;
use lang::Lang;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, UNIX_EPOCH};

const MAX_BYTES: u64 = 2_000_000;
const CACHE_VERSION: &str = "c15";
/// A file whose mtime is this close to the moment it was read may have changed again within the same
/// timestamp tick (coarse clocks: FAT, HFS+, some network drives), so size and mtime can't vouch for it.
const RACY_NANOS: u128 = 2_000_000_000;
const SKIP_DIRS: &[&str] = &["node_modules", "vendor", "dist", "build", "target", ".next", ".nuxt", "coverage",
    "__pycache__", ".venv", "venv", "site-packages", "third_party", ".git", "out", "bower_components", "Pods"];

#[derive(Serialize, Deserialize, Clone)]
struct CacheEntry {
    size: u64,
    mtime: u128,
    /// CRC-32 of the content, checked when size and mtime match but the entry is racy (see RACY_NANOS)
    crc: u32,
    /// wall-clock time (ns since the epoch) when the content was last read or checked
    seen: u128,
    imports: Vec<String>,
    /// mentions a built-in network module or env accessor
    seedy: bool,
    facts: Option<FileFacts>,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    version: String,
    files: HashMap<String, CacheEntry>,
}

struct Opts {
    root: PathBuf,
    cache: Option<PathBuf>,
    tests: bool,
    only: Vec<String>,
    threads: usize,
    python_site: Option<PathBuf>,
    fetch: bool,
}

fn parse_args() -> Opts {
    let mut args = std::env::args().skip(1);
    let mut o = Opts { root: PathBuf::from("."), cache: None, tests: false, only: vec![], threads: 0, python_site: None, fetch: false };
    let mut positional = vec![];
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cache" => o.cache = args.next().map(PathBuf::from),
            "--tests" => o.tests = true,
            "--threads" => o.threads = args.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            "--only" => o.only.extend(args.next()),
            "--python-site" => o.python_site = args.next().map(PathBuf::from),
            "--fetch" => o.fetch = true,
            "-h" | "--help" => {
                eprintln!("usage: egresslens scan <root> [--cache FILE] [--tests] [--only REL]... [--threads N] [--python-site DIR] [--fetch]");
                std::process::exit(0);
            }
            _ => positional.push(a),
        }
    }
    if positional.first().map(|s| s.as_str()) == Some("scan") {
        positional.remove(0);
    }
    if let Some(r) = positional.first() {
        o.root = PathBuf::from(r);
    }
    o
}

fn walk(root: &Path, tests: bool) -> Vec<(String, Lang)> {
    let files = Mutex::new(Vec::new());
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(true)
        .hidden(true)
        .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false)
            && SKIP_DIRS.contains(&e.file_name().to_str().unwrap_or(""))))
        .build_parallel();
    walker.run(|| {
        Box::new(|entry| {
            if let Ok(e) = entry {
                if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    if let Ok(rel) = e.path().strip_prefix(root) {
                        let rel = rel.to_string_lossy().replace('\\', "/");
                        if let Some(lang) = Lang::from_path(&rel) {
                            if tests || !lang.is_test_file(&rel) {
                                files.lock().unwrap().push((rel, lang));
                            }
                        }
                    }
                }
            }
            ignore::WalkState::Continue
        })
    });
    let mut v = files.into_inner().unwrap();
    v.sort();
    v
}

/// The project's own import roots, so its packages are never treated as dependencies.
fn project_info(root: &Path, files: &[(String, Lang)]) -> Project {
    const CONTAINERS: &[&str] = &["src", "lib", "python", "packages", "apps", "libs", "backend", "server", "services"];
    let mut local_roots = HashSet::new();
    let mut local_names = HashSet::new();
    for (rel, lang) in files {
        if *lang != Lang::Python {
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        for p in &parts {
            local_names.insert(p.trim_end_matches(".py").to_string());
        }
        local_roots.insert(parts[0].trim_end_matches(".py").to_string());
        if parts.len() > 1 && CONTAINERS.contains(&parts[0]) {
            local_roots.insert(parts[1].trim_end_matches(".py").to_string());
        }
    }
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str() {
                if e.path().is_dir() && !n.starts_with('.') {
                    local_roots.insert(n.to_string());
                } else if let Some(stem) = n.strip_suffix(".py") {
                    local_roots.insert(stem.to_string());
                }
            }
        }
    }
    let mut go_modules = vec![];
    for e in ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(4)).sort_by_file_name(|a, b| a.cmp(b)).build().flatten() {
        if e.file_name() == "go.mod" {
            if let Ok(t) = std::fs::read_to_string(e.path()) {
                if let Some(line) = t.lines().find(|l| l.trim_start().starts_with("module ")) {
                    go_modules.push(line.trim_start()[7..].trim().to_string());
                }
            }
        }
    }
    let (js_workspace, js_packages) = js_packages(root);
    let js_configs = js_configs(root);
    Project { local_roots, go_modules, local_names, js_workspace, js_packages, js_configs, js_base_hits: Default::default() }
}

/// Every tsconfig.json / jsconfig.json that sets `baseUrl` or `paths`, in path order.
fn js_configs(root: &Path) -> Vec<classify::JsConfig> {
    let walker = ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(8)).sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false) && SKIP_DIRS.contains(&e.file_name().to_str().unwrap_or(""))))
        .build();
    let Ok(real_root) = root.canonicalize() else { return vec![] };
    // inside the project, and not an installed package
    let ours = |p: &Path| p.starts_with(&real_root) && !p.components().any(|c| c.as_os_str() == "node_modules");
    let mut out = vec![];
    for e in walker.flatten() {
        let n = e.file_name().to_str().unwrap_or("");
        if n != "tsconfig.json" && n != "jsconfig.json" {
            continue;
        }
        let Some(dir) = e.path().parent() else { continue };
        let Some(v) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&jsonc(&t)).ok()) else { continue };
        let opts = &v["compilerOptions"];
        let base_url = opts["baseUrl"].as_str();
        let base = base_url.and_then(|b| dir.join(b).canonicalize().ok()).filter(|b| ours(b));
        // paths are relative to baseUrl, or to the config's folder without one
        let rel_to = base_url.map(|b| dir.join(b)).unwrap_or_else(|| dir.to_path_buf());
        let mut paths = vec![];
        for (key, targets) in opts["paths"].as_object().into_iter().flatten() {
            let inside = targets.as_array().into_iter().flatten().filter_map(|t| t.as_str()).any(|t| {
                let t = t.split('*').next().unwrap_or(t);
                if t.split(['/', '\\']).any(|seg| seg == "node_modules") {
                    return false; // an installed package, even before it's installed
                }
                let mut p = rel_to.join(t);
                // the part before `*` may name a folder or a file prefix: check the nearest folder that exists
                while !p.exists() && p.pop() {}
                p.canonicalize().is_ok_and(|p| ours(&p))
            });
            if inside {
                paths.push(key.strip_suffix('*').unwrap_or(key).to_string());
            }
        }
        if base.is_none() && paths.is_empty() {
            continue;
        }
        let scope = dir.strip_prefix(root).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        out.push(classify::JsConfig { scope, base, paths });
    }
    out
}

/// JSON with comments and trailing commas (tsconfig.json) as plain JSON. Works on bytes: comments and the
/// characters it looks for are ASCII, and everything else is copied as it is.
fn jsonc(text: &str) -> String {
    let b = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let (mut i, mut in_str) = (0, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
            out.push(c);
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        } else if b[i..].starts_with(b"/*") {
            i = b[i + 2..].windows(2).position(|w| w == b"*/").map(|j| i + 2 + j + 2).unwrap_or(b.len());
            continue;
        } else if c == b',' && b[i + 1..].iter().find(|x| !x.is_ascii_whitespace()).is_some_and(|x| *x == b'}' || *x == b']') {
            // a trailing comma
        } else {
            out.push(c);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The project's npm packages: the names of its workspace packages, and every package.json's (folder, name).
fn js_packages(root: &Path) -> (HashSet<String>, Vec<(String, String)>) {
    let mut packages = vec![];
    let walker = ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(8)).sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false) && SKIP_DIRS.contains(&e.file_name().to_str().unwrap_or(""))))
        .build();
    for e in walker.flatten() {
        if e.file_name() != "package.json" {
            continue;
        }
        let Some(name) = std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v["name"].as_str().map(|s| s.to_string())).filter(|n| !n.is_empty()) else { continue };
        let dir = e.path().parent().and_then(|d| d.strip_prefix(root).ok()).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        packages.push((dir, name));
    }
    let globs = workspace_globs(root);
    let mut workspace = HashSet::new();
    for (dir, name) in &packages {
        let included = globs.iter().filter(|g| !g.starts_with('!')).any(|g| glob_match(g, dir));
        let excluded = globs.iter().filter_map(|g| g.strip_prefix('!')).any(|g| glob_match(g, dir));
        if included && !excluded {
            workspace.insert(name.clone());
        }
    }
    (workspace, packages)
}

/// Workspace folder globs, from pnpm-workspace.yaml, the root package.json's `workspaces` and lerna.json.
fn workspace_globs(root: &Path) -> Vec<String> {
    let mut globs = vec![];
    let json = |name: &str| std::fs::read(root.join(name)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let strings = |v: &serde_json::Value| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<_>>());
    if let Some(pkg) = json("package.json") {
        // "workspaces": ["packages/*"], or (yarn) {"packages": ["packages/*"]}
        globs.extend(strings(&pkg["workspaces"]).or_else(|| strings(&pkg["workspaces"]["packages"])).unwrap_or_default());
    }
    if let Some(lerna) = json("lerna.json") {
        globs.extend(strings(&lerna["packages"]).unwrap_or_default());
    }
    // pnpm-workspace.yaml: the list under `packages:` (only that key is read, so no YAML parser is needed)
    if let Ok(text) = std::fs::read_to_string(root.join("pnpm-workspace.yaml")) {
        let mut inside = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if !line.starts_with([' ', '\t', '-']) && !trimmed.is_empty() && !trimmed.starts_with('#') {
                inside = trimmed == "packages:";
                continue;
            }
            if let (true, Some(item)) = (inside, trimmed.strip_prefix('-')) {
                let item = item.split(" #").next().unwrap_or("").trim().trim_matches(['\'', '"']);
                if !item.is_empty() {
                    globs.push(item.to_string());
                }
            }
        }
    }
    globs.iter().map(|g| g.trim_start_matches("./").trim_end_matches('/').to_string()).collect()
}

/// A workspace glob against a folder path (both relative to the root, `/`-separated): `*` stands for any part of one
/// folder name, `**` for any number of folders.
fn glob_match(glob: &str, path: &str) -> bool {
    fn seg(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => seg(&p[1..], s) || (!s.is_empty() && seg(p, &s[1..])),
            (Some(a), Some(b)) if a == b => seg(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn parts(g: &[&str], p: &[&str]) -> bool {
        match (g.first(), p.first()) {
            (None, None) => true,
            (Some(&"**"), _) => parts(&g[1..], p) || (!p.is_empty() && parts(g, &p[1..])),
            (Some(a), Some(b)) => seg(a.as_bytes(), b.as_bytes()) && parts(&g[1..], &p[1..]),
            _ => false,
        }
    }
    let g: Vec<&str> = glob.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let p: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    parts(&g, &p)
}

/// Phase 1: imports without parsing.
fn quick_imports(lang: Lang, src: &[u8]) -> Vec<String> {
    static PY: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    static GO: OnceLock<Regex> = OnceLock::new();
    let text = String::from_utf8_lossy(src);
    let mut out = vec![];
    match lang {
        Lang::Python => {
            let re = PY.get_or_init(|| Regex::new(r"(?m)^[ \t]*(?:from[ \t]+([\w.]+)[ \t]+import|import[ \t]+([\w.]+(?:[ \t]*,[ \t]*[\w.]+)*))").unwrap());
            for c in re.captures_iter(&text) {
                if let Some(m) = c.get(1) {
                    out.push(m.as_str().to_string());
                } else if let Some(m) = c.get(2) {
                    out.extend(m.as_str().split(',').map(|s| s.trim().to_string()));
                }
            }
        }
        Lang::Go => {
            let re = GO.get_or_init(|| Regex::new(r#"(?m)^[ \t]*(?:import[ \t]+)?(?:[\w.]+[ \t]+)?"([\w.\-~/]+)"[ \t]*(?://.*)?\r?$"#).unwrap());
            out.extend(re.captures_iter(&text).map(|c| c[1].to_string()));
        }
        _ => {
            let re = JS.get_or_init(|| Regex::new(r#"(?:\bfrom\s*|\brequire\(\s*|\bimport\(\s*|\bimport\s+)['"]([^'"\n]+)['"]"#).unwrap());
            out.extend(re.captures_iter(&text).map(|c| c[1].to_string()));
        }
    }
    out.sort();
    out.dedup();
    out
}

fn seedy(lang: Lang, src: &[u8]) -> bool {
    let t = String::from_utf8_lossy(src);
    lang.seed_tokens().iter().chain(lang.env_tokens()).any(|tok| t.contains(tok))
}

thread_local! {
    static PARSERS: RefCell<HashMap<Lang, tree_sitter::Parser>> = RefCell::new(HashMap::new());
}

fn parse(rel: &str, lang: Lang, src: &[u8]) -> FileFacts {
    PARSERS.with(|ps| {
        let mut ps = ps.borrow_mut();
        let p = ps.entry(lang).or_insert_with(|| {
            let mut p = tree_sitter::Parser::new();
            p.set_language(&lang.grammar()).expect("grammar/runtime version mismatch");
            p
        });
        extract::extract(rel, lang, src, p)
    })
}

type PkgKey = (Lang, String, PathBuf);

fn pkg_key(lang: Lang, spec: &str, from: &Path) -> PkgKey {
    (lang, graph::package_of(lang, spec), if lang.ecosystem() == "npm" { from.to_path_buf() } else { PathBuf::new() })
}

fn main() {
    // `egresslens facts FILE`: what the extractor sees in one file (for debugging detection)
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(|s| s.as_str()) == Some("facts") {
        for f in &argv[2..] {
            let Some(lang) = Lang::from_path(f) else { continue };
            let src = std::fs::read(f).unwrap_or_default();
            let mut p = tree_sitter::Parser::new();
            p.set_language(&lang.grammar()).expect("grammar");
            println!("{}", serde_json::to_string_pretty(&extract::extract(f, lang, &src, &mut p)).unwrap());
        }
        return;
    }
    let o = parse_args();
    let t0 = Instant::now();
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let root = deps::plain(o.root.canonicalize().unwrap_or_else(|_| {
        eprintln!("egresslens: no such directory {}", o.root.display());
        std::process::exit(2)
    }));
    let _ = rayon::ThreadPoolBuilder::new().num_threads(o.threads).stack_size(16 << 20).build_global();
    let no_prefilter = std::env::var("EGRESSLENS_NO_PREFILTER").is_ok();
    let mut cache: Cache = o.cache.as_ref().and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if cache.version != CACHE_VERSION {
        cache = Cache { version: CACHE_VERSION.into(), files: HashMap::new() };
    }
    let all_files = walk(&root, o.tests);
    let files: Vec<(String, Lang)> = if o.only.is_empty() { all_files.clone() } else {
        o.only.iter().filter_map(|r| Lang::from_path(r).map(|l| (r.clone(), l))).collect()
    };
    let project = project_info(&root, &all_files);
    let dir_of = |rel: &str| root.join(rel).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| root.clone());

    // ---------------------------------------------------------------- phase 1: imports
    let large = AtomicUsize::new(0);
    let cached = AtomicUsize::new(0);
    type Entry = (String, Lang, Option<CacheEntry>, Option<Vec<u8>>);
    let entries: Vec<Entry> = files.par_iter().map(|(rel, lang)| {
        let full = root.join(rel);
        let Ok(meta) = std::fs::metadata(&full) else { return (rel.clone(), *lang, None, None) };
        let size = meta.len();
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        let mut read = None;
        if let Some(c) = cache.files.get(rel) {
            if c.size == size && c.mtime == mtime {
                if mtime.saturating_add(RACY_NANOS) < c.seen {
                    cached.fetch_add(1, Ordering::Relaxed);
                    return (rel.clone(), *lang, Some(c.clone()), None);
                }
                // racy: written too close to when it was read, so compare the content
                let Ok(src) = std::fs::read(&full) else { return (rel.clone(), *lang, None, None) };
                if crc32fast::hash(&src) == c.crc {
                    cached.fetch_add(1, Ordering::Relaxed);
                    return (rel.clone(), *lang, Some(CacheEntry { seen: now, ..c.clone() }), None);
                }
                read = Some(src);
            }
        }
        if size > MAX_BYTES {
            large.fetch_add(1, Ordering::Relaxed);
            return (rel.clone(), *lang, None, None);
        }
        let src = match read {
            Some(src) => src,
            None => match std::fs::read(&full) { Ok(src) => src, Err(_) => return (rel.clone(), *lang, None, None) },
        };
        let lines = src.iter().filter(|&&b| b == b'\n').count().max(1);
        if src.len() / lines > 400 {
            large.fetch_add(1, Ordering::Relaxed); // minified or generated
            return (rel.clone(), *lang, None, None);
        }
        let e = CacheEntry { size, mtime, crc: crc32fast::hash(&src), seen: now, imports: quick_imports(*lang, &src), seedy: seedy(*lang, &src), facts: None };
        (rel.clone(), *lang, Some(e), Some(src))
    }).collect();

    // Phases 2 and 3 run once, or twice when downloading is on: downloads can take minutes, so a first pass with
    // only the installed packages shows results right away, and the full pass then re-sends what it changes.
    // The full pass starts from nothing, so its answers are exactly those of a single pass.
    let fetcher = if o.fetch { deps::cache_root().map(|c| fetch::Fetcher::new(&root, &c)) } else { None };
    let mut passes: Vec<Option<fetch::Fetcher>> = vec![fetcher];
    if passes[0].is_some() {
        passes.insert(0, None);
    }
    let n_passes = passes.len();
    let stdout = std::io::stdout();
    let mut w = std::io::BufWriter::new(stdout.lock());
    // what the last pass sent for each file, so a later pass sends only what changed
    let mut sent: HashMap<String, String> = HashMap::new();
    let parsed = AtomicUsize::new(0);
    let prefiltered = AtomicUsize::new(0);
    let mut deps_ms = 0;
    let mut deps_scanned = 0;
    let mut n_packages = 0;
    let mut n_unchecked = 0;
    let mut entries = entries;
    let mut facts: Vec<(String, Lang, CacheEntry)> = vec![];
    // the packages the preview pass couldn't check, most-called first: what the fetch pass downloads first
    let mut wanted: Vec<(String, &'static str)> = vec![];
    for (pass, fetcher) in passes.into_iter().enumerate() {
        if let Some(f) = &fetcher {
            f.prefetch(&wanted);
        }
        let preview = pass + 1 < n_passes;
        // ---------------------------------------------------------------- phase 2: packages
        let t_deps = Instant::now();
        let env = deps::Env::discover(&root, o.python_site.clone());
        let mut resolver = deps::Resolver::new(env, fetcher);
        resolver.save_summaries = !preview;
        let mut pkg_state: HashMap<PkgKey, (bool, bool)> = HashMap::new(); // (reaches the network, installed)
        for (rel, lang, e, _) in &entries {
            let Some(e) = e else { continue };
            let from = dir_of(rel);
            for spec in &e.imports {
                if graph::is_stdlib(*lang, spec) || project.is_own(*lang, spec, rel) {
                    continue;
                }
                let key = pkg_key(*lang, spec, &from);
                if pkg_state.contains_key(&key) {
                    continue;
                }
                let st = match resolver.summary(*lang, spec, &from) {
                    Some((_, s)) => (s.network || !s.reexports.is_empty(), true),
                    None => (false, resolver.locate(*lang, spec, &from).is_some()),
                };
                pkg_state.insert(key, st);
            }
        }
        // Go: which database the project's database/sql calls reach, from the drivers it imports (usually blank: _ "github.com/lib/pq")
        let mut sql = classify::SqlDrivers::default();
        let mut go_pkgs: Vec<&PkgKey> = pkg_state.keys().filter(|k| k.0 == Lang::Go).collect();
        go_pkgs.sort();
        for (lang, spec, _) in go_pkgs {
            if let Some((loc, s)) = resolver.summary(*lang, spec, &root) {
                if !s.sql_drivers.is_empty() {
                    if std::env::var_os("EGRESSLENS_TRACE").is_some() {
                        eprintln!("trace: {} registers sql drivers {:?}; network: {}, via {:?}", loc.name, s.sql_drivers, s.network, s.via);
                    }
                    sql.found = true;
                    // a driver of its own (lib/pq dials the server), not a mock or wrapper that only calls database/sql
                    if s.via.iter().any(|v| v != "database/sql") && !sql.network.iter().any(|(l, _)| l.name == loc.name) {
                        sql.network.push((loc, s));
                    }
                }
            }
        }
        sql.network.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        deps_ms += t_deps.elapsed().as_millis() as u64;

        // ---------------------------------------------------------------- phase 3: parse + classify
        let needs_parse = |rel: &str, lang: Lang, e: &CacheEntry| -> bool {
            if no_prefilter || e.seedy {
                return true;
            }
            let from = dir_of(rel);
            e.imports.iter().any(|spec| {
                if graph::is_stdlib(lang, spec) || project.is_own(lang, spec, rel) {
                    return false;
                }
                // network packages, and uninstalled ones (so their calls can be counted as unchecked)
                pkg_state.get(&pkg_key(lang, spec, &from)).map(|(net, installed)| *net || !*installed).unwrap_or(false)
            })
        };
        // the last pass counts what was skipped; parsing is counted once, whichever pass does it
        prefiltered.store(0, Ordering::Relaxed);
        facts = entries.into_par_iter().filter_map(|(rel, lang, e, src)| {
            let mut e = e?;
            if !needs_parse(&rel, lang, &e) {
                prefiltered.fetch_add(1, Ordering::Relaxed);
                return Some((rel, lang, e));
            }
            if e.facts.is_none() {
                let src = match src { Some(s) => s, None => std::fs::read(root.join(&rel)).ok()? };
                parsed.fetch_add(1, Ordering::Relaxed);
                e.facts = Some(parse(&rel, lang, &src));
            }
            Some((rel, lang, e))
        }).collect();

        let mut unchecked: HashMap<(String, &'static str), usize> = HashMap::new();
        let mut used = HashMap::new();
        let mut now_sent: HashMap<String, String> = HashMap::new();
        {
            let mut ctx = Ctx { sql: &sql, resolver: &mut resolver, project: &project, root: &root, unchecked: &mut unchecked, used: &mut used };
            for (rel, _, e) in &facts {
                let Some(f) = &e.facts else { continue };
                let r: FileResult = classify::classify(f, &mut ctx);
                if r.calls.is_empty() && r.env.is_empty() {
                    continue;
                }
                let mut v = serde_json::to_value(&r).unwrap();
                v["type"] = "file".into();
                let line = v.to_string();
                if sent.get(rel) != Some(&line) {
                    let _ = writeln!(w, "{line}");
                    let _ = w.flush();
                }
                now_sent.insert(rel.clone(), line);
            }
        }
        // a file the earlier pass reported that now has nothing: an empty result, in path order
        let mut emptied: Vec<&String> = sent.keys().filter(|k| !now_sent.contains_key(*k)).collect();
        emptied.sort();
        for rel in emptied {
            let lang = facts.iter().find(|(r, _, _)| r == rel).and_then(|(_, _, e)| e.facts.as_ref()).map(|f| f.lang.as_str()).unwrap_or("");
            let _ = writeln!(w, "{}", serde_json::json!({"type": "file", "path": rel, "lang": lang, "calls": [], "env": []}));
        }
        sent = now_sent;
        let mut packages: Vec<serde_json::Value> = used.values().map(|(loc, s, calls)| serde_json::json!({
            "name": loc.name, "ecosystem": loc.ecosystem, "version": loc.meta.version, "summary": loc.meta.summary,
            "homepage": loc.meta.homepage, "hosts": s.hosts, "via": s.via, "calls": calls,
            "requires": loc.meta.requires.iter().map(|r| match loc.ecosystem {
                "pypi" => crate::deps::norm_dist(r), "go" => crate::deps::go_short(r), _ => r.clone() }).collect::<Vec<_>>(), "keywords": loc.meta.keywords,
        })).collect();
        // same input, same output: ties broken by name, never by hash order
        packages.sort_by(|a, b| b["calls"].as_u64().cmp(&a["calls"].as_u64()).then(a["name"].as_str().cmp(&b["name"].as_str())));
        n_packages = packages.len();
        let mut unchecked: Vec<((String, &str), usize)> = unchecked.into_iter().collect();
        unchecked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        n_unchecked = unchecked.len();
        wanted = unchecked.iter().map(|((n, eco), _)| (n.clone(), *eco)).collect();
        deps_scanned += resolver.scanned;
        // downloads run in parallel, so the log is in no particular order: sorted, for the same output every time
        let mut fetched: Vec<String> = resolver.fetcher.as_ref().map(|f| f.log.lock().unwrap().clone()).unwrap_or_default();
        fetched.sort();
        let fetch_limited = resolver.fetcher.as_ref().is_some_and(|f| f.limited.load(Ordering::Relaxed));
        let manifests: Vec<&str> = ["package.json", "requirements.txt", "pyproject.toml", "go.mod", "Pipfile", "poetry.lock", "uv.lock"]
            .into_iter().filter(|m| root.join(m).is_file()).collect();
        let mut deps_msg = serde_json::json!({"type": "deps", "packages": packages, "fetched": fetched, "manifests": manifests,
            "unchecked": unchecked.iter().map(|((n, eco), c)| serde_json::json!({"name": n, "ecosystem": eco, "calls": c})).collect::<Vec<_>>(),
            // where Python packages were read from, so the extension can say which environment it used
            "python_site": resolver.env.python_sites().iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>()});
        if resolver.fetcher.is_some() {
            deps_msg["fetch"] = true.into(); // missing packages were downloaded (or already in the download cache)
        }
        if fetch_limited {
            // some packages weren't downloaded: the most-called were, and the rest are still listed as not checked
            deps_msg["fetch_limited"] = true.into();
        }
        if preview {
            // the packages not checked yet are being downloaded now; a later deps message replaces this one
            deps_msg["downloading"] = true.into();
        }
        let _ = writeln!(w, "{deps_msg}");
        let _ = w.flush();
        if preview {
            entries = std::mem::take(&mut facts).into_iter().map(|(rel, lang, e)| (rel, lang, Some(e), None)).collect();
        } else {
            entries = vec![];
        }
    }

    if let Some(p) = &o.cache {
        let mut files_map: HashMap<String, CacheEntry> = facts.into_iter().map(|(rel, _, e)| (rel, e)).collect();
        if !o.only.is_empty() {
            for (k, v) in cache.files {
                files_map.entry(k).or_insert(v);
            }
        }
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, serde_json::to_vec(&Cache { version: CACHE_VERSION.into(), files: files_map }).unwrap());
    }
    // the project's language mix (all its files, not just this run's): most files first, ties by name
    let mut langs: HashMap<&str, usize> = HashMap::new();
    for (_, lang) in &all_files {
        *langs.entry(if *lang == Lang::Tsx { Lang::TypeScript.name() } else { lang.name() }).or_default() += 1;
    }
    let mut langs: Vec<(&str, usize)> = langs.into_iter().collect();
    langs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let done = serde_json::json!({
        "type": "done", "files": files.len(),
        "languages": langs.iter().map(|(name, n)| serde_json::json!({"name": name, "files": n})).collect::<Vec<_>>(), "parsed": parsed.into_inner(), "prefiltered": prefiltered.into_inner(),
        "cached": cached.into_inner(), "skipped_large": large.into_inner(), "ms": t0.elapsed().as_millis() as u64,
        "deps_ms": deps_ms, "deps_packages": n_packages, "deps_scanned": deps_scanned, "deps_unchecked": n_unchecked,
    });
    let _ = writeln!(w, "{done}");
}

#[cfg(test)]
mod import_tests {
    use super::*;

    /// Windows checkouts have CRLF line endings, and imports often carry a comment: neither may hide an import
    /// (the prefilter would then skip the file, and a blank-imported database driver would go unfound).
    #[test]
    fn workspace_globs_match_folders() {
        assert!(glob_match("packages/*", "packages/cli"));
        assert!(!glob_match("packages/*", "packages/@n8n/db"));
        assert!(glob_match("packages/@n8n/*", "packages/@n8n/db"));
        assert!(glob_match("packages/frontend/**", "packages/frontend/editor-ui"));
        assert!(glob_match("packages/frontend/**", "packages/frontend/@n8n/design-system"));
        assert!(glob_match("crates/*/js", "crates/napi/js"));
        assert!(glob_match("packages/core-*", "packages/core-auth"));
        assert!(!glob_match("apps/*", "packages/web"));
    }

    #[test]
    fn pnpm_workspace_yaml_packages_only() {
        let dir = std::env::temp_dir().join(format!("egresslens-pnpm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pnpm-workspace.yaml"), "hoist: true\npackages:\n  - packages/*\n  # a comment\n  - 'apps/*' # trailing\n  - \"!packages/private/**\"\n\ncatalog:\n  typescript: ~5.8.3\n").unwrap();
        let globs = workspace_globs(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(globs, ["packages/*", "apps/*", "!packages/private/**"]);
    }

    #[test]
    fn go_imports_with_crlf_and_comments() {
        let src = "package p\r\n\r\nimport (\r\n\t\"database/sql\"\r\n\t_ \"github.com/lib/pq\" // postgres\r\n\tpi \"github.com/stripe/stripe-go/v76/paymentintent\"\r\n)\r\nimport \"github.com/acme/one\" // single\r\n";
        let got = quick_imports(Lang::Go, src.as_bytes());
        for want in ["database/sql", "github.com/lib/pq", "github.com/stripe/stripe-go/v76/paymentintent", "github.com/acme/one"] {
            assert!(got.iter().any(|g| g == want), "missing {want} in {got:?}");
        }
    }
}
