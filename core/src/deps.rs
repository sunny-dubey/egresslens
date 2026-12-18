//! Dependencies: find a package's installed (or fetched) source, read its metadata, and summarise it
//! with graph.rs, recursing into its own dependencies. Summaries are cached on disk and shared by
//! every project on the machine, keyed by the installed version.
//!
//!   Python  site-packages of .venv / venv / env / $VIRTUAL_ENV (or --python-site)
//!   npm     node_modules, nearest one up from the calling file (monorepos, nested installs)
//!   Go      vendor/, then the module cache ($GOMODCACHE, $GOPATH/pkg/mod, ~/go/pkg/mod)

use crate::extract::{self, FileFacts};
use crate::fetch::Fetcher;
use crate::graph::{self, Summary, Verdict};
use crate::lang::Lang;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Bump when seeds or the analysis change, so cached summaries are recomputed.
const ENGINE: &str = "g28";
const MAX_FILES: usize = 6000;
const MAX_BYTES: u64 = 2_000_000;
const MAX_DEPTH: usize = 12;
const SKIP_DIRS: &[&str] = &["test", "tests", "testing", "__tests__", "__mocks__", "examples", "example", "docs",
    "benchmarks", "node_modules", "fixtures", "testdata", "__pycache__", "samples", "cmd", "scripts", "bin", "tools",
    "codegen"];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Meta {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub homepage: String,
    /// dependencies only some installs have (Python extras, npm optional/peer-optional): normalised names
    #[serde(default)]
    pub optional: Vec<String>,
    /// direct dependencies, normalised names
    #[serde(default)]
    pub requires: Vec<String>,
    /// keywords and topic classifiers, lowercase
    #[serde(default)]
    pub keywords: Vec<String>,
}

/// Topic classifiers that say nothing about what a package does
const VAGUE_TOPICS: &[&str] = &["software development", "libraries", "python modules", "utilities", "internet", "other/nonlisted topic",
    "application frameworks", "build tools"];

fn keywords_of(raw: &str, topics: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for k in raw.split([',', ' ', ';']).map(|k| k.trim().to_ascii_lowercase()).filter(|k| k.len() > 1) {
        if !out.contains(&k) { out.push(k) }
    }
    for t in topics {
        // "Topic :: Database :: Front-Ends" -> "database", "database front-ends"
        for seg in t.split("::").map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty() && s != "topic") {
            if !VAGUE_TOPICS.contains(&seg.as_str()) && !out.contains(&seg) { out.push(seg) }
        }
    }
    out
}

/// A Go package's description: its package doc comment ("Package sqs provides the API client…"), else the README's first line
pub fn go_doc(dir: &Path) -> String {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "go").unwrap_or(false) && !p.to_string_lossy().ends_with("_test.go")).collect()).unwrap_or_default();
    // doc.go first, then by name: directory listing order differs between filesystems
    files.sort_by_key(|p| (p.file_name().map(|n| n != "doc.go").unwrap_or(true), p.clone()));
    for f in files.iter().take(400) {
        let Ok(t) = std::fs::read_to_string(f) else { continue };
        // the comment right above `package x`: a run of // lines or a /* */ block
        let Some(at) = t.find("\npackage ").map(|i| i + 1).or_else(|| t.starts_with("package ").then_some(0)) else { continue };
        let before = t[..at].trim_end();
        let text = if let Some(body) = before.strip_suffix("*/") {
            body.rfind("/*").map(|i| body[i + 2..].split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
        } else {
            let mut lines: Vec<&str> = before.lines().rev().map(str::trim).take_while(|l| l.starts_with("//")).collect();
            lines.reverse();
            lines.iter().map(|l| l.trim_start_matches('/').trim()).filter(|l| !l.starts_with('+') && !l.starts_with("go:"))
                .collect::<Vec<_>>().join(" ")
        };
        if text.starts_with("Package ") {
            let first = text.split(". ").next().unwrap_or(&text).trim_end_matches('.');
            return first.replace("][]", "]").replace(['[', ']'], "").chars().take(160).collect();
        }
    }
    if let Ok(t) = std::fs::read_to_string(dir.join("README.md")) {
        // the first prose line of the first paragraph after the title, outside code blocks
        let mut fenced = false;
        let mut titled = false;
        let mut found = None;
        // a descriptive title ("Redis client for Go") is the best summary there is
        if let Some(title) = t.lines().map(str::trim).find_map(|l| l.strip_prefix("# ")) {
            if title.split_whitespace().count() >= 3 && !title.contains('[') && !title.contains('<') {
                return title.trim().chars().take(160).collect();
            }
        }
        for l in t.lines().map(str::trim) {
            if l.starts_with("```") { fenced = !fenced; continue }
            if fenced { continue }
            if l.starts_with('#') { if titled && found.is_none() { continue } titled = true; continue }
            if titled && l.len() > 20 && l.chars().next().map(|c| c.is_alphabetic()).unwrap_or(false) && !l.contains("](") && !l.contains("<") {
                found = Some(l);
                break;
            }
        }
        if let Some(l) = found {
            return l.split(". ").next().unwrap_or(l).trim_end_matches('.').replace("][]", "]").replace(['[', ']'], "").chars().take(160).collect();
        }
    }
    String::new()
}

fn go_requires_of(module_dir: &Path) -> Vec<String> {
    let t = std::fs::read_to_string(module_dir.join("go.mod")).unwrap_or_default();
    let mut out = vec![];
    let mut in_block = false;
    for l in t.lines().map(str::trim) {
        if l.starts_with("require (") { in_block = true; continue }
        if in_block && l == ")" { in_block = false; continue }
        let body = if in_block { Some(l) } else { l.strip_prefix("require ") };
        if let Some(b) = body {
            if b.contains("// indirect") { continue }
            if let Some(m) = b.split_whitespace().next() { out.push(m.to_string()) }
        }
    }
    out
}

/// A path without Windows' verbatim prefix (\\?\C:\...). `canonicalize` returns verbatim paths on Windows, and
/// in those `/` is not a separator, so joining a module path such as `github.com/lib/pq@v1.10.9` names nothing.
pub fn plain(p: PathBuf) -> PathBuf {
    let stripped = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|r| r.as_bytes().get(1) == Some(&b':')).map(PathBuf::from);
    stripped.unwrap_or(p)
}

/// `base` joined with a `/`-separated relative path one segment at a time, so it is right on every platform.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').filter(|s| !s.is_empty()).fold(base.to_path_buf(), |d, s| d.join(s))
}

/// pydantic_core, Pydantic-Core and pydantic.core all name one distribution
pub fn norm_dist(n: &str) -> String {
    n.to_ascii_lowercase().replace(['_', '.'], "-")
}

#[derive(Clone, Debug)]
pub struct Located {
    pub ecosystem: &'static str,
    /// what the user sees: "stripe", "@aws-sdk/client-s3", "github.com/stripe/stripe-go/v76"
    pub name: String,
    pub dir: PathBuf,
    /// import prefixes that are the package itself
    pub own: Vec<String>,
    /// changes when the installed version changes
    pub stamp: String,
    pub meta: Meta,
}

pub struct Env {
    root: PathBuf,
    py_site: Vec<PathBuf>,
    py_dists: HashMap<String, PathBuf>, // top-level import name -> *.dist-info
    /// dotted module prefix ("google", "google.genai") -> every distribution with files under it, from RECORD.
    /// A prefix one distribution owns alone is a package; one shared by several is a namespace (google, azure).
    py_owner: HashMap<String, Vec<PathBuf>>,
    go_cache: Option<PathBuf>,
    go_requires: HashMap<String, String>, // module -> version
}

fn mtime(p: &Path) -> u128 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0)
}

fn header(meta: &str, key: &str) -> String {
    meta.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim().to_string()).unwrap_or_default()
}

pub fn py_meta(dist_info: &Path) -> Meta {
    let m = std::fs::read_to_string(dist_info.join("METADATA")).or_else(|_| std::fs::read_to_string(dist_info.join("PKG-INFO"))).unwrap_or_default();
    let homepage = {
        let h = header(&m, "Home-page:");
        if !h.is_empty() { h } else {
            m.lines().filter_map(|l| l.strip_prefix("Project-URL:")).find(|l| l.to_ascii_lowercase().contains("home"))
                .and_then(|l| l.split(',').nth(1)).map(|s| s.trim().to_string()).unwrap_or_default()
        }
    };
    // Requires-Dist: email-validator>=2.0.0; extra == "email"  -> needed only with pydantic[email]
    let (mut required, mut optional) = (vec![], vec![]);
    for l in m.lines().filter_map(|l| l.strip_prefix("Requires-Dist:")) {
        let name: String = l.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
        if l.contains("extra ==") || l.contains("extra==") { optional.push(norm_dist(&name)) } else { required.push(norm_dist(&name)) }
    }
    optional.retain(|o| !required.contains(o));
    let topics: Vec<&str> = m.lines().filter_map(|l| l.strip_prefix("Classifier: Topic ::")).collect();
    let keywords = keywords_of(&header(&m, "Keywords:"), &topics);
    Meta { name: header(&m, "Name:"), version: header(&m, "Version:"), summary: header(&m, "Summary:"), homepage, optional, requires: required, keywords }
}

pub fn npm_meta(pkg_json: &Path) -> Meta {
    let v: serde_json::Value = std::fs::read(pkg_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut optional: Vec<String> = v["optionalDependencies"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    if let Some(o) = v["peerDependenciesMeta"].as_object() {
        optional.extend(o.iter().filter(|(_, x)| x["optional"].as_bool() == Some(true)).map(|(k, _)| k.clone()));
    }
    let requires: Vec<String> = v["dependencies"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let kw: Vec<String> = v["keywords"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.to_ascii_lowercase()).collect()).unwrap_or_default();
    Meta { name: s("name"), version: s("version"), summary: s("description"), homepage: s("homepage"), optional, requires, keywords: kw }
}

/// github.com/stripe/stripe-go/v76 -> stripe/stripe-go; google.golang.org/grpc -> grpc
pub fn go_short(module: &str) -> String {
    let segs: Vec<&str> = module.split('/').filter(|s| !(s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit()))).collect();
    if segs.len() > 1 && segs[0].contains('.') { segs[1..].join("/") } else { segs.join("/") }
}

pub fn go_located(module: &str, dir: &Path, version: &str) -> Located {
    let segs: Vec<&str> = module.split('/').filter(|s| !(s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|c| c.is_ascii_digit()))).collect();
    let short = go_short(module);
    let homepage = if module.starts_with("github.com/") { format!("https://{}", segs.iter().take(3).cloned().collect::<Vec<_>>().join("/")) } else { String::new() };
    Located { ecosystem: "go", name: short.clone(), dir: dir.to_path_buf(), own: vec![module.to_string()],
        stamp: version.to_string(), meta: Meta { name: short, version: version.to_string(), summary: go_doc(dir), homepage, optional: vec![],
            requires: go_requires_of(dir), keywords: vec![] } }
}

impl Env {
    /// The site-packages folders Python packages are read from, in the order they were found.
    pub fn python_sites(&self) -> &[PathBuf] {
        &self.py_site
    }

    /// The installed package an import belongs to: the shortest module prefix exactly one distribution owns.
    /// `google.genai.types` -> ("google.genai", google_genai…dist-info); `httpx._client` -> ("httpx", …).
    pub fn py_unit(&self, spec: &str) -> Option<(String, PathBuf)> {
        let segs: Vec<&str> = spec.split('.').collect();
        for k in 1..=segs.len().min(3) {
            let pre = segs[..k].join(".");
            match self.py_owner.get(&pre) {
                Some(v) if v.len() == 1 => return Some((pre, v[0].clone())),
                Some(_) => continue, // a namespace several distributions share
                None => return None,
            }
        }
        None
    }

    pub fn discover(root: &Path, extra_python: Option<PathBuf>) -> Env {
        let mut venvs: Vec<PathBuf> = [".venv", "venv", "env", ".env"].iter().map(|d| root.join(d)).collect();
        if let Ok(v) = std::env::var("VIRTUAL_ENV") {
            venvs.push(plain(PathBuf::from(v)));
        }
        let mut py_site = vec![];
        if let Some(p) = extra_python {
            py_site.push(p);
        }
        for v in venvs {
            for lib in ["lib", "lib64", "Lib"] {
                if let Ok(rd) = std::fs::read_dir(v.join(lib)) {
                    for e in rd.flatten() {
                        let sp = e.path().join("site-packages");
                        if sp.is_dir() {
                            py_site.push(sp);
                        }
                    }
                }
                if v.join(lib).join("site-packages").is_dir() {
                    py_site.push(v.join(lib).join("site-packages"));
                }
            }
        }
        // one folder reached two ways (.venv and $VIRTUAL_ENV, lib64 -> lib) is one folder
        let mut seen_site = HashSet::new();
        py_site.retain(|p| seen_site.insert(p.canonicalize().unwrap_or_else(|_| p.clone())));
        let mut py_dists = HashMap::new();
        let mut py_owner: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for site in &py_site {
            let Ok(rd) = std::fs::read_dir(site) else { continue };
            // in name order: which distribution wins must never depend on directory listing order
            let mut dists: Vec<PathBuf> = rd.flatten().map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "dist-info" || x == "egg-info").unwrap_or(false)).collect();
            dists.sort();
            for p in dists {
                let record = std::fs::read_to_string(p.join("RECORD")).unwrap_or_default();
                let mut prefixes: HashSet<String> = HashSet::new();
                for path in record.lines().filter_map(|l| l.split(',').next()) {
                    if !path.ends_with(".py") || path.starts_with("..") || path.contains(".dist-info/") {
                        continue;
                    }
                    let mods: Vec<&str> = path.trim_end_matches(".py").split('/').collect();
                    for k in 1..=mods.len().min(3) {
                        prefixes.insert(mods[..k].join("."));
                    }
                }
                for pre in &prefixes {
                    let owners = py_owner.entry(pre.clone()).or_default();
                    if !owners.contains(&p) {
                        owners.push(p.clone());
                    }
                }
                let tops: Vec<String> = std::fs::read_to_string(p.join("top_level.txt")).map(|t| t.lines().map(|s| s.trim().to_string()).collect())
                    .unwrap_or_else(|_| { let mut v: Vec<String> = prefixes.iter().filter(|x| !x.contains('.')).cloned().collect(); v.sort(); v });
                for t in tops {
                    py_dists.entry(t).or_insert_with(|| p.clone());
                }
            }
        }
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).map(PathBuf::from).ok();
        let go_cache = std::env::var("GOMODCACHE").ok().map(PathBuf::from)
            .or_else(|| std::env::var("GOPATH").ok().map(|g| PathBuf::from(g).join("pkg").join("mod")))
            .or_else(|| home.map(|h| h.join("go").join("pkg").join("mod")))
            .map(plain)
            .filter(|p| p.is_dir());
        // every go.mod in the repo (multi-module repos): a module required at several versions gets the highest, as a
        // Go build does, so the answer never depends on the order the folders are listed in
        let mut go_requires: HashMap<String, String> = HashMap::new();
        for e in ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(4)).sort_by_file_name(|a, b| a.cmp(b)).build().flatten() {
            if e.file_name() == "go.mod" {
                if let Ok(t) = std::fs::read_to_string(e.path()) {
                    for (m, v) in go_mod_requires(&t) {
                        match go_requires.get(&m) {
                            Some(old) if go_version_cmp(old, &v) != std::cmp::Ordering::Less => {}
                            _ => { go_requires.insert(m, v); }
                        }
                    }
                }
            }
        }
        Env { root: root.to_path_buf(), py_site, py_dists, py_owner, go_cache, go_requires }
    }

    /// Where is this import's package installed? `from`: the importing file's directory (npm resolution).
    pub fn locate(&self, lang: Lang, spec: &str, from: &Path) -> Option<Located> {
        let pkg = graph::package_of(lang, spec);
        match lang.ecosystem() {
            "pypi" => {
                let unit = self.py_unit(spec);
                let pkg = unit.as_ref().map(|(u, _)| u.clone()).unwrap_or(pkg);
                let segs: Vec<&str> = pkg.split('.').collect();
                for site in &self.py_site {
                    let dir = segs.iter().fold(site.clone(), |d, s| d.join(s));
                    let dir = if dir.is_dir() { dir } else if dir.with_extension("py").is_file() { dir.with_extension("py") } else { continue };
                    let dist = unit.as_ref().map(|(_, d)| d).or_else(|| self.py_dists.get(segs[0]));
                    let meta = dist.map(|d| py_meta(d)).unwrap_or_else(|| Meta { name: pkg.clone(), ..Default::default() });
                    let stamp = format!("{}:{}", meta.version, dist.map(|d| mtime(d)).unwrap_or_else(|| mtime(&dir)));
                    let name = if meta.name.is_empty() { pkg.clone() } else { meta.name.clone() };
                    return Some(Located { ecosystem: "pypi", name, dir, own: vec![pkg.clone()], stamp, meta });
                }
                None
            }
            "npm" => {
                let mut d = Some(from.to_path_buf());
                while let Some(dir) = d {
                    let cand = join_rel(&dir.join("node_modules"), &pkg);
                    if cand.join("package.json").is_file() {
                        let meta = npm_meta(&cand.join("package.json"));
                        let stamp = format!("{}:{}", meta.version, mtime(&cand.join("package.json")));
                        return Some(Located { ecosystem: "npm", name: pkg.clone(), dir: cand, own: vec![pkg.clone()], stamp, meta });
                    }
                    d = dir.parent().map(|p| p.to_path_buf());
                }
                None
            }
            "go" => {
                let vendored = join_rel(&self.root.join("vendor"), spec);
                if vendored.is_dir() {
                    return Some(go_located(spec, &vendored, "vendor"));
                }
                let cache = self.go_cache.as_ref()?;
                let (m, v) = self.go_requires.iter().filter(|(m, _)| spec == m.as_str() || spec.starts_with(&format!("{m}/")))
                    .max_by_key(|(m, _)| m.len()).map(|(m, v)| (m.clone(), v.clone()))
                    .or_else(|| latest_in_cache(cache, spec))?;
                let dir = join_rel(cache, &format!("{}@{v}", go_escape(&m)));
                dir.is_dir().then(|| go_located(&m, &dir, &v))
            }
            _ => None,
        }
    }
}

/// The module cache escapes capitals: github.com/Azure -> github.com/!azure
/// The `require` lines of a go.mod, as (module, version); `replace`, `exclude` and `retract` lines are not requirements.
pub fn go_mod_requires(text: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut block = "";
    for line in text.lines() {
        let l = line.split("//").next().unwrap_or("").trim();
        if block.is_empty() {
            let Some((kw, rest)) = l.split_once(char::is_whitespace) else { continue };
            let rest = rest.trim();
            if rest == "(" {
                block = match kw { "require" => "require", _ => "other" };
                continue;
            }
            if kw != "require" {
                continue;
            }
            let mut it = rest.split_whitespace();
            if let (Some(m), Some(v)) = (it.next(), it.next()) {
                out.push((m.to_string(), v.to_string()));
            }
        } else if l == ")" {
            block = "";
        } else if block == "require" {
            let mut it = l.split_whitespace();
            if let (Some(m), Some(v)) = (it.next(), it.next()) {
                out.push((m.to_string(), v.to_string()));
            }
        }
    }
    out.retain(|(m, v)| v.starts_with('v') && m.contains('.') && m.contains('/'));
    out
}

/// Go module versions in version order: v1.10.0 is after v1.9.0, and a pre-release before its release.
pub fn go_version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(v: &str) -> (Vec<u64>, Option<&str>) {
        let v = v.trim_start_matches('v');
        let v = v.split('+').next().unwrap_or(v); // +incompatible
        let (core, pre) = match v.split_once('-') { Some((c, p)) => (c, Some(p)), None => (v, None) };
        (core.split('.').map(|n| n.parse().unwrap_or(0)).collect(), pre)
    }
    let (ca, pa) = parts(a);
    let (cb, pb) = parts(b);
    ca.cmp(&cb).then_with(|| match (pa, pb) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => x.cmp(y),
    })
}

pub fn go_escape(m: &str) -> String {
    m.chars().map(|c| if c.is_ascii_uppercase() { format!("!{}", c.to_ascii_lowercase()) } else { c.to_string() }).collect()
}

/// A module's newest cached version, for a dependency's own dependencies (not in the project's go.mod).
fn latest_in_cache(cache: &Path, spec: &str) -> Option<(String, String)> {
    let segs: Vec<&str> = spec.split('/').collect();
    for k in (2..=segs.len()).rev() {
        let m = segs[..k].join("/");
        let esc = go_escape(&m);
        let Some((parent, base)) = esc.rsplit_once('/') else { continue };
        let Ok(rd) = std::fs::read_dir(join_rel(cache, parent)) else { continue };
        let mut versions: Vec<String> = rd.flatten().filter_map(|e| e.file_name().to_str()
            .and_then(|n| n.strip_prefix(&format!("{base}@")).map(|v| v.to_string()))).collect();
        versions.sort_by(|a, b| go_version_cmp(a, b).then_with(|| a.cmp(b)));
        if let Some(v) = versions.pop() {
            return Some((m, v));
        }
    }
    None
}

pub fn cache_root() -> Option<PathBuf> {
    let base = std::env::var("EGRESSLENS_CACHE").ok().map(PathBuf::from)
        .or_else(|| std::env::var("XDG_CACHE_HOME").ok().map(PathBuf::from))
        .or_else(|| std::env::var("HOME").ok().map(|h| {
            if cfg!(target_os = "macos") { PathBuf::from(h).join("Library/Caches") } else { PathBuf::from(h).join(".cache") }
        }))
        .or_else(|| std::env::var("LOCALAPPDATA").ok().map(PathBuf::from))?;
    Some(base.join("egresslens"))
}

#[derive(Serialize, Deserialize)]
struct Cached {
    key: String,
    summary: Summary,
}

pub struct Resolver {
    pub env: Env,
    pub fetcher: Option<Fetcher>,
    cache: Option<PathBuf>,
    /// save new summaries to the machine-wide cache. Off for a preview pass that can't download packages yet: its
    /// summaries may lack a dependency that the download would find, and must not stand in for the full answer later.
    pub save_summaries: bool,
    summaries: HashMap<String, Option<(Located, Arc<Summary>)>>,
    located: HashMap<(String, PathBuf), Option<Located>>,
    in_progress: HashSet<String>,
    depth: usize,
    /// packages summarised in this run (not from cache)
    pub scanned: usize,
}

impl Resolver {
    pub fn new(env: Env, fetcher: Option<Fetcher>) -> Resolver {
        Resolver { env, fetcher, cache: cache_root().map(|c| c.join("summaries")), save_summaries: true, summaries: HashMap::new(),
            located: HashMap::new(), in_progress: HashSet::new(), depth: 0, scanned: 0 }
    }

    pub fn locate(&mut self, lang: Lang, spec: &str, from: &Path) -> Option<Located> {
        let pkg = if lang.ecosystem() == "pypi" { self.env.py_unit(spec).map(|(u, _)| u) } else { None }
            .unwrap_or_else(|| graph::package_of(lang, spec));
        let key_dir = if lang.ecosystem() == "npm" { from.to_path_buf() } else { PathBuf::new() };
        let k = (format!("{}:{}", lang.ecosystem(), pkg), key_dir);
        if let Some(v) = self.located.get(&k) {
            return v.clone();
        }
        let mut loc = self.env.locate(lang, spec, from);
        if loc.is_none() {
            if let Some(f) = &self.fetcher {
                loc = f.fetch(lang, &pkg);
            }
        }
        self.located.insert(k, loc.clone());
        loc
    }

    /// Downloads refused so far because of the limit on dependencies.
    fn refused(&self) -> usize {
        self.fetcher.as_ref().map(|f| f.refused.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0)
    }

    /// A monorepo workspace package links back into the project: that's the project's own code.
    pub fn is_workspace(&self, loc: &Located) -> bool {
        match (loc.dir.canonicalize(), self.env.root.canonicalize()) {
            (Ok(real), Ok(root)) => real.starts_with(&root)
                && !real.components().any(|c| c.as_os_str() == "node_modules" || c.as_os_str() == "site-packages" || c.as_os_str() == "vendor"),
            _ => false,
        }
    }

    /// Package and summary for an import, computing (and caching) it on first use.
    pub fn summary(&mut self, lang: Lang, spec: &str, from: &Path) -> Option<(Located, Arc<Summary>)> {
        let mut loc = self.locate(lang, spec, from)?;
        if self.is_workspace(&loc) {
            return None;
        }
        // Go: the unit is the package (one directory), not the module: grpc/status isn't grpc's transport
        if loc.ecosystem == "go" {
            let module = loc.own.first().cloned().unwrap_or_default();
            let rel = spec.strip_prefix(module.as_str()).unwrap_or("").trim_start_matches('/');
            if !rel.is_empty() {
                loc.dir = join_rel(&loc.dir, rel);
                let doc = go_doc(&loc.dir);
                if !doc.is_empty() { loc.meta.summary = doc }
            }
            loc.own = vec![spec.to_string()];
            if !loc.dir.is_dir() {
                return None;
            }
        }
        let key = format!("{ENGINE}|{}|{}|{}", loc.ecosystem, loc.dir.display(), loc.stamp);
        if let Some(s) = self.summaries.get(&key) {
            return s.clone();
        }
        if self.in_progress.contains(&key) || self.depth >= MAX_DEPTH {
            return None; // a dependency cycle or a very deep chain: no verdict from this path
        }
        let disk = self.cache.as_ref().map(|c| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut h);
            c.join(format!("{:016x}.json", h.finish()))
        });
        if let Some(p) = &disk {
            if let Some(c) = std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Cached>(&b).ok()).filter(|c| c.key == key) {
                let v = Some((loc.clone(), Arc::new(c.summary)));
                self.summaries.insert(key, v.clone());
                return v;
            }
        }
        self.in_progress.insert(key.clone());
        let refused_before = self.refused();
        self.depth += 1;
        let facts = parse_package(&loc);
        self.scanned += 1;
        let own = loc.own.clone();
        let go = loc.ecosystem == "go";
        let is_own = move |spec: &str| if go { own.iter().any(|o| spec == o) } else {
            spec.starts_with('.') || spec.starts_with('/')
                || own.iter().any(|o| spec == o || spec.starts_with(&format!("{o}.")) || spec.starts_with(&format!("{o}/")))
        };
        let dir = loc.dir.clone();
        let lang_of = |f: &FileFacts| Lang::from_path(&f.path).unwrap_or(Lang::Python);
        let optional: Vec<String> = loc.meta.optional.clone();
        // Python: the package's own compiled modules that use the OS network functions (grpc's cygrpc)
        let prefix = if loc.ecosystem == "pypi" && loc.dir.is_dir() {
            self.env.py_site.iter().find_map(|s| loc.dir.strip_prefix(s).ok())
                .map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("."))
        } else { None };
        let natives = if prefix.is_some() { native_net_modules(&loc.dir) } else { vec![] };
        let native = |f: &FileFacts, c: &extract::Call| -> Option<String> {
            let (Some(prefix), false) = (&prefix, natives.is_empty()) else { return None };
            native_call(prefix, &natives, f, c)
        };
        let summary = graph::summarise(&lang_of, &facts, &is_own, &native, &mut |l, s, p| {
            // a call into an optional extra (pydantic -> email_validator) isn't what the package does for everyone
            if !optional.is_empty() {
                if let Some(dep) = self.locate(l, s, &dir) {
                    let n = if l == Lang::Python { norm_dist(&dep.name) } else { dep.name.clone() };
                    if optional.contains(&n) {
                        return Verdict::NotNet;
                    }
                }
            }
            self.verdict(l, s, p, &dir)
        });
        self.depth -= 1;
        self.in_progress.remove(&key);
        // a dependency that wasn't downloaded because of the limit makes this summary incomplete: keep it for this
        // scan only, so a later scan (with more packages downloaded) computes it again
        let complete = self.refused() == refused_before;
        if let Some(p) = disk.as_ref().filter(|_| self.save_summaries && complete) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(p, serde_json::to_vec(&Cached { key: key.clone(), summary: summary.clone() }).unwrap_or_default());
        }
        let v = Some((loc, Arc::new(summary)));
        self.summaries.insert(key, v.clone());
        v
    }

    /// Does calling `path` in the package `spec` reach the network?
    pub fn verdict(&mut self, lang: Lang, spec: &str, path: &str, from: &Path) -> Verdict {
        self.verdict_depth(lang, spec, path, from, 0)
    }

    /// `from google import genai; genai.Client()`: the import is the shared `google` namespace, so the
    /// package is named by the path: ("google.genai", "Client"). Unchanged when the import is already a package.
    pub fn split_namespace(&self, lang: Lang, spec: &str, path: &str) -> (String, String) {
        if lang.ecosystem() != "pypi" || path.is_empty() || self.env.py_unit(spec).is_some() {
            return (spec.to_string(), path.to_string());
        }
        let segs: Vec<&str> = path.split('.').collect();
        for k in 1..=segs.len().min(2) {
            let cand = format!("{spec}.{}", segs[..k].join("."));
            if self.env.py_unit(&cand).is_some() {
                return (cand, segs[k..].join("."));
            }
        }
        (spec.to_string(), path.to_string())
    }

    fn verdict_depth(&mut self, lang: Lang, spec: &str, path: &str, from: &Path, hops: usize) -> Verdict {
        let (spec, path) = self.split_namespace(lang, spec, path);
        let (spec, path) = (spec.as_str(), path.as_str());
        match self.summary(lang, spec, from) {
            Some((loc, s)) => match graph::query(&s, path) {
                Some(v) => v,
                None if hops < 4 => {
                    // re-exported from another package (fastapi.Request is starlette's): ask that one
                    let segs: Vec<&str> = path.split('.').collect();
                    let key = if s.reexports.contains_key(segs[0]) { segs[0] } else { segs[segs.len() - 1] };
                    let (rspec, member) = s.reexports[key].clone();
                    let rest = if key == segs[0] { segs[1..].join(".") } else { String::new() };
                    let rpath = [member.as_str(), rest.as_str()].iter().filter(|x| !x.is_empty() && **x != "default").cloned().collect::<Vec<_>>().join(".");
                    self.verdict_depth(lang, &rspec, &rpath, &loc.dir, hops + 1)
                }
                None => Verdict::NotNet,
            },
            None => match self.locate(lang, spec, from) {
                Some(_) => Verdict::NotNet, // workspace package, cycle or depth limit
                None => Verdict::Unchecked,
            },
        }
    }
}

/// Does a compiled file use the operating system's network functions? Its symbol table names them: as imports
/// from the C library (`connect`, `getaddrinfo`; `_connect` on macOS) or, statically linked, as definitions.
/// Both are needed: libraries that only resolve names, or only connect local sockets, aren't clients.
pub fn links_network(bin: &[u8]) -> bool {
    let has = |name: &[u8]| {
        let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b == b'.';
        let mut from = 0;
        while let Some(i) = bin[from..].windows(name.len() + 1).position(|w| &w[..name.len()] == name && w[name.len()] == 0) {
            let at = from + i;
            // a whole symbol: nothing before it but a separator, or the single underscore of a C name on macOS
            let before = if at == 0 { 0 } else { bin[at - 1] };
            let ok = !ident(before) || (before == b'_' && (at < 2 || !ident(bin[at - 2])));
            if ok {
                return true;
            }
            from = at + 1;
        }
        false
    };
    has(b"connect") && has(b"getaddrinfo")
}

/// A Python package's own compiled modules (not the libraries bundled next to them in .dylibs / *.libs) that
/// use the network, as module paths inside the package: "_cython.cygrpc" for grpc/_cython/cygrpc.cpython-312-darwin.so
fn native_net_modules(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    let walker = ignore::WalkBuilder::new(dir).standard_filters(false).hidden(true).max_depth(Some(4))
        .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false)
            && e.file_name().to_str().map(|n| n.ends_with(".libs") || SKIP_DIRS.contains(&n)).unwrap_or(false)))
        .build();
    for e in walker.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.ends_with(".so") || name.ends_with(".pyd")) || !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        if std::fs::metadata(e.path()).map(|m| m.len() > 256 << 20).unwrap_or(true) {
            continue;
        }
        let Ok(bin) = std::fs::read(e.path()) else { continue };
        if !links_network(&bin) {
            continue;
        }
        let Ok(rel) = e.path().strip_prefix(dir) else { continue };
        let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        if let Some(last) = parts.pop() {
            parts.push(last.split('.').next().unwrap_or(&last).to_string()); // cygrpc.cpython-312-darwin.so -> cygrpc
        }
        out.push(parts.join("."));
    }
    out.sort();
    out.dedup();
    out
}

/// The compiled module a call in a package file goes into, if it's one of `natives`: `cygrpc.Channel(..)` after
/// `from grpc._cython import cygrpc`, or `from ._cython import cygrpc` in grpc/_channel.py.
fn native_call(prefix: &str, natives: &[String], f: &FileFacts, c: &extract::Call) -> Option<String> {
    let spec = c.spec.as_ref()?;
    let rel = if spec.starts_with('.') {
        let dots = spec.chars().take_while(|&ch| ch == '.').count();
        let mut parts: Vec<&str> = f.path.split('/').collect();
        parts.pop(); // the file itself: its package is the directory
        for _ in 1..dots {
            parts.pop()?;
        }
        parts.extend(spec[dots..].split('.').filter(|x| !x.is_empty()));
        parts.join(".")
    } else if spec == prefix {
        String::new()
    } else {
        spec.strip_prefix(&format!("{prefix}."))?.to_string()
    };
    let full = [rel.as_str(), c.path.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(".");
    natives.iter().find(|m| full == **m || full.starts_with(&format!("{m}."))).map(|m| format!("{prefix}.{m}"))
}

fn parse_package(loc: &Located) -> Vec<FileFacts> {
    let mut files = vec![];
    if loc.dir.is_file() {
        files.push(loc.dir.clone());
    } else {
        let walker = ignore::WalkBuilder::new(&loc.dir).standard_filters(false).hidden(true)
            .max_depth(if loc.ecosystem == "go" { Some(1) } else { None })
            .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && SKIP_DIRS.contains(&e.file_name().to_str().unwrap_or(""))))
            .build();
        for e in walker.flatten() {
            if files.len() >= MAX_FILES {
                break;
            }
            let name = e.file_name().to_str().unwrap_or("");
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) || name.starts_with("test_") || name.contains("testclient")
                || name == "conftest.py" || name.ends_with("_test.go") || name.contains(".test.") || name.contains(".spec.")
                || name.ends_with("_gen.go") || name == "gen.go" {
                continue;
            }
            if Lang::from_path(name).map(|l| l.ecosystem() == loc.ecosystem).unwrap_or(false) {
                files.push(e.path().to_path_buf());
            }
        }
    }
    let base = if loc.dir.is_file() { loc.dir.parent().unwrap_or(&loc.dir).to_path_buf() } else { loc.dir.clone() };
    files.par_iter().filter_map(|p| {
        if std::fs::metadata(p).map(|m| m.len() > MAX_BYTES).unwrap_or(true) {
            return None;
        }
        let src = std::fs::read(p).ok()?;
        let head = &src[..src.len().min(600)];
        if head.windows(15).any(|w| w == b"go:build ignore") {
            return None; // Go code generators run at build time, not in the library
        }
        let rel = p.strip_prefix(&base).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let lang = Lang::from_path(&rel)?;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang.grammar()).ok()?;
        Some(extract::extract(&rel, lang, &src, &mut parser))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::links_network;

    #[test]
    fn network_symbols_in_compiled_code() {
        assert!(links_network(b"\0_connect\0_getaddrinfo\0"), "macOS imports");
        assert!(links_network(b"\x7fELF\0connect\0getaddrinfo\0"), "ELF dynamic symbols");
        assert!(!links_network(b"\0connect\0"), "connect alone: local sockets");
        assert!(!links_network(b"\0getaddrinfo\0"), "resolving alone isn't connecting");
        assert!(!links_network(b"\0disconnect\0PQconnect\0getaddrinfo_a_\0"), "other symbols that contain the names");
        assert!(!links_network(b"\0__connect\0getaddrinfo failed\0"), "a different symbol, and a message");
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn verbatim_drive_paths_lose_their_prefix() {
        assert_eq!(plain(PathBuf::from(r"\\?\C:\work\repo")), PathBuf::from(r"C:\work\repo"));
        assert_eq!(plain(PathBuf::from(r"\\?\UNC\host\share")), PathBuf::from(r"\\?\UNC\host\share"));
        assert_eq!(plain(PathBuf::from("/home/me/repo")), PathBuf::from("/home/me/repo"));
    }

    #[test]
    fn go_versions_in_version_order() {
        use std::cmp::Ordering::*;
        assert_eq!(go_version_cmp("v1.10.0", "v1.9.0"), Greater);
        assert_eq!(go_version_cmp("v1.2.0-rc.1", "v1.2.0"), Less);
        assert_eq!(go_version_cmp("v2.0.0+incompatible", "v1.9.9"), Greater);
        assert_eq!(go_version_cmp("v0.0.0-20240101000000-abc", "v0.0.0-20231231000000-def"), Greater);
        assert_eq!(go_version_cmp("v1.2.3", "v1.2.3"), Equal);
    }

    #[test]
    fn go_mod_requires_skips_replace_and_exclude() {
        let gomod = "module example.com/app\n\ngo 1.22\n\nrequire github.com/a/one v1.2.0 // indirect\n\nrequire (\n\tgithub.com/b/two v0.3.1\n\tgolang.org/x/net v0.20.0 // indirect\n)\n\nreplace (\n\tgithub.com/c/three v1.0.0 => ../three\n)\n\nexclude github.com/d/four v1.0.0\nreplace github.com/e/five v1.0.0 => github.com/e/six v1.1.0\n";
        let got = go_mod_requires(gomod);
        assert_eq!(got, vec![("github.com/a/one".into(), "v1.2.0".into()), ("github.com/b/two".into(), "v0.3.1".into()),
            ("golang.org/x/net".into(), "v0.20.0".into())]);
    }

    #[test]
    fn module_paths_join_by_segment() {
        assert_eq!(join_rel(Path::new("base"), "github.com/lib/pq@v1.10.9"), Path::new("base").join("github.com").join("lib").join("pq@v1.10.9"));
    }
}
