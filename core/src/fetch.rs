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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const MAX_DOWNLOAD: u64 = 60 * 1024 * 1024;
const MAX_FETCHES: usize = 400;

pub struct Fetcher {
    dir: PathBuf,
    agent: ureq::Agent,
    npm_versions: HashMap<String, String>,
    py_versions: HashMap<String, String>, // normalised dist name -> version
    py_declared: Vec<String>,             // normalised declared dist names, to map import names
    go_versions: HashMap<String, String>,
    count: AtomicUsize,
    pub log: Mutex<Vec<String>>,
}

fn norm(s: &str) -> String {
    s.to_ascii_lowercase().replace(['_', '.'], "-")
}

impl Fetcher {
    pub fn new(root: &Path, cache_root: &Path) -> Fetcher {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(60))
            .user_agent("egresslens (package source fetch)").build();
        let mut f = Fetcher { dir: cache_root.join("packages"), agent, npm_versions: HashMap::new(), py_versions: HashMap::new(),
            py_declared: vec![], go_versions: HashMap::new(), count: AtomicUsize::new(0), log: Mutex::new(vec![]) };
        f.read_locks(root);
        f
    }

    fn read_locks(&mut self, root: &Path) {
        let req = Regex::new(r"(?m)^\s*([A-Za-z0-9][A-Za-z0-9._-]*)\s*(?:\[[^\]]*\])?\s*(==\s*([^\s;#,]+))?").unwrap();
        let lockname = Regex::new(r#"(?m)^name\s*=\s*"([^"]+)"\s*\nversion\s*=\s*"([^"]+)""#).unwrap();
        for e in ignore::WalkBuilder::new(root).standard_filters(true).max_depth(Some(3)).build().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            if name == "package-lock.json" {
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
    }

    fn get(&self, url: &str) -> Option<Vec<u8>> {
        if self.count.fetch_add(1, Ordering::Relaxed) >= MAX_FETCHES {
            return None;
        }
        let resp = self.agent.get(url).call().ok()?;
        let mut buf = vec![];
        resp.into_reader().take(MAX_DOWNLOAD).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    fn note(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }

    pub fn fetch(&self, lang: Lang, pkg: &str) -> Option<Located> {
        match lang.ecosystem() {
            "npm" => self.npm(pkg),
            "pypi" => self.pypi(pkg),
            "go" => self.go(pkg),
            _ => None,
        }
    }

    fn npm(&self, name: &str) -> Option<Located> {
        let ver = self.npm_versions.get(name).cloned().unwrap_or_else(|| "latest".into());
        let dir = self.dir.join("npm").join(format!("{}@{}", name.replace('/', "__"), ver));
        if !dir.join("package/package.json").is_file() {
            let man: serde_json::Value = serde_json::from_slice(&self.get(&format!("https://registry.npmjs.org/{name}/{ver}"))?).ok()?;
            let tarball = man["dist"]["tarball"].as_str()?;
            let bytes = self.get(tarball)?;
            unpack_tgz(&bytes, &dir).ok()?;
            self.note(format!("npm {name}@{ver}"));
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
            let url = match &ver { Some(v) => format!("https://pypi.org/pypi/{dist}/{v}/json"), None => format!("https://pypi.org/pypi/{dist}/json") };
            let Some(info) = self.get(&url).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { continue };
            let version = info["info"]["version"].as_str().unwrap_or("0").to_string();
            let dir = self.dir.join("pypi").join(format!("{dist}@{version}"));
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
        let esc = go_escape(&module);
        let dir = self.dir.join("go").join(format!("{}@{}", esc.replace('/', "__"), ver));
        let root = dir.join(format!("{module}@{ver}"));
        if !root.is_dir() {
            let bytes = self.get(&format!("https://proxy.golang.org/{esc}/@v/{ver}.zip"))?;
            unpack_zip(&bytes, &dir, true).ok()?;
            self.note(format!("go {module}@{ver}"));
        }
        Some(go_located(&module, &root, &format!("fetched:{ver}")))
    }
}

/// .tgz -> dir; the tar crate refuses entries that escape the target directory.
fn unpack_tgz(bytes: &[u8], dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in ar.entries()? {
        let mut e = entry?;
        if e.header().entry_type().is_file() || e.header().entry_type().is_dir() {
            e.unpack_in(dir)?;
        }
    }
    Ok(())
}

/// .zip -> dir, only entries with safe relative names (`enclosed_name`).
fn unpack_zip(bytes: &[u8], dir: &Path, keep_prefix: bool) -> std::io::Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(std::io::Error::other)?;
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
        std::io::copy(&mut f, &mut w)?;
    }
    Ok(())
}
