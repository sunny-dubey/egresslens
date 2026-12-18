//! The project's own calls -> findings. A call is reported when it reaches the network:
//!   - directly, through a built-in network function: named by its destination (URL host, request
//!     object, a URL in the same function, the config it comes from), else "address decided at runtime"
//!   - through a package whose called function reaches the network (graph.rs): named by the package,
//!     described by the package's own metadata
//! Calls into the project's own functions are not findings: their network calls are found where
//! they happen.

use crate::deps::Resolver;
use crate::extract::{EnvRead, FileFacts};
use crate::graph::{self, Target, Verdict};
use crate::lang::Lang;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const RUNTIME: &str = "address decided at runtime";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CallSite {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub function: String,
    pub symbol: String,
    /// the package (or built-in module) the call goes through
    pub package: String,
    /// what the user sees as the service: a package, a host, a config name, or RUNTIME
    pub service: String,
    /// "package" | "HTTP API" | "internal service" | "address from config" | RUNTIME
    pub category: String,
    pub about: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    /// hosts the package's own code talks to ("api.stripe.com")
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// how it was recognised: "package" | "URL argument" | "request object" | "URL in function" |
    /// "configuration" | "built-in network call"
    pub via: String,
    /// "call" | "client setup"
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FileResult {
    pub path: String,
    pub lang: String,
    pub calls: Vec<CallSite>,
    pub env: Vec<EnvRead>,
}

/// What belongs to the project itself.
pub struct Project {
    pub local_roots: HashSet<String>,
    pub go_modules: Vec<String>,
    /// every Python module and package name in the project, wherever it is: scripts that put their own folder on
    /// sys.path import siblings absolutely (`import common`)
    pub local_names: HashSet<String>,
    /// npm packages of the monorepo's workspaces (pnpm-workspace.yaml, `workspaces`, lerna.json): the project's own code
    pub js_workspace: HashSet<String>,
    /// every package.json in the project: (its folder, relative to the root; its name). A package importing its own
    /// name (`import x from 'axios'` inside axios) is importing itself.
    pub js_packages: Vec<(String, String)>,
    /// tsconfig/jsconfig files that set `baseUrl` or `paths`
    pub js_configs: Vec<JsConfig>,
    /// (config index, import) -> resolves under that config's baseUrl
    pub js_base_hits: std::sync::Mutex<HashMap<(usize, String), bool>>,
}

/// What a tsconfig.json / jsconfig.json says about bare imports. TypeScript looks one up under `baseUrl` before
/// node_modules (`"baseUrl": "."` makes `import 'modules/sdk'` the project's `modules/sdk`), and `paths` maps
/// prefixes to the project's folders (`"@components/*": ["src/components/*"]`).
pub struct JsConfig {
    /// the folder the config is in, relative to the root: it applies to the files under it
    pub scope: String,
    pub base: Option<std::path::PathBuf>,
    /// `paths` keys that point into the project: "@components/" for `@components/*`, "config" for an exact `config`
    pub paths: Vec<String>,
}

/// The file an import names under a folder, as TypeScript would find it: the file itself with a script extension,
/// or a folder with an index file or a package.json.
fn ts_resolves(base: &Path, spec: &str) -> bool {
    const EXT: &[&str] = &["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "mts", "cts"];
    if spec.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return false;
    }
    let p = base.join(spec);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    p.is_file() && EXT.iter().any(|e| name.ends_with(&format!(".{e}")))
        || EXT.iter().any(|e| p.with_file_name(format!("{name}.{e}")).is_file())
        || p.join("package.json").is_file()
        || EXT.iter().any(|e| p.join(format!("index.{e}")).is_file())
}

impl Project {
    /// Is this import the project's own code? `file`: the importing file, relative to the root.
    pub fn is_own(&self, lang: Lang, spec: &str, file: &str) -> bool {
        match lang {
            Lang::Python => spec.starts_with('.') || self.local_roots.contains(spec.split('.').next().unwrap_or("")),
            Lang::Go => self.go_modules.iter().any(|m| spec == m || spec.starts_with(&format!("{m}/"))),
            _ => {
                if spec.starts_with('.') || spec.starts_with('/') || spec.starts_with("@/") || spec.starts_with("~/") || spec.starts_with('#') {
                    return true;
                }
                // the deepest tsconfig/jsconfig that covers this file: its paths, then its baseUrl
                let config = self.js_configs.iter().enumerate()
                    .filter(|(_, c)| c.scope.is_empty() || file.starts_with(&format!("{}/", c.scope)))
                    .max_by_key(|(_, c)| c.scope.len());
                if let Some((i, c)) = config {
                    if c.paths.iter().any(|p| spec == p || p.ends_with('/') && spec.starts_with(p.as_str())) {
                        return true;
                    }
                    if let Some(base) = &c.base {
                        let mut hits = self.js_base_hits.lock().unwrap();
                        if *hits.entry((i, spec.to_string())).or_insert_with(|| ts_resolves(base, spec)) {
                            return true;
                        }
                    }
                }
                let pkg = graph::package_of(lang, spec);
                self.js_workspace.contains(&pkg) || self.js_packages.iter()
                    .any(|(dir, name)| *name == pkg && (dir.is_empty() || file.starts_with(&format!("{dir}/"))))
            }
        }
    }
}

/// A Python import that is the project's own module: one of its module names, or a module next to the importing
/// file. Running a script puts its folder on sys.path, so `import common` finds `common.py` beside it, even when
/// .gitignore hides that file from the scan (a committed file under an ignored pattern).
fn is_sibling_or_local(project: &Project, from: &Path, spec: &str) -> bool {
    let top = spec.split('.').next().unwrap_or("");
    if top.is_empty() {
        return false;
    }
    project.local_names.contains(top) || from.join(format!("{top}.py")).is_file() || from.join(top).join("__init__.py").is_file()
}

fn host_category(h: &str) -> &'static str {
    if h.ends_with(".svc") || h.contains(".svc.") || h.ends_with(".local") || h.ends_with(".internal") || h.ends_with(".cluster.local") {
        "internal service"
    } else {
        "HTTP API"
    }
}

/// The database/sql drivers the project registers by importing them, found from each driver's own
/// `sql.Register` call: what its database/sql calls talk to.
#[derive(Default)]
pub struct SqlDrivers {
    /// registered drivers whose code reaches the network (lib/pq, pgx), by name
    pub network: Vec<(crate::deps::Located, std::sync::Arc<graph::Summary>)>,
    /// some registered driver was found: when none reaches the network, the database is local (an embedded SQLite)
    pub found: bool,
}

/// An address nobody can name before the code runs, grouped by where it's decided: the type or class the call
/// is in ("address decided at runtime in WebhookDeliveryWorker"), else the file ("... in video.py").
pub fn runtime_name(path: &str, func: &str) -> String {
    let owner = func.split_once('.').map(|(o, _)| o).filter(|o| o.chars().next().map(|ch| ch.is_ascii_uppercase()).unwrap_or(false));
    let owner = owner.unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path));
    format!("{RUNTIME} in {owner}")
}

/// What the project's database/sql calls talk to: (service, about, homepage). None when every registered driver
/// is local (an embedded SQLite), so they aren't network calls at all.
fn database(ctx: &mut Ctx) -> Option<(String, String, String)> {
    const SQL: &str = "database/sql";
    match ctx.sql.network.as_slice() {
        [(loc, sum)] => {
            ctx.used.entry(loc.name.clone()).or_insert_with(|| (loc.clone(), sum.clone(), 0)).2 += 1;
            let about = if loc.meta.summary.is_empty() { "A database driver for Go's database/sql.".into() } else { loc.meta.summary.clone() };
            Some((loc.name.clone(), about, loc.meta.homepage.clone()))
        }
        [] if ctx.sql.found => None,
        [] => Some((SQL.into(), "A database reached through Go's database/sql. No registered driver is installed, so which database \
            it is isn't known.".into(), String::new())),
        many => {
            let names: Vec<&str> = many.iter().map(|(l, _)| l.name.as_str()).collect();
            Some((SQL.into(), format!("A database reached through Go's database/sql. The project registers several drivers that use \
                the network: {}.", names.join(", ")), String::new()))
        }
    }
}

pub struct Ctx<'a> {
    pub sql: &'a SqlDrivers,
    pub resolver: &'a mut Resolver,
    pub project: &'a Project,
    pub root: &'a Path,
    /// (package, ecosystem) -> calls that couldn't be judged (not installed)
    pub unchecked: &'a mut HashMap<(String, &'static str), usize>,
    /// packages reached, for the report
    pub used: &'a mut HashMap<String, (crate::deps::Located, std::sync::Arc<graph::Summary>, usize)>,
}

pub fn classify(f: &FileFacts, ctx: &mut Ctx) -> FileResult {
    let lang = Lang::from_path(&f.path).unwrap_or(Lang::Python);
    let from = ctx.root.join(&f.path).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| ctx.root.to_path_buf());
    let fields = f.fields.clone();
    let project = ctx.project;
    let is_own = |spec: &str| project.is_own(lang, spec, &f.path);
    // hosts claimed by a call's own URL argument, per function
    let mut claimed: HashMap<&str, HashSet<&str>> = HashMap::new();
    for c in &f.calls {
        if let Some(h) = &c.url_host {
            claimed.entry(c.func.as_str()).or_default().insert(h.as_str());
        }
    }
    let mut out = vec![];
    for c in &f.calls {
        let kind = if c.ctor { "client setup" } else { "call" };
        let symbol = match &c.spec { Some(s) if !c.path.is_empty() => format!("{s}.{}", c.path), Some(s) => s.clone(), None => c.path.clone() };
        let base = |service: String, category: &str, about: String, via: &str, package: String| CallSite {
            line: c.line, col: c.col, end_line: c.end_line, end_col: c.end_col, function: c.func.clone(), symbol: symbol.clone(),
            package, service, category: category.into(), about, homepage: String::new(), hosts: vec![], via: via.into(), kind: kind.into(),
        };
        let target = match graph::target(lang, c, &fields, &is_own) {
            // `from google import genai`: the package is google.genai, not the shared google namespace
            Target::External(spec, path) => {
                let (spec, path) = ctx.resolver.split_namespace(lang, &spec, &path);
                Target::External(spec, path)
            }
            t => t,
        };
        match target {
            Target::Seed if c.spec.as_deref() == Some("database/sql") => {
                // named after the driver the project registers; database/sql itself is only the interface
                let Some((service, about, homepage)) = database(ctx) else { continue };
                let mut site = base(service, "package", about, "database driver", "database/sql".into());
                site.homepage = homepage;
                if matches!(c.path.as_str(), "Open" | "OpenDB") {
                    site.kind = "client setup".into(); // sql.Open only prepares a pool; queries connect
                }
                out.push(site);
            }
            Target::Seed => {
                let module = c.spec.clone().unwrap_or_default();
                let site = if let Some(h) = &c.url_host {
                    base(h.clone(), host_category(h), "An HTTP API called directly by URL.".into(), "URL argument", module)
                } else if let Some(h) = &c.bound_host {
                    base(h.clone(), host_category(h), "An HTTP API called directly by URL.".into(), "request object", module)
                } else if let Some(h) = {
                    // a single host in the same function that no other call already claimed
                    let mine: HashSet<&str> = f.urls.iter().filter(|(fun, _, _)| fun == &c.func).map(|(_, h, _)| h.as_str())
                        .filter(|h| !claimed.get(c.func.as_str()).map(|s| s.contains(h)).unwrap_or(false)).collect();
                    if mine.len() == 1 { mine.into_iter().next().map(|s| s.to_string()) } else { None }
                } {
                    base(h.clone(), host_category(&h), "An HTTP API called directly by URL.".into(), "URL in function", module)
                } else if let Some(cfg) = &c.cfg {
                    base(cfg.clone(), "address from config", format!("The address comes from configuration: {cfg}."), "configuration", module)
                } else {
                    base(runtime_name(&f.path, &c.func), RUNTIME, "A network call whose address is built at runtime.".into(), "built-in network call", module)
                };
                out.push(site);
            }
            Target::External(spec, path) => match ctx.resolver.verdict(lang, &spec, &path, &from) {
                v @ (Verdict::Net | Verdict::Client) => {
                    let Some((loc, sum)) = ctx.resolver.summary(lang, &spec, &from) else { continue };
                    // Go: a query builder, wrapper or mock that reaches the network only through database/sql (squirrel, sqlx)
                    // talks to the same database as database/sql itself
                    if lang == Lang::Go && !sum.via.is_empty() && sum.via.iter().all(|x| x == "database/sql") {
                        if !sum.sql_drivers.is_empty() {
                            continue; // it opens a driver of its own that doesn't use the network (go-sqlmock's mock database)
                        }
                        let Some((service, about, homepage)) = database(ctx) else { continue };
                        let mut site = base(service, "package", about, "database driver", loc.name.clone());
                        site.homepage = homepage;
                        if v == Verdict::Client {
                            site.kind = "client setup".into();
                        }
                        out.push(site);
                        continue;
                    }
                    let e = ctx.used.entry(loc.name.clone()).or_insert_with(|| (loc.clone(), sum.clone(), 0));
                    e.2 += 1;
                    // the destination is the most useful name when the code shows it; a package with its own
                    // hosts built in is a service SDK; a generic client with no destination in sight is "runtime"
                    let in_fn = {
                        let mine: HashSet<&str> = f.urls.iter().filter(|(fun, _, _)| fun == &c.func).map(|(_, h, _)| h.as_str())
                            .filter(|h| !claimed.get(c.func.as_str()).map(|s| s.contains(h)).unwrap_or(false)).collect();
                        if mine.len() == 1 { mine.into_iter().next().map(|s| s.to_string()) } else { None }
                    };
                    let pkg_about = if !loc.meta.summary.is_empty() { loc.meta.summary.clone() } else if !sum.via.is_empty() {
                        format!("A package that makes network calls via {}.", sum.via.join(", "))
                    } else { "A package that makes network calls.".into() };
                    let mut site = if let Some(h) = &c.url_host {
                        base(h.clone(), host_category(h), format!("Called through {} by URL.", loc.name), "URL argument", loc.name.clone())
                    } else if let Some(h) = &c.bound_host {
                        base(h.clone(), host_category(h), format!("Called through {} by URL.", loc.name), "request object", loc.name.clone())
                    } else if !sum.hosts.is_empty() {
                        base(loc.name.clone(), "package", pkg_about, "package", loc.name.clone())
                    } else if let Some(h) = in_fn {
                        base(h.clone(), host_category(&h), format!("Called through {} by URL.", loc.name), "URL in function", loc.name.clone())
                    } else if let Some(cfg) = &c.cfg {
                        base(cfg.clone(), "address from config", format!("Called through {}; the address comes from configuration: {cfg}.", loc.name),
                            "configuration", loc.name.clone())
                    } else {
                        base(loc.name.clone(), "package", pkg_about, "package", loc.name.clone())
                    };
                    site.homepage = loc.meta.homepage.clone();
                    site.hosts = sum.hosts.iter().take(3).cloned().collect();
                    if v == Verdict::Client {
                        site.kind = "client setup".into();
                    }
                    out.push(site);
                }
                Verdict::Unchecked => {
                    if lang == Lang::Python && is_sibling_or_local(ctx.project, &from, &spec) {
                        continue; // not installed because it's the project's own module
                    }
                    *ctx.unchecked.entry((graph::package_of(lang, &spec), lang.ecosystem())).or_default() += 1;
                }
                Verdict::NotNet => {}
            },
            _ => {}
        }
    }
    // one finding per line and service; a call beats a client setup on the same line
    out.sort_by_key(|c| (c.line, if c.kind == "call" { 0 } else { 1 }));
    let mut seen = HashSet::new();
    out.retain(|c| seen.insert((c.line, c.service.clone())));
    FileResult { path: f.path.clone(), lang: f.lang.clone(), calls: out, env: f.env.clone() }
}
