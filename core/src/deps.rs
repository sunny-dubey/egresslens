//! Dependency scan: for third-party packages the catalog doesn't know, read the package's own
//! installed source and decide whether it makes network calls. This is what makes detection work
//! for any SDK, not just the ones listed in services.json.
//!
//!   Python  site-packages of .venv / venv / env / $VIRTUAL_ENV (or --python-site)
//!   npm     node_modules, nearest one up from the calling file (monorepos), then the root
//!   Go      the module cache ($GOMODCACHE, $GOPATH/pkg/mod, ~/go/pkg/mod), version from go.mod
//!
//! A package counts as network-capable if its non-test source has at least one outbound call
//! (HTTP/gRPC/socket client or a known service SDK). Inbound web frameworks are excluded via the
//! catalog's `not_egress` list.

use crate::analyze::{self, Project};
use crate::catalog::Catalog;
use crate::lang::Lang;
use aho_corasick::AhoCorasick;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 4000;
const MAX_BYTES: u64 = 2_000_000;
const SKIP_DIRS: &[&str] = &["test", "tests", "testing", "__tests__", "__mocks__", "examples", "example", "docs",
    "benchmarks", "node_modules", "fixtures", "testdata", "__pycache__", "samples",
    // build-time code generators and command-line tools shipped inside libraries
    "cmd", "gen", "internal/gen", "scripts", "bin", "tools", "codegen"];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PackageVerdict {
    /// some of the package's own code makes network calls
    pub network: bool,
    /// the package exists to talk to a network service: it declares an HTTP/gRPC client as a runtime
    /// dependency, or most of its code makes network calls. Every call into it counts.
    #[serde(default)]
    pub centric: bool,
    /// otherwise only calls into these top-level classes/functions count (the ones that make network
    /// calls themselves): {"PyJWKClient", "DataSource"}
    #[serde(default)]
    pub net_symbols: Vec<String>,
    /// known services the package's own code reaches ("OpenAI")
    pub services: Vec<String>,
    /// generic clients it uses ("httpx", "net/http")
    pub clients: Vec<String>,
    pub files: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CachedVerdict {
    pub key: String,
    pub verdict: PackageVerdict,
}

pub struct Env {
    py_site: Vec<PathBuf>,
    /// import name -> runtime requirements from its *.dist-info/METADATA
    py_requires: HashMap<String, Vec<String>>,
    go_cache: Option<PathBuf>,
    go_requires: Vec<(String, String)>, // module, version
}

/// Runtime dependencies that mean "this package exists to talk over the network".
const NET_DEPS: &[&str] = &["httpx", "requests", "aiohttp", "urllib3", "httpcore", "grpcio", "websockets", "websocket-client",
    "botocore", "pycurl", "requests-toolbelt", "axios", "node-fetch", "undici", "got", "ky", "cross-fetch", "isomorphic-fetch",
    "ws", "@grpc/grpc-js", "superagent", "google.golang.org/grpc", "github.com/go-resty/resty", "github.com/gorilla/websocket"];

pub struct Located {
    pub name: String,     // what the user sees: "daytona", "@acme/sdk", "github.com/acme/sdk-go"
    pub dir: PathBuf,     // package source
    pub root: PathBuf,    // root the analyzer resolves paths against
    pub lang_eco: &'static str,
    pub project: Project, // the package's own import roots, so its internals aren't "third-party"
    pub key: String,      // cache key: changes when the installed version changes
    pub declares_net: bool, // its manifest/metadata lists a network client as a runtime dependency
}

fn mtime(p: &Path) -> u128 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0)
}

impl Env {
    pub fn discover(root: &Path, extra_python: Option<PathBuf>) -> Env {
        let mut venvs: Vec<PathBuf> = [".venv", "venv", "env", ".env"].iter().map(|d| root.join(d)).collect();
        if let Ok(v) = std::env::var("VIRTUAL_ENV") {
            venvs.push(PathBuf::from(v));
        }
        let mut py_site = vec![];
        if let Some(p) = extra_python {
            py_site.push(p);
        }
        for v in venvs {
            for lib in ["lib", "lib64", "Lib"] {
                let Ok(rd) = std::fs::read_dir(v.join(lib)) else { continue };
                for e in rd.flatten() {
                    let sp = e.path().join("site-packages");
                    if sp.is_dir() {
                        py_site.push(sp);
                    }
                }
                if v.join(lib).join("site-packages").is_dir() {
                    py_site.push(v.join(lib).join("site-packages")); // Windows: Lib/site-packages
                }
            }
        }
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).map(PathBuf::from).ok();
        let go_cache = std::env::var("GOMODCACHE").ok().map(PathBuf::from)
            .or_else(|| std::env::var("GOPATH").ok().map(|g| PathBuf::from(g).join("pkg/mod")))
            .or_else(|| home.map(|h| h.join("go/pkg/mod")))
            .filter(|p| p.is_dir());
        let mut go_requires = vec![];
        for e in ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(4)).build().flatten() {
            if e.file_name() == "go.mod" {
                if let Ok(t) = std::fs::read_to_string(e.path()) {
                    for line in t.lines() {
                        let l = line.trim().trim_start_matches("require").trim();
                        let mut it = l.split_whitespace();
                        if let (Some(m), Some(v)) = (it.next(), it.next()) {
                            if v.starts_with('v') && m.contains('.') && m.contains('/') {
                                go_requires.push((m.to_string(), v.to_string()));
                            }
                        }
                    }
                }
            }
        }
        let mut py_requires = HashMap::new();
        for site in &py_site {
            let Ok(rd) = std::fs::read_dir(site) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if !p.extension().map(|x| x == "dist-info").unwrap_or(false) {
                    continue;
                }
                let meta = std::fs::read_to_string(p.join("METADATA")).unwrap_or_default();
                // runtime requirements only: skip `; extra == "..."` optional ones
                let reqs: Vec<String> = meta.lines().filter_map(|l| l.strip_prefix("Requires-Dist:"))
                    .filter(|r| !r.contains("extra =="))
                    .map(|r| r.trim().split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')).next()
                        .unwrap_or("").to_ascii_lowercase().replace('_', "-"))
                    .collect();
                let tops: Vec<String> = std::fs::read_to_string(p.join("top_level.txt")).map(|t| t.lines().map(|s| s.trim().to_string()).collect())
                    .unwrap_or_else(|_| std::fs::read_to_string(p.join("RECORD")).unwrap_or_default().lines()
                        .filter_map(|l| l.split('/').next()).filter(|s| !s.contains(".dist-info") && !s.contains(',') && !s.is_empty())
                        .map(|s| s.trim_end_matches(".py").to_string()).collect::<HashSet<_>>().into_iter().collect());
                for t in tops {
                    py_requires.entry(t).or_insert_with(Vec::new).extend(reqs.iter().cloned());
                }
            }
        }
        Env { py_site, py_requires, go_cache, go_requires }
    }

    /// Where is this import's package installed? `from_file`: the calling file (for nested node_modules).
    pub fn locate(&self, root: &Path, lang: Lang, spec: &str, from_file: &str) -> Option<Located> {
        match lang.ecosystem() {
            "pypi" => {
                let segs: Vec<&str> = spec.split('.').collect();
                const NS: &[&str] = &["google", "azure", "opentelemetry", "aws_cdk", "zope", "jaraco", "backports"];
                for site in &self.py_site {
                    let (name, dir) = if NS.contains(&segs[0]) && segs.len() > 1 {
                        (format!("{}.{}", segs[0], segs[1]), site.join(segs[0]).join(segs[1]))
                    } else {
                        (segs[0].to_string(), site.join(segs[0]))
                    };
                    let dir = if dir.is_dir() { dir } else if dir.with_extension("py").is_file() { dir.with_extension("py") } else { continue };
                    let key = format!("{}:{}", dir.display(), mtime(&dir));
                    let project = Project { local_roots: [segs[0].to_string()].into_iter().collect(), go_modules: vec![] };
                    let declares_net = self.py_requires.get(segs[0]).map(|r| r.iter().any(|d| NET_DEPS.contains(&d.as_str()))).unwrap_or(false);
                    return Some(Located { name, dir, root: site.clone(), lang_eco: "pypi", project, key, declares_net });
                }
                None
            }
            "npm" => {
                let pkg = if spec.starts_with('@') { spec.splitn(3, '/').take(2).collect::<Vec<_>>().join("/") } else {
                    spec.split('/').next().unwrap_or(spec).to_string()
                };
                let mut dir = root.join(from_file).parent().map(|p| p.to_path_buf());
                while let Some(d) = dir {
                    let cand = d.join("node_modules").join(&pkg);
                    if cand.join("package.json").is_file() {
                        // a monorepo workspace package links back into the repo: it's the project's own code
                        if let (Ok(real), Ok(r)) = (cand.canonicalize(), root.canonicalize()) {
                            if real.starts_with(&r) && !real.components().any(|c| c.as_os_str() == "node_modules") {
                                return None;
                            }
                        }
                        let key = format!("{}:{}", cand.display(), mtime(&cand.join("package.json")));
                        let project = Project { local_roots: HashSet::new(), go_modules: vec![] };
                        let pj: serde_json::Value = std::fs::read(cand.join("package.json")).ok()
                            .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                        let declares_net = pj["dependencies"].as_object()
                            .map(|o| o.keys().any(|k| NET_DEPS.contains(&k.as_str()))).unwrap_or(false);
                        return Some(Located { name: pkg, dir: cand.clone(), root: cand, lang_eco: "npm", project, key, declares_net });
                    }
                    if d == root {
                        break;
                    }
                    dir = d.parent().map(|p| p.to_path_buf());
                }
                None
            }
            "go" => {
                let cache = self.go_cache.as_ref()?;
                let (m, v) = self.go_requires.iter().filter(|(m, _)| spec == m || spec.starts_with(&format!("{m}/")))
                    .max_by_key(|(m, _)| m.len())?;
                // module cache paths escape capitals: github.com/Azure -> github.com/!azure
                let esc: String = m.chars().map(|c| if c.is_ascii_uppercase() { format!("!{}", c.to_ascii_lowercase()) } else { c.to_string() }).collect();
                let dir = cache.join(format!("{esc}@{v}"));
                if !dir.is_dir() {
                    return None;
                }
                let project = Project { local_roots: HashSet::new(), go_modules: vec![m.clone()] };
                let gomod = std::fs::read_to_string(dir.join("go.mod")).unwrap_or_default();
                let declares_net = NET_DEPS.iter().any(|d| d.contains('/') && gomod.contains(d));
                Some(Located { name: m.clone(), dir: dir.clone(), root: dir, lang_eco: "go", project, key: format!("{m}@{v}"), declares_net })
            }
            _ => None,
        }
    }
}

/// Scan a package's own source and decide whether it makes outbound network calls.
pub fn classify(loc: &Located, cat: &Catalog, filter: &AhoCorasick) -> PackageVerdict {
    let mut files = vec![];
    if loc.dir.is_file() {
        files.push(loc.dir.clone());
    } else {
        let walker = ignore::WalkBuilder::new(&loc.dir).standard_filters(false).hidden(true)
            .filter_entry(|e| !(e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && SKIP_DIRS.contains(&e.file_name().to_str().unwrap_or(""))))
            .build();
        for e in walker.flatten() {
            if files.len() >= MAX_FILES {
                break;
            }
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) || name.starts_with("test") || name.contains("testclient")
                || name == "conftest.py" || name.ends_with("_test.go") || name.contains(".test.") || name.contains(".spec.") {
                continue;
            }
            if Lang::from_path(name).map(|l| l.ecosystem() == loc.lang_eco).unwrap_or(false) {
                files.push(p.to_path_buf());
            }
        }
    }
    let results: Vec<analyze::FileResult> = files.par_iter().filter_map(|p| {
        if std::fs::metadata(p).map(|m| m.len() > MAX_BYTES).unwrap_or(true) {
            return None;
        }
        let src = std::fs::read(p).ok()?;
        if !filter.is_match(&src) {
            return None;
        }
        // Go generators (`//go:build ignore`, *_gen.go / gen.go) run at build time, not in the library
        let head = &src[..src.len().min(600)];
        if loc.lang_eco == "go" && (head.windows(15).any(|w| w == b"go:build ignore") || p.ends_with("gen.go")) {
            return None;
        }
        let rel = p.strip_prefix(&loc.root).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let lang = Lang::from_path(&rel)?;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang.grammar()).ok()?;
        Some(analyze::analyze(&rel, lang, &src, cat, &mut parser, &loc.project))
    }).collect();
    let mut services: BTreeMap<String, usize> = BTreeMap::new();
    let mut clients: BTreeMap<String, usize> = BTreeMap::new();
    let mut net_symbols: HashSet<String> = HashSet::new();
    let mut net_files = 0usize;
    for r in &results {
        let mut any = false;
        for c in r.calls.iter().filter(|c| c.kind == "call" || c.kind == "client setup") {
            any = true;
            // the enclosing class or top-level function: "PyJWKClient.fetch_data" -> "PyJWKClient"
            if let Some(top) = c.function.split('.').next() {
                if top != "<module>" && !top.is_empty() {
                    net_symbols.insert(top.to_string());
                    net_symbols.insert(c.function.rsplit('.').next().unwrap_or("").to_string());
                }
            }
            if c.category == "network client" || c.category == "HTTP API" || c.category == "internal service" {
                *clients.entry(c.package.clone()).or_default() += 1;
            } else {
                *services.entry(c.service.clone()).or_default() += 1;
            }
        }
        net_files += any as usize;
    }
    let top = |m: BTreeMap<String, usize>| {
        let mut v: Vec<(String, usize)> = m.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.into_iter().take(4).map(|(k, _)| k).collect::<Vec<_>>()
    };
    let services = top(services);
    let clients = top(clients);
    let network = !services.is_empty() || !clients.is_empty();
    // a quarter of the code that was worth parsing makes network calls: the package is about the network
    let share = net_files as f64 / files.len().max(1) as f64;
    let centric = network && (loc.declares_net || (share >= 0.25 && net_files >= 2));
    let mut net_symbols: Vec<String> = net_symbols.into_iter().collect();
    net_symbols.sort();
    PackageVerdict { network, centric, net_symbols, services, clients, files: files.len() }
}

/// "makes network calls via httpx; reaches OpenAI, Anthropic"
pub fn explain(v: &PackageVerdict) -> String {
    let mut parts = vec![];
    if !v.clients.is_empty() {
        parts.push(format!("makes network calls via {}", v.clients.join(", ")));
    }
    if !v.services.is_empty() {
        parts.push(format!("reaches {}", v.services.join(", ")));
    }
    format!("Not in EgressLens' catalog; its own code {}.", parts.join("; "))
}

pub type Cache = HashMap<String, CachedVerdict>;
