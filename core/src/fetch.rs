//! Opt-in (`--fetch`): when a dependency isn't installed (a fresh clone), download its SOURCE from the
//! public registry so it can be summarised. Nothing is installed or run; archives are only unpacked
//! into a shared cache. Only package names and versions leave the machine.
//!
//!   npm   registry.npmjs.org tarball        Python  pypi.org wheel or sdist     Go  proxy.golang.org zip
//!
//! Versions come from lockfiles / pins where present (package-lock.json, requirements*.txt, poetry.lock,
//! uv.lock, go.mod), otherwise the latest release.

use crate::deps::{go_escape, go_located, npm_meta, py_meta, Located, Meta};
use crate::lang::Lang;
use regex::Regex;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const MAX_DOWNLOAD: u64 = 60 * 1024 * 1024;
/// The packages the project itself imports, most-called first, are downloaded first and in parallel: at most this many.
pub const MAX_DIRECT: usize = 300;
/// Then, one at a time while summarising, the dependencies those packages call into: at most this many requests.
const MAX_DEP_REQUESTS: usize = 400;

pub struct Fetcher {
    dir: PathBuf,
    agent: ureq::Agent,
    npm_versions: HashMap<String, String>,
    /// npm aliases from package.json: `"io-ts": "npm:@bitgo-forks/io-ts@2.1.4"` installs the second under the first's name
    npm_alias: HashMap<String, String>,
    py_versions: HashMap<String, String>, // normalised dist name -> version
    py_declared: Vec<String>,             // normalised declared dist names, to map import names
    go_versions: HashMap<String, String>,
    count: AtomicUsize,
    /// downloading the project's own imports, up front: their requests don't count against MAX_DEP_REQUESTS
    direct: AtomicBool,
    /// some package wasn't downloaded because a limit was reached
    pub limited: AtomicBool,
    /// downloads refused by MAX_DEP_REQUESTS: a summary computed while this grew is missing a dependency
    pub refused: AtomicUsize,
    pub log: Mutex<Vec<String>>,
}

fn norm(s: &str) -> String {
    s.to_ascii_lowercase().replace(['_', '.'], "-")
}

impl Fetcher {
    pub fn new(root: &Path, cache_root: &Path) -> Fetcher {
        // ring for the cryptography, the operating system's store for which certificates to trust
        // (rustls deprecates ring's provider only for lacking post-quantum key exchange; aws-lc, which has it, is OpenSSL-licensed)
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60))).user_agent("egresslens (package source fetch)").tls_config(tls)
            .build().into();
        let mut f = Fetcher { dir: cache_root.join("packages"), agent, npm_versions: HashMap::new(), npm_alias: HashMap::new(), py_versions: HashMap::new(),
            py_declared: vec![], go_versions: HashMap::new(), count: AtomicUsize::new(0),
            direct: AtomicBool::new(false), limited: AtomicBool::new(false), refused: AtomicUsize::new(0), log: Mutex::new(vec![]) };
        f.read_locks(root);
        f
    }

    fn read_locks(&mut self, root: &Path) {
        let req = Regex::new(r"(?m)^\s*([A-Za-z0-9][A-Za-z0-9._-]*)\s*(?:\[[^\]]*\])?\s*(==\s*([^\s;#,]+))?").unwrap();
        let lockname = Regex::new(r#"(?m)^name\s*=\s*"([^"]+)"\s*\nversion\s*=\s*"([^"]+)""#).unwrap();
        // yarn.lock / pnpm-lock.yaml: every locked (name, version), and the version each declared range resolved to
        let mut locked: Vec<(String, String, String)> = vec![];
        let mut declared: Vec<(String, String)> = vec![];
        const LOCKS: &[&str] = &["package-lock.json", "yarn.lock", "pnpm-lock.yaml", "package.json", "pyproject.toml", "poetry.lock", "uv.lock", "go.mod"];
        let walker = ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(8)).sort_by_file_name(|a, b| a.cmp(b))
            .filter_entry(|e| e.file_name() != "node_modules").build();
        for e in walker.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !(LOCKS.contains(&name.as_str()) || name.starts_with("requirements") && name.ends_with(".txt")) {
                continue;
            }
            // lockfiles and Python/Go manifests near the root, as before; package.json in any workspace folder
            if e.depth() > 3 && name != "package.json" {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            if name == "yarn.lock" {
                locked.extend(yarn_lock(&text));
            } else if name == "pnpm-lock.yaml" {
                locked.extend(pnpm_lock(&text));
            } else if name == "package.json" {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
                        for (n, r) in v[key].as_object().into_iter().flatten() {
                            if let Some(r) = r.as_str() {
                                if let Some((real, _)) = r.strip_prefix("npm:").and_then(split_spec) {
                                    self.npm_alias.entry(n.clone()).or_insert(real); // files in path order: the first wins
                                }
                                declared.push((n.clone(), r.strip_prefix("npm:").unwrap_or(r).to_string()));
                            }
                        }
                    }
                }
            } else if name == "package-lock.json" {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(pk) = v["packages"].as_object() {
                        for (k, val) in pk {
                            if let (Some(n), Some(ver)) = (k.rsplit("node_modules/").next(), val["version"].as_str()) {
                                if !n.is_empty() && k.contains("node_modules/") {
                                    self.npm_versions.entry(n.to_string()).or_insert_with(|| ver.to_string());
                                }
                            }
                        }
                    }
                }
            } else if name.starts_with("requirements") && name.ends_with(".txt") {
                for c in req.captures_iter(&text) {
                    self.py_declared.push(norm(&c[1]));
                    if let Some(v) = c.get(3) {
                        self.py_versions.insert(norm(&c[1]), v.as_str().to_string());
                    }
                }
            } else if name == "poetry.lock" || name == "uv.lock" {
                for c in lockname.captures_iter(&text) {
                    self.py_declared.push(norm(&c[1]));
                    self.py_versions.insert(norm(&c[1]), c[2].to_string());
                }
            } else if name == "pyproject.toml" {
                for c in Regex::new(r#"["']([A-Za-z0-9][A-Za-z0-9._-]*)\s*(?:\[[^\]]*\])?\s*(?:[<>=!~].*?)?["']"#).unwrap().captures_iter(&text) {
                    self.py_declared.push(norm(&c[1]));
                }
            } else if name == "go.mod" {
                for line in text.lines() {
                    let l = line.trim().trim_start_matches("require").trim();
                    let mut it = l.split_whitespace();
                    if let (Some(m), Some(v)) = (it.next(), it.next()) {
                        if v.starts_with('v') && m.contains('/') {
                            self.go_versions.insert(m.to_string(), v.to_string());
                        }
                    }
                }
            }
        }
        for (n, v) in npm_lock_versions(&locked, &declared) {
            self.npm_versions.entry(n).or_insert(v); // package-lock.json first, as before
        }
    }

    fn get(&self, url: &str) -> Option<Vec<u8>> {
        if !self.direct.load(Ordering::Relaxed) && self.count.fetch_add(1, Ordering::Relaxed) >= MAX_DEP_REQUESTS {
            self.limited.store(true, Ordering::Relaxed);
            self.refused.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let resp = self.agent.get(url).call().ok()?;
        let mut buf = vec![];
        resp.into_body().into_reader().take(MAX_DOWNLOAD).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    /// `p`, if it stays inside the package cache (it always should, once names and versions are checked).
    fn inside(&self, p: PathBuf) -> Option<PathBuf> {
        let clean = !p.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir));
        (clean && p.starts_with(&self.dir)).then_some(p)
    }

    fn note(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }

    /// Download the packages the project imports, before anything is summarised, so the limit on their own
    /// dependencies can't use up the downloads first. `wanted`: (ecosystem, package), most-called first. Which
    /// packages are downloaded depends only on that order, never on timing.
    pub fn prefetch(&self, wanted: &[(String, &'static str)]) {
        use rayon::prelude::*;
        if wanted.len() > MAX_DIRECT {
            self.limited.store(true, Ordering::Relaxed);
        }
        let take = &wanted[..wanted.len().min(MAX_DIRECT)];
        self.direct.store(true, Ordering::Relaxed);
        // a few at a time, to be polite to the registries
        if let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(8).build() {
            pool.install(|| take.par_iter().for_each(|(name, eco)| { let _ = self.fetch_eco(eco, name); }));
        }
        self.direct.store(false, Ordering::Relaxed);
    }

    pub fn fetch(&self, lang: Lang, pkg: &str) -> Option<Located> {
        self.fetch_eco(lang.ecosystem(), pkg)
    }

    fn fetch_eco(&self, eco: &str, pkg: &str) -> Option<Located> {
        match eco {
            "npm" => self.npm(pkg),
            "pypi" => self.pypi(pkg),
            "go" => self.go(pkg),
            _ => None,
        }
    }

    fn npm(&self, name: &str) -> Option<Located> {
        let ver = self.npm_versions.get(name).cloned().unwrap_or_else(|| "latest".into());
        // an alias is downloaded as the package it stands for, and still reported under the name the code imports
        let real = self.npm_alias.get(name).map(String::as_str).unwrap_or(name);
        // names and versions come from the scanned repository: never let them steer a path or a URL
        if !npm_name_ok(name) || !npm_name_ok(real) || !version_ok(&ver) {
            return None;
        }
        let dir = self.inside(self.dir.join("npm").join(format!("{}@{}", real.replace('/', "__"), ver)))?;
        if !dir.join("package/package.json").is_file() {
            let man: serde_json::Value = serde_json::from_slice(&self.get(&format!("https://registry.npmjs.org/{real}/{ver}"))?).ok()?;
            let tarball = man["dist"]["tarball"].as_str()?;
            let bytes = self.get(tarball)?;
            unpack_tgz(&bytes, &dir).ok()?;
            self.note(format!("npm {real}@{ver}"));
        }
        let pkg = dir.join("package");
        let meta = npm_meta(&pkg.join("package.json"));
        Some(Located { ecosystem: "npm", name: name.to_string(), stamp: format!("fetched:{}", meta.version), dir: pkg, own: vec![name.to_string()], meta })
    }

    fn pypi(&self, import: &str) -> Option<Located> {
        let top = import.split('.').next().unwrap_or(import);
        // which distribution provides this import? exact name, then a declared one that contains it
        let n = norm(import);
        let mut names = vec![n.clone(), norm(top)];
        names.extend(self.py_declared.iter().filter(|d| d.contains(&norm(top)) || norm(top).contains(d.as_str())).cloned());
        for dist in names {
            let ver = self.py_versions.get(&dist).cloned();
            if !segment_ok(&dist) || ver.as_deref().is_some_and(|v| !version_ok(v)) {
                continue;
            }
            let url = match &ver { Some(v) => format!("https://pypi.org/pypi/{dist}/{v}/json"), None => format!("https://pypi.org/pypi/{dist}/json") };
            let Some(info) = self.get(&url).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
            let version = info["info"]["version"].as_str().unwrap_or("0").to_string();
            if !version_ok(&version) {
                continue;
            }
            let Some(dir) = self.inside(self.dir.join("pypi").join(format!("{dist}@{version}"))) else { continue };
            if !dir.is_dir() {
                let urls = info["urls"].as_array()?;
                let pick = urls.iter().find(|u| u["filename"].as_str().map(|f| f.ends_with("py3-none-any.whl")).unwrap_or(false))
                    .or_else(|| urls.iter().find(|u| u["packagetype"] == "bdist_wheel"))
                    .or_else(|| urls.iter().find(|u| u["packagetype"] == "sdist"))?;
                let bytes = self.get(pick["url"].as_str()?)?;
                if pick["filename"].as_str().unwrap_or("").ends_with(".whl") { unpack_zip(&bytes, &dir, false).ok()? } else { unpack_tgz(&bytes, &dir).ok()? }
                self.note(format!("pypi {dist}=={version}"));
            }
            // the import's directory inside the unpacked archive (sdists add a top folder and maybe src/)
            let candidates = [dir.join(top), dir.join("src").join(top)];
            let found = candidates.iter().find(|p| p.is_dir() || p.with_extension("py").is_file()).cloned().or_else(|| {
                std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find_map(|d| {
                    [d.join(top), d.join("src").join(top)].into_iter().find(|p| p.is_dir())
                })
            });
            let Some(pkgdir) = found else { continue };
            let meta = std::fs::read_dir(&dir).ok().and_then(|rd| rd.flatten().map(|e| e.path())
                .find(|p| p.extension().map(|x| x == "dist-info").unwrap_or(false))).map(|d| py_meta(&d))
                .unwrap_or(Meta { name: dist.clone(), version: version.clone(), summary: info["info"]["summary"].as_str().unwrap_or("").into(),
                    homepage: info["info"]["home_page"].as_str().unwrap_or("").into(), ..Default::default() });
            let pkgdir = if pkgdir.is_dir() { pkgdir } else { pkgdir.with_extension("py") };
            return Some(Located { ecosystem: "pypi", name: if meta.name.is_empty() { dist } else { meta.name.clone() },
                dir: pkgdir, own: vec![top.to_string()], stamp: format!("fetched:{version}"), meta });
        }
        None
    }

    fn go(&self, spec: &str) -> Option<Located> {
        let (module, ver) = self.go_versions.iter().filter(|(m, _)| spec == m.as_str() || spec.starts_with(&format!("{m}/")))
            .max_by_key(|(m, _)| m.len()).map(|(m, v)| (m.clone(), v.clone()))?;
        if !go_module_ok(&module) || !version_ok(&ver) {
            return None;
        }
        let esc = go_escape(&module);
        let dir = self.inside(self.dir.join("go").join(format!("{}@{}", esc.replace('/', "__"), ver)))?;
        let root = crate::deps::join_rel(&dir, &format!("{module}@{ver}"));
        if !root.is_dir() {
            let bytes = self.get(&format!("https://proxy.golang.org/{esc}/@v/{ver}.zip"))?;
            unpack_zip(&bytes, &dir, true).ok()?;
            self.note(format!("go {module}@{ver}"));
        }
        Some(go_located(&module, &root, &format!("fetched:{ver}")))
    }
}

/// The most one downloaded archive may unpack to, so a small download can't fill the disk.
const MAX_UNPACKED: u64 = 200 << 20;
const MAX_ENTRIES: usize = 50_000;

fn too_big() -> std::io::Error {
    std::io::Error::other("archive unpacks to more than EgressLens reads")
}

/// .tgz -> dir; the tar crate refuses entries that escape the target directory.
fn unpack_tgz(bytes: &[u8], dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let (mut total, mut n) = (0u64, 0usize);
    for entry in ar.entries()? {
        let mut e = entry?;
        n += 1;
        total += e.header().size()?;
        if n > MAX_ENTRIES || total > MAX_UNPACKED {
            return Err(too_big());
        }
        if e.header().entry_type().is_file() || e.header().entry_type().is_dir() {
            e.unpack_in(dir)?;
        }
    }
    Ok(())
}

/// .zip -> dir, only entries with safe relative names (`enclosed_name`).
fn unpack_zip(bytes: &[u8], dir: &Path, keep_prefix: bool) -> std::io::Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(std::io::Error::other)?;
    if z.len() > MAX_ENTRIES {
        return Err(too_big());
    }
    let mut total = 0u64;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(std::io::Error::other)?;
        let Some(rel) = f.enclosed_name() else { continue };
        let _ = keep_prefix;
        let out = dir.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut w = std::fs::File::create(&out)?;
        // count what is actually written, not what the archive claims
        total += std::io::copy(&mut (&mut f).take(MAX_UNPACKED - total + 1), &mut w)?;
        if total > MAX_UNPACKED {
            return Err(too_big());
        }
    }
    Ok(())
}

/// One path segment of a registry name: letters, digits and . _ - ~, never "." or "..".
fn segment_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 214 && s != "." && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '~'))
}

/// An npm package name: `name` or `@scope/name`.
fn npm_name_ok(name: &str) -> bool {
    match name.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/').is_some_and(|(scope, n)| segment_ok(scope) && segment_ok(n)),
        None => segment_ok(name),
    }
}

/// A Go module path: segments separated by `/`, each a plain segment.
fn go_module_ok(m: &str) -> bool {
    m.split('/').all(segment_ok)
}

/// One npm package's name and range from a lockfile key: `@scope/name@^1.2.0`, `name@npm:^1.2.0` (yarn berry).
fn split_spec(spec: &str) -> Option<(String, String)> {
    let spec = spec.trim().trim_matches('"');
    let at = spec.get(1..)?.find('@')? + 1; // skip a scope's leading @
    let (name, range) = (&spec[..at], &spec[at + 1..]);
    Some((name.to_string(), range.strip_prefix("npm:").unwrap_or(range).to_string()))
}

/// yarn.lock (v1 and berry): (name, declared range, locked version) for each range an entry covers.
fn yarn_lock(text: &str) -> Vec<(String, String, String)> {
    let mut out = vec![];
    let mut specs: Vec<(String, String)> = vec![];
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            // an entry's header: "a@^1.0.0", "a@~1.1.0":
            specs = line.trim_end_matches(':').split(", ").filter_map(split_spec).collect();
        } else if let Some(v) = line.trim().strip_prefix("version") {
            let v = v.trim_start_matches(':').trim().trim_matches('"');
            for (n, r) in specs.drain(..) {
                out.push((n, r, v.to_string()));
            }
        }
    }
    out
}

/// pnpm-lock.yaml (v5 to v9): (name, range, version). Direct dependencies of each workspace come with the range
/// they were declared with (`specifier:`); every other locked package with an empty range.
fn pnpm_lock(text: &str) -> Vec<(String, String, String)> {
    let mut out = vec![];
    let mut section = "";
    let (mut dep, mut range) = (String::new(), String::new());
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if indent == 0 {
            section = if t == "importers:" { "importers" } else if t == "packages:" { "packages" } else { "" };
            continue;
        }
        let key = t.trim_end_matches(':').trim_matches(['\'', '"']);
        match section {
            // importers: <workspace>: dependencies: <name>: { specifier: ^1.0.0, version: 1.2.0(peer@...) }
            "importers" if indent == 6 && t.ends_with(':') => (dep, range) = (key.to_string(), String::new()),
            "importers" if indent == 8 => {
                if let Some(r) = t.strip_prefix("specifier:") {
                    range = r.trim().trim_matches(['\'', '"']).to_string();
                } else if let Some(v) = t.strip_prefix("version:") {
                    let v = v.trim().trim_matches(['\'', '"']);
                    let v = v.split('(').next().unwrap_or(v);
                    if !dep.is_empty() && !v.starts_with("link:") {
                        out.push((dep.clone(), range.clone(), v.to_string()));
                    }
                }
            }
            // packages: /name/1.0.0 (v5), /name@1.0.0 (v6), name@1.0.0 (v9), each maybe followed by (peers)
            "packages" if indent == 2 && t.ends_with(':') => {
                let k = key.trim_start_matches('/');
                let k = k.split('(').next().unwrap_or(k);
                let split = split_spec(k).or_else(|| k.rsplit_once('/').map(|(n, v)| (n.to_string(), v.to_string())));
                if let Some((n, v)) = split {
                    out.push((n, String::new(), v));
                }
            }
            _ => {}
        }
    }
    out
}

/// One version per npm package: the newest version that a range declared in the project's package.json files
/// resolved to; for a package the project doesn't declare (a dependency's dependency), the newest locked version.
fn npm_lock_versions(locked: &[(String, String, String)], declared: &[(String, String)]) -> HashMap<String, String> {
    use std::cmp::Ordering;
    let newer = |a: &str, b: &str| crate::deps::go_version_cmp(a, b) == Ordering::Greater;
    let mut by_range: HashMap<(&str, &str), &str> = HashMap::new();
    let mut newest: HashMap<&str, &str> = HashMap::new();
    for (n, r, v) in locked {
        by_range.insert((n, r), v);
        let e = newest.entry(n.as_str()).or_insert(v.as_str());
        if newer(v, e) {
            *e = v;
        }
    }
    let mut out: HashMap<String, String> = HashMap::new();
    for (n, r) in declared {
        let Some(v) = by_range.get(&(n.as_str(), r.as_str())) else { continue };
        let e = out.entry(n.clone()).or_insert_with(|| v.to_string());
        if newer(v, e) {
            *e = v.to_string();
        }
    }
    for (n, v) in newest {
        out.entry(n.to_string()).or_insert_with(|| v.to_string());
    }
    out
}

/// A version from a lockfile or a registry: 1.2.3, v1.2.3-rc.1+meta, 2024.1.post2, latest.
fn version_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 128 && v.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_versions_from_a_repository_cannot_leave_the_cache() {
        for ok in ["1.0.0", "v1.30.0", "2.0.0-rc.1+build.5", "2024.1.post2", "latest", "v0.0.0-20240101000000-abcdef123456"] {
            assert!(version_ok(ok), "{ok}");
        }
        for bad in ["1.0.0?/../../../T", "../x", "1.0.0/..", "v1.0.0.zip?/../..", "", ".1", "1.0\\..\\x", "1.0#x"] {
            assert!(!version_ok(bad), "{bad}");
        }
        assert!(npm_name_ok("@aws-sdk/client-s3") && npm_name_ok("lodash.get"));
        for bad in ["..", "../x", "@scope/../x", "@scope", "a/b", "x?y"] {
            assert!(!npm_name_ok(bad), "{bad}");
        }
        assert!(go_module_ok("github.com/aws/aws-sdk-go-v2/service/sqs"));
        assert!(!go_module_ok("github.com/../../etc") && !go_module_ok("github.com//x"));
    }

    #[test]
    fn yarn_and_pnpm_lockfiles_give_the_declared_versions() {
        let yarn = r#"# yarn lockfile v1


"@scope/a@^1.0.0", "@scope/a@^1.1.0":
  version "1.2.0"

"@scope/a@^2.0.0":
  version "2.0.1"

io-ts@2.1.3, "io-ts@npm:@bitgo-forks/io-ts@2.1.4":
  version "2.1.4"

deep@^3.0.0:
  version "3.0.0"

deep@^3.1.0:
  version "3.4.0"
"#;
        let berry = "\"left-pad@npm:^1.3.0\":\n  version: 1.3.0\n  resolution: \"left-pad@npm:1.3.0\"\n";
        let pnpm = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      axios:\n        specifier: ^1.6.0\n        version: 1.7.2(debug@4.3.4)\n      local-lib:\n        specifier: workspace:*\n        version: link:packages/lib\n\npackages:\n\n  axios@1.7.2:\n    resolution: {integrity: sha512-x}\n\n  '@types/node@20.1.0':\n    resolution: {integrity: sha512-y}\n\n  /follow-redirects/1.15.0:\n    resolution: {integrity: sha512-z}\n";
        let mut locked = yarn_lock(yarn);
        locked.extend(yarn_lock(berry));
        locked.extend(pnpm_lock(pnpm));
        let declared = vec![("@scope/a".to_string(), "^1.1.0".to_string()), ("io-ts".to_string(), "@bitgo-forks/io-ts@2.1.4".to_string()),
            ("left-pad".to_string(), "^1.3.0".to_string()), ("axios".to_string(), "^1.6.0".to_string())];
        let v = npm_lock_versions(&locked, &declared);
        // declared: the version its range resolved to, not the newest one locked
        assert_eq!(v["@scope/a"], "1.2.0");
        assert_eq!(v["io-ts"], "2.1.4");
        assert_eq!(v["left-pad"], "1.3.0");
        assert_eq!(v["axios"], "1.7.2");
        // not declared (a dependency's dependency): the newest locked, compared as versions
        assert_eq!(v["deep"], "3.4.0");
        assert_eq!(v["@types/node"], "20.1.0");
        assert_eq!(v["follow-redirects"], "1.15.0");
        assert!(!v.contains_key("local-lib"), "a workspace link is not a registry package");
        assert_eq!(split_spec(""), None);
    }

    #[test]
    fn unpacking_stops_at_the_size_limit() {
        // a zip whose one entry is larger than the limit allows
        let mut buf = std::io::Cursor::new(vec![]);
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            w.start_file("big.bin", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            let chunk = vec![0u8; 1 << 20];
            for _ in 0..(MAX_UNPACKED >> 20) + 2 {
                std::io::Write::write_all(&mut w, &chunk).unwrap();
            }
            w.finish().unwrap();
        }
        let dir = std::env::temp_dir().join(format!("egresslens-bomb-{}", std::process::id()));
        let r = unpack_zip(buf.get_ref(), &dir, false);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_err(), "a zip larger than the limit must not unpack");
    }
}
