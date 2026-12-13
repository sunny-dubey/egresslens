//! egresslens scan <root> [--cache FILE] [--tests] [--only REL ...] [--threads N]
//!
//! Prints one JSON object per line, as files finish (so an editor can show results immediately):
//!   {"type":"file", "path", "lang", "calls":[...], "env":[...]}     only for files with findings
//!   {"type":"done", "files", "parsed", "prefiltered", "cached", "skipped_large", "ms"}
//!
//! Speed: a parallel .gitignore-aware walk (ripgrep's `ignore` crate); a byte-level prefilter
//! (Aho-Corasick) so only files that mention a known client, package, URL or env accessor are
//! parsed; native tree-sitter on every core (rayon); and a cache keyed by size + mtime.

mod analyze;
mod catalog;
mod deps;
mod lang;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use analyze::FileResult;
use catalog::Catalog;
use lang::Lang;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};

const MAX_BYTES: u64 = 2_000_000;
const SKIP_DIRS: &[&str] = &["node_modules", "vendor", "dist", "build", "target", ".next", ".nuxt", "coverage",
    "__pycache__", ".venv", "venv", "site-packages", "third_party", ".git", "out", "bower_components", "Pods"];

#[derive(Serialize, Deserialize, Clone)]
struct CacheEntry {
    size: u64,
    mtime: u128,
    result: Option<FileResult>,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    version: String,
    files: HashMap<String, CacheEntry>,
    /// dependency verdicts, keyed by installed location + version
    #[serde(default)]
    packages: deps::Cache,
}

struct Opts {
    root: PathBuf,
    cache: Option<PathBuf>,
    tests: bool,
    only: Vec<String>,
    threads: usize,
    python_site: Option<PathBuf>,
    no_deps: bool,
}

fn parse_args() -> Opts {
    let mut args = std::env::args().skip(1);
    let mut o = Opts { root: PathBuf::from("."), cache: None, tests: false, only: vec![], threads: 0, python_site: None, no_deps: false };
    let mut positional = vec![];
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cache" => o.cache = args.next().map(PathBuf::from),
            "--tests" => o.tests = true,
            "--threads" => o.threads = args.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            "--only" => o.only.extend(args.next()),
            "--python-site" => o.python_site = args.next().map(PathBuf::from),
            "--no-deps" => o.no_deps = true,
            "-h" | "--help" => {
                eprintln!("usage: egresslens scan <root> [--cache FILE] [--tests] [--only REL]... [--threads N] [--python-site DIR] [--no-deps]");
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

fn prefilters(cat: &Catalog) -> HashMap<&'static str, AhoCorasick> {
    let mut m = HashMap::new();
    for eco in ["pypi", "npm", "go"] {
        let toks: Vec<String> = cat.tokens.get(eco).cloned().unwrap_or_default();
        let ac = AhoCorasickBuilder::new().ascii_case_insensitive(true).match_kind(MatchKind::LeftmostFirst).build(&toks).unwrap();
        m.insert(eco, ac);
    }
    m
}

/// The project's own import roots, so its packages are never reported as third-party.
fn project_info(root: &Path, files: &[(String, Lang)]) -> analyze::Project {
    const CONTAINERS: &[&str] = &["src", "lib", "python", "packages", "apps", "libs", "backend", "server", "services"];
    let mut local_roots = std::collections::HashSet::new();
    for (rel, lang) in files {
        if *lang != Lang::Python {
            continue;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        let first = parts[0].trim_end_matches(".py");
        local_roots.insert(first.to_string());
        if parts.len() > 1 && CONTAINERS.contains(&parts[0]) {
            local_roots.insert(parts[1].trim_end_matches(".py").to_string());
        }
    }
    // top-level folders and modules (tests/, scripts/, conftest.py...) are the project's own too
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
    let walker = ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(4)).build();
    for e in walker.flatten() {
        if e.file_name() == "go.mod" {
            if let Ok(t) = std::fs::read_to_string(e.path()) {
                if let Some(line) = t.lines().find(|l| l.trim_start().starts_with("module ")) {
                    go_modules.push(line.trim_start()[7..].trim().to_string());
                }
            }
        }
    }
    analyze::Project { local_roots, go_modules }
}

thread_local! {
    static PARSERS: RefCell<HashMap<Lang, tree_sitter::Parser>> = RefCell::new(HashMap::new());
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("tokens") {
        // debugging aid: the prefilter tokens for one ecosystem
        let cat = Catalog::load(include_str!("../data/services.json"));
        let eco = std::env::args().nth(2).unwrap_or_else(|| "go".into());
        let mut t = cat.tokens.get(eco.as_str()).cloned().unwrap_or_default();
        t.sort();
        println!("{}", serde_json::to_string(&t).unwrap());
        return;
    }
    let o = parse_args();
    let t0 = Instant::now();
    let root = o.root.canonicalize().unwrap_or_else(|_| {
        eprintln!("egresslens: no such directory {}", o.root.display());
        std::process::exit(2)
    });
    let cat = Catalog::load(include_str!("../data/services.json"));
    let filters = prefilters(&cat);
    // for verification only: proves the prefilter drops no detections
    let no_prefilter = std::env::var("EGRESSLENS_NO_PREFILTER").is_ok();
    let cache_version = format!("{}-{}", env!("CARGO_PKG_VERSION"), include_str!("../data/services.json").len());
    let mut cache: Cache = o.cache.as_ref().and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if cache.version != cache_version {
        cache = Cache { version: cache_version, files: HashMap::new(), packages: HashMap::new() };
    }
    let files = if o.only.is_empty() {
        walk(&root, o.tests)
    } else {
        o.only.iter().filter_map(|r| Lang::from_path(r).map(|l| (r.clone(), l))).collect()
    };
    let project = project_info(&root, &files);
    if o.threads > 0 {
        let _ = rayon::ThreadPoolBuilder::new().num_threads(o.threads).stack_size(16 << 20).build_global();
    } else {
        let _ = rayon::ThreadPoolBuilder::new().stack_size(16 << 20).build_global();
    }
    let (parsed, prefiltered, cached, large) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let new_cache: Mutex<HashMap<String, CacheEntry>> = Mutex::new(HashMap::new());
    let unknowns: Mutex<Vec<(String, Lang, analyze::UnknownCall)>> = Mutex::new(vec![]);
    let collect = |rel: &str, lang: Lang, r: &FileResult| {
        if !r.unknown.is_empty() {
            let mut u = unknowns.lock().unwrap();
            u.extend(r.unknown.iter().map(|x| (rel.to_string(), lang, x.clone())));
        }
    };
    let out = Mutex::new(std::io::BufWriter::new(std::io::stdout()));
    let emit = |r: &FileResult| {
        if r.calls.is_empty() && r.env.is_empty() {
            return;
        }
        let mut v = serde_json::to_value(r).unwrap();
        v["type"] = "file".into();
        let mut w = out.lock().unwrap();
        let _ = writeln!(w, "{}", v);
        let _ = w.flush();
    };

    files.par_iter().for_each(|(rel, lang)| {
        let full = root.join(rel);
        let Ok(meta) = std::fs::metadata(&full) else { return };
        let size = meta.len();
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        if let Some(c) = cache.files.get(rel) {
            if c.size == size && c.mtime == mtime {
                cached.fetch_add(1, Ordering::Relaxed);
                if let Some(r) = &c.result {
                    emit(r);
                    collect(rel, *lang, r);
                }
                new_cache.lock().unwrap().insert(rel.clone(), c.clone());
                return;
            }
        }
        let store = |r: Option<FileResult>| {
            new_cache.lock().unwrap().insert(rel.clone(), CacheEntry { size, mtime, result: r });
        };
        if size > MAX_BYTES {
            large.fetch_add(1, Ordering::Relaxed);
            return store(None);
        }
        let Ok(src) = std::fs::read(&full) else { return };
        let lines = src.iter().filter(|&&b| b == b'\n').count().max(1);
        if src.len() / lines > 400 {
            large.fetch_add(1, Ordering::Relaxed); // minified or generated
            return store(None);
        }
        if !no_prefilter && !filters[lang.ecosystem()].is_match(&src) {
            prefiltered.fetch_add(1, Ordering::Relaxed);
            return store(None);
        }
        parsed.fetch_add(1, Ordering::Relaxed);
        let r = PARSERS.with(|ps| {
            let mut ps = ps.borrow_mut();
            let p = ps.entry(*lang).or_insert_with(|| {
                let mut p = tree_sitter::Parser::new();
                p.set_language(&lang.grammar()).expect("grammar/runtime version mismatch");
                p
            });
            analyze::analyze(rel, *lang, &src, &cat, p, &project)
        });
        emit(&r);
        collect(rel, *lang, &r);
        store(if r.calls.is_empty() && r.env.is_empty() && r.unknown.is_empty() { None } else { Some(r) });
    });

    // ---------------------------------------------------------- dependency scan
    let t_deps = Instant::now();
    let mut pkg_cache = std::mem::take(&mut cache.packages);
    let mut dep_stats = (0usize, 0usize, 0usize); // checked, network, unchecked
    let unknowns = unknowns.into_inner().unwrap();
    if !o.no_deps && !unknowns.is_empty() {
        let env = deps::Env::discover(&root, o.python_site.clone());
        // modules that exist somewhere in the repo (imported through sys.path tricks) are not dependencies
        let repo_modules: std::collections::HashSet<String> = ignore::WalkBuilder::new(&root).standard_filters(true).build().flatten()
            .filter_map(|e| {
                let n = e.file_name().to_str()?.to_string();
                if n.ends_with(".py") { Some(n.trim_end_matches(".py").to_string()) }
                else if e.file_type()?.is_dir() { Some(n) } else { None }
            }).collect();
        // locate each package once (npm: per directory, for nested node_modules)
        let mut located: HashMap<String, Option<deps::Located>> = HashMap::new();
        let mut by_pkg: HashMap<String, Vec<(String, analyze::UnknownCall)>> = HashMap::new();
        let mut unchecked: HashMap<String, usize> = HashMap::new();
        for (rel, lang, u) in &unknowns {
            let head = match lang.ecosystem() {
                "pypi" => u.spec.split('.').next().unwrap_or("").to_string(),
                "npm" => format!("{}|{}", u.spec, Path::new(rel).parent().map(|p| p.display().to_string()).unwrap_or_default()),
                _ => u.spec.clone(),
            };
            let memo = format!("{}:{}", lang.ecosystem(), head);
            let loc = located.entry(memo.clone()).or_insert_with(|| env.locate(&root, *lang, &u.spec, rel));
            match loc {
                Some(l) if cat.is_not_egress(l.lang_eco, &l.name) => {}
                Some(l) => by_pkg.entry(l.key.clone()).or_default().push((rel.clone(), u.clone())),
                None if lang.is_js() && root.join("node_modules").join(u.spec.split('/').take(if u.spec.starts_with('@') { 2 } else { 1 })
                    .collect::<Vec<_>>().join("/")).exists() => {} // installed but the project's own workspace package
                None => {
                    let name = u.spec.split(['.', '/']).next().unwrap_or(&u.spec).to_string();
                    if !cat.is_not_egress(lang.ecosystem(), &name) && !repo_modules.contains(&name) {
                        *unchecked.entry(name).or_default() += 1;
                    }
                }
            }
        }
        let locs: HashMap<String, &deps::Located> = located.values().flatten().map(|l| (l.key.clone(), l)).collect();
        let to_scan: Vec<&&deps::Located> = by_pkg.keys().filter_map(|k| locs.get(k)).filter(|l| !pkg_cache.contains_key(&l.key)).collect();
        let fresh: Vec<(String, deps::PackageVerdict)> = to_scan.par_iter()
            .map(|l| (l.key.clone(), deps::classify(l, &cat, &filters[l.lang_eco]))).collect();
        for (k, v) in fresh {
            pkg_cache.insert(k.clone(), deps::CachedVerdict { key: k, verdict: v });
        }
        let mut calls: HashMap<String, Vec<analyze::CallSite>> = HashMap::new();
        let mut packages = vec![];
        for (key, sites) in &by_pkg {
            let (Some(l), Some(cv)) = (locs.get(key), pkg_cache.get(key)) else { continue };
            dep_stats.0 += 1;
            let v = &cv.verdict;
            packages.push(serde_json::json!({"name": l.name, "ecosystem": l.lang_eco, "network": v.network, "centric": v.centric,
                "services": v.services, "clients": v.clients, "files": v.files, "calls": sites.len()}));
            if !v.network {
                continue;
            }
            // a network-centric package: every call counts. Otherwise only calls into the classes and
            // functions that make network calls themselves (jwt.PyJWKClient yes, numpy.array no).
            let net_syms: std::collections::HashSet<&str> = v.net_symbols.iter().map(|s| s.as_str()).collect();
            let sites: Vec<&(String, analyze::UnknownCall)> = sites.iter()
                .filter(|(_, u)| v.centric || u.inner.split('.').any(|seg| net_syms.contains(seg)))
                .collect();
            if sites.is_empty() {
                continue;
            }
            dep_stats.1 += 1;
            let about = deps::explain(v);
            for (rel, u) in sites {
                let mut c = u.site.clone();
                c.service = l.name.clone();
                c.category = "SDK not in catalog".into();
                c.about = about.clone();
                c.via = "dependency scan".into();
                calls.entry(rel.clone()).or_default().push(c);
            }
        }
        dep_stats.2 = unchecked.len();
        let mut unchecked: Vec<(String, usize)> = unchecked.into_iter().collect();
        unchecked.sort_by(|a, b| b.1.cmp(&a.1));
        let msg = serde_json::json!({"type": "deps", "packages": packages, "calls": calls,
            "unchecked": unchecked.iter().map(|(n, c)| serde_json::json!({"name": n, "calls": c})).collect::<Vec<_>>()});
        let mut w = out.lock().unwrap();
        let _ = writeln!(w, "{msg}");
        let _ = w.flush();
    }
    let deps_ms = t_deps.elapsed().as_millis() as u64;

    if let Some(p) = &o.cache {
        let mut files_map = new_cache.into_inner().unwrap();
        if !o.only.is_empty() {
            // a partial scan keeps the other files' entries
            for (k, v) in cache.files {
                files_map.entry(k).or_insert(v);
            }
        }
        let c = Cache { version: cache.version, files: files_map, packages: pkg_cache };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, serde_json::to_vec(&c).unwrap());
    }
    let done = serde_json::json!({
        "type": "done", "files": files.len(), "parsed": parsed.into_inner(), "prefiltered": prefiltered.into_inner(),
        "cached": cached.into_inner(), "skipped_large": large.into_inner(), "ms": t0.elapsed().as_millis() as u64,
        "deps_checked": dep_stats.0, "deps_network": dep_stats.1, "deps_unchecked": dep_stats.2, "deps_ms": deps_ms,
    });
    let mut w = out.lock().unwrap();
    let _ = writeln!(w, "{done}");
}
