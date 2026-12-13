//! The service catalog (data/services.json): which package, client argument or URL host means
//! which external service. Also builds the per-ecosystem prefilter tokens.

use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
struct RawService {
    name: String,
    category: String,
    about: String,
    #[serde(default)]
    packages: HashMap<String, Vec<String>>,
    #[serde(default)]
    hosts: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    /// optional: only symbols matching one of these count (an SDK that is both client and server)
    #[serde(default)]
    symbols: Vec<String>,
}

#[derive(Deserialize)]
struct RawCatalog {
    services: Vec<RawService>,
    network_clients: HashMap<String, Vec<String>>,
    /// inbound frameworks and test tools: their source contains client code (test clients), but
    /// using them doesn't make the project call out
    #[serde(default)]
    not_egress: HashMap<String, Vec<String>>,
}

pub struct Service {
    pub name: String,
    pub category: String,
    pub about: String,
    packages: HashMap<String, Vec<Regex>>,
    hosts: Vec<Regex>,
    args: Vec<Regex>,
    symbols: Vec<Regex>,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub service: String,
    pub category: String,
    pub about: String,
}

pub struct Catalog {
    services: Vec<Service>,
    clients: HashMap<String, Vec<Regex>>,
    not_egress: HashMap<String, Vec<Regex>>,
    pub tokens: HashMap<String, Vec<String>>, // ecosystem -> literal tokens for the prefilter
}

fn named(s: &Service, caps: Option<regex::Captures>) -> Hit {
    let mut name = s.name.clone();
    if let Some(c) = caps {
        if let Some(g) = c.get(1) {
            let part = g.as_str();
            // aws "s3" -> "S3", "sqs" -> "SQS", "dynamodb" -> "Dynamodb"
            let part = if part.len() <= 4 { part.to_ascii_uppercase() } else {
                let mut c = part.chars();
                c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
            };
            name = name.replace("\\1", &part);
        }
    }
    Hit { service: name, category: s.category.clone(), about: s.about.clone() }
}

/// Literal runs in a regex, as they would appear in an import or URL: "^google-genai$" ->
/// ["google-genai", "google_genai", "google.genai", "google/genai"]. Alternations are split.
fn literal_runs(rx: &str) -> Vec<String> {
    let mut out = vec![];
    let unescaped = rx.replace("\\.", "\u{1}").replace("\\/", "/");
    for alt in unescaped.split(['|', '(', ')', '[', ']', '?', '*', '+', '{', '}', '^', '$', '\\']) {
        let run: String = alt.chars().map(|c| if c == '\u{1}' { '.' } else { c }).collect::<String>().to_ascii_lowercase();
        let run = run.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '@'));
        if run.len() < 2 || run.contains("a-z") || run.contains("0-9")
            || !run.chars().all(|c| c.is_ascii_alphanumeric() || "-_./@:".contains(c)) {
            continue;
        }
        out.push(run.to_string());
        if run.contains('-') {
            for sep in ["_", ".", "/"] {
                out.push(run.replace('-', sep));
            }
        }
    }
    out
}

/// Prefilter tokens for a package/client pattern. Long runs match anywhere; short names (net, mcp, ky)
/// only as they would appear in an import statement of that ecosystem.
fn package_tokens(eco: &str, rx: &str) -> Vec<String> {
    let mut out = vec![];
    for run in literal_runs(rx) {
        let bare = run.trim_matches('.');
        if bare.len() >= 4 {
            out.push(bare.to_string());
        } else if !bare.is_empty() {
            match eco {
                "npm" => for q in ["'", "\""] {
                    for pre in ["", "node:"] {
                        out.push(format!("{q}{pre}{bare}{q}"));
                        out.push(format!("{q}{pre}{bare}/"));
                    }
                },
                "pypi" => {
                    out.push(format!("import {bare}"));
                    out.push(format!("from {bare}"));
                }
                "go" => {
                    out.push(format!("\"{bare}\""));
                    out.push(format!("\"{bare}/"));
                    out.push(format!("/{bare}\""));
                }
                _ => out.push(bare.to_string()),
            }
        }
    }
    out
}

/// Prefilter tokens for a host pattern: fragments that carry a brand ("discord", "fal.", "sentry.io"),
/// never a bare TLD ("com", "net", "app") which would match nearly every file.
fn host_tokens(rx: &str) -> Vec<String> {
    const TLDS: &[&str] = &["com", "net", "org", "io", "ai", "dev", "app", "run", "co", "media", "cloud", "eu", "us", "www", "api"];
    literal_runs(rx)
        .into_iter()
        .filter(|r| !r.contains("a-z") && !r.contains("0-9"))
        .filter(|r| {
            let segs: Vec<&str> = r.split('.').filter(|x| !x.is_empty()).collect();
            let brand = segs.iter().any(|x| x.len() >= 3 && !TLDS.contains(x));
            brand && (r.contains('.') || r.len() >= 6)
        })
        .collect()
}

impl Catalog {
    pub fn load(json: &str) -> Catalog {
        let raw: RawCatalog = serde_json::from_str(json).expect("services.json is invalid");
        let mut tokens: HashMap<String, HashSet<String>> = HashMap::new();
        let mut services = Vec::new();
        for s in raw.services {
            let mut packages = HashMap::new();
            for (eco, rxs) in &s.packages {
                let mut v = Vec::new();
                for rx in rxs {
                    v.push(Regex::new(rx).unwrap_or_else(|e| panic!("bad regex {rx}: {e}")));
                    tokens.entry(eco.clone()).or_default().extend(package_tokens(eco, rx));
                }
                packages.insert(eco.clone(), v);
            }
            for rx in &s.args {
                tokens.entry("pypi".into()).or_default().extend(package_tokens("pypi", rx));
            }
            // a service host in a URL literal is worth parsing for, in every language
            for rx in &s.hosts {
                for w in host_tokens(rx) {
                    for eco in ["pypi", "npm", "go"] {
                        tokens.entry(eco.into()).or_default().insert(w.clone());
                    }
                }
            }
            services.push(Service {
                name: s.name,
                category: s.category,
                about: s.about,
                packages,
                hosts: s.hosts.iter().map(|r| Regex::new(r).unwrap()).collect(),
                args: s.args.iter().map(|r| Regex::new(r).unwrap()).collect(),
                symbols: s.symbols.iter().map(|r| Regex::new(r).unwrap()).collect(),
            });
        }
        let mut clients = HashMap::new();
        for (eco, rxs) in raw.network_clients {
            for rx in &rxs {
                tokens.entry(eco.clone()).or_default().extend(package_tokens(&eco, rx));
            }
            clients.insert(eco, rxs.iter().map(|r| Regex::new(r).unwrap()).collect());
        }
        // environment variables and language-level network globals, per ecosystem
        let extra: &[(&str, &[&str])] = &[
            ("pypi", &["environ", "getenv", "basesettings", "from os import environ", "urllib.request", "http.client"]),
            ("npm", &["process.env", "import.meta.env", "fetch(", "websocket(", "xmlhttprequest", "eventsource(", "sendbeacon",
                      "require(\"http", "require('http", "from \"http", "from 'http", "node:http",
                      "require(\"net", "require('net", "from \"net", "from 'net", "node:net"]),
            ("go", &["os.getenv", "os.lookupenv", "\"net/http\"", "\"net\""]),
        ];
        for (eco, ws) in extra {
            tokens.entry(eco.to_string()).or_default().extend(ws.iter().map(|w| w.to_string()));
        }
        // runs that appear in nearly every file would defeat the prefilter without adding detections
        let generic: HashSet<&str> = ["client", "clients", "service", "services", "core", "common", "http", "https",
            "python", "node", "golang", "github.com", "google", "azure", "cloud", "admin", "client-", "sdk-"].into_iter().collect();
        let tokens = tokens
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().filter(|w| !generic.contains(w.as_str())).collect()))
            .collect();
        let not_egress = raw.not_egress.iter()
            .map(|(e, rxs)| (e.clone(), rxs.iter().map(|r| Regex::new(r).unwrap()).collect())).collect();
        Catalog { services, clients, tokens, not_egress }
    }

    pub fn by_package(&self, eco: &str, candidates: &[String], symbol: &str) -> Option<Hit> {
        for s in &self.services {
            if !s.symbols.is_empty() && !s.symbols.iter().any(|r| r.is_match(symbol)) {
                continue;
            }
            if let Some(rxs) = s.packages.get(eco) {
                for c in candidates {
                    for rx in rxs {
                        if let Some(caps) = rx.captures(c) {
                            return Some(named(s, Some(caps)));
                        }
                    }
                }
            }
        }
        None
    }

    pub fn by_arg(&self, text: &str) -> Option<Hit> {
        for s in &self.services {
            for rx in &s.args {
                if let Some(caps) = rx.captures(text) {
                    return Some(named(s, Some(caps)));
                }
            }
        }
        None
    }

    pub fn by_host(&self, host: &str) -> Option<Hit> {
        for s in &self.services {
            if s.hosts.iter().any(|rx| rx.is_match(host)) {
                return Some(named(s, None));
            }
        }
        None
    }

    /// A catalog entry claims this package, even if this particular symbol was filtered out
    /// (e.g. the server half of the MCP SDK): the dependency scan must not re-add it.
    pub fn claims_package(&self, eco: &str, candidates: &[String]) -> bool {
        self.services.iter().any(|s| s.packages.get(eco).map(|rxs| rxs.iter().any(|r| candidates.iter().any(|c| r.is_match(c)))).unwrap_or(false))
    }

    pub fn is_not_egress(&self, eco: &str, name: &str) -> bool {
        self.not_egress.get(eco).map(|rxs| rxs.iter().any(|r| r.is_match(name))).unwrap_or(false)
    }

    pub fn is_client(&self, eco: &str, candidates: &[String]) -> bool {
        self.clients
            .get(eco)
            .map(|rxs| rxs.iter().any(|rx| candidates.iter().any(|c| rx.is_match(c))))
            .unwrap_or(false)
    }
}
