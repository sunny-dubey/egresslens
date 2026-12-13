//! One file in, its outbound network calls and environment-variable reads out.
//!
//! Syntax-level, no compiler: names are bound from imports and simple declarations
//! (`s = new Stripe(k)`, `c := s3.NewFromConfig(cfg)`, `self.client = httpx.AsyncClient()`),
//! every callee is normalised to a dotted chain, and the chain's head is resolved against those
//! bindings. A call through a generic HTTP client gets its service from URL literals: the call's
//! own argument first, then the same function, then the same file.

use crate::catalog::{Catalog, Hit};
use crate::lang::{Binding, Lang};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use tree_sitter::{Node, Parser};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CallSite {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub function: String,
    pub symbol: String,
    pub package: String,
    pub service: String,
    pub category: String,
    pub about: String,
    /// how the service was recognised: package | client argument | URL argument | URL in function |
    /// URL in file | URL literal | unknown destination
    pub via: String,
    /// "call": the line talks to the service; "client setup": it creates the client/request object
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnvRead {
    pub name: String,
    pub line: usize,
    pub function: String,
    pub via: String,
    /// the code supplies a fallback (getenv("X", "d"), process.env.X ?? "d", a settings field with a default):
    /// a newcomer doesn't have to set it to get started
    #[serde(default)]
    pub default: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FileResult {
    pub path: String,
    pub lang: String,
    pub calls: Vec<CallSite>,
    pub env: Vec<EnvRead>,
    /// calls into third-party packages the catalog doesn't know; the dependency scan decides
    /// whether those packages make network calls
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown: Vec<UnknownCall>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UnknownCall {
    /// import path the call goes through ("daytona", "agno.agent", "github.com/x/y/z", "@acme/sdk")
    pub spec: String,
    /// what is called inside the package ("PyJWKClient.get_signing_key", "array")
    #[serde(default)]
    pub inner: String,
    pub site: CallSite,
}

pub const UNKNOWN: &str = "HTTP / network (destination not in code)";

struct Scope {
    name: String,
    bindings: HashMap<String, Binding>,
}

struct Pending {
    site: CallSite,
    func_key: usize,
}

struct Walker<'a> {
    local_roots: &'a std::collections::HashSet<String>,
    go_modules: &'a [String],
    src: &'a [u8],
    lang: Lang,
    cat: &'a Catalog,
    stack: Vec<Scope>,
    func_ids: Vec<usize>,
    next_func: usize,
    calls: Vec<CallSite>,
    pending: Vec<Pending>,
    urls_by_func: HashMap<usize, Vec<(String, usize, usize)>>, // host, line, col
    claimed: HashMap<usize, HashSet<String>>,                   // hosts already used by a call's own argument
    funcs_with_calls: HashSet<usize>,
    func_names: HashMap<usize, String>,
    env: Vec<EnvRead>,
    unknown: Vec<UnknownCall>,
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// `new OkHttpClient().newCall` -> `OkHttpClient.newCall`; `await self.client.get` -> `this.client.get`
pub fn norm_chain(s: &str) -> String {
    static WS: OnceLock<Regex> = OnceLock::new();
    static ARGS: OnceLock<Regex> = OnceLock::new();
    static GEN: OnceLock<Regex> = OnceLock::new();
    static NEW: OnceLock<Regex> = OnceLock::new();
    static IDX: OnceLock<Regex> = OnceLock::new();
    static BRACES: OnceLock<Regex> = OnceLock::new();
    let mut s = rx(&WS, r"\s+").replace_all(s, "").into_owned();
    for _ in 0..6 {
        let s2 = rx(&ARGS, r"\([^()]*\)").replace_all(&s, "").into_owned();
        let s2 = rx(&BRACES, r"\{[^{}]*\}").replace_all(&s2, "").into_owned();
        let s2 = rx(&GEN, r"<[^<>()]*>").replace_all(&s2, "").into_owned();
        if s2 == s {
            break;
        }
        s = s2;
    }
    let s = s.replace("?.", ".").replace("!.", ".").replace("->", ".").replace("::", ".");
    let s = rx(&NEW, r"(^|\.)(new|await)([A-Za-z_$])").replace_all(&s, "$1$3").into_owned();
    let s = rx(&IDX, r"\[[^\]]*\]").replace_all(&s, "").into_owned();
    let s = if let Some(r) = s.strip_prefix("self.") { format!("this.{r}") } else { s };
    s.trim_matches('.').to_string()
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#', '"', '\'', '`', '$', '{']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') || host.starts_with('.') || host.ends_with('.') {
        return None; // format strings, templates
    }
    if host.is_empty() || !host.contains('.') || host == "localhost" || host.starts_with("127.") || host.starts_with("0.0.0.0")
        || host.ends_with("example.com") || host == "www.w3.org" || host.ends_with("schemas.microsoft.com") {
        return None;
    }
    Some(host)
}

fn host_hit(h: &str) -> Hit {
    if h.ends_with(".svc") || h.contains(".svc.") || h.ends_with(".local") || h.ends_with(".internal") || h.ends_with(".cluster.local") {
        return Hit { service: h.to_string(), category: "internal service".into(),
            about: "A service inside the same cluster or private network.".into() };
    }
    Hit { service: h.to_string(), category: "HTTP API".into(), about: "An HTTP API called directly by URL.".into() }
}

fn python_stdlib() -> &'static HashSet<&'static str> {
    static S: OnceLock<HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| include_str!("../data/python_stdlib.txt").lines().collect())
}

const NODE_BUILTINS: &[&str] = &["assert", "buffer", "child_process", "cluster", "crypto", "dgram", "dns", "events", "fs",
    "fs/promises", "http", "http2", "https", "net", "os", "path", "process", "querystring", "readline", "stream", "tls",
    "url", "util", "worker_threads", "zlib", "timers", "string_decoder", "v8", "vm", "perf_hooks", "async_hooks"];

fn is_stdlib(lang: Lang, spec: &str) -> bool {
    if spec.starts_with("<global>") {
        return true;
    }
    match lang {
        Lang::Python => python_stdlib().contains(spec.split('.').next().unwrap_or("")),
        Lang::Go => !spec.split('/').next().unwrap_or("").contains('.'),
        _ => spec.starts_with("node:") || NODE_BUILTINS.contains(&spec),
    }
}

fn norm_pkg(s: &str) -> String {
    s.replace(['_', '.'], "-").to_ascii_lowercase()
}

/// Package-name candidates to match against the catalog, most specific first.
fn candidates(lang: Lang, spec: &str) -> Vec<String> {
    match lang {
        Lang::Python => {
            let segs: Vec<&str> = spec.split('.').collect();
            let mut v: Vec<String> = (1..=segs.len().min(3)).rev().map(|k| norm_pkg(&segs[..k].join("."))).collect();
            v.push(spec.to_string());
            v
        }
        Lang::Go => {
            let segs: Vec<&str> = spec.split('/').collect();
            let mut v = vec![spec.to_string()];
            if segs.len() > 3 {
                v.push(segs[..3].join("/"));
            }
            v
        }
        _ => {
            let pkg = if spec.starts_with('@') { spec.splitn(3, '/').take(2).collect::<Vec<_>>().join("/") } else {
                spec.split('/').next().unwrap_or(spec).to_string()
            };
            vec![pkg, spec.to_string()]
        }
    }
}

impl<'a> Walker<'a> {
    fn text(&self, n: Node) -> &'a str {
        std::str::from_utf8(&self.src[n.byte_range()]).unwrap_or("")
    }

    fn func_name(&self) -> String {
        let names: Vec<&str> = self.stack.iter().skip(1).map(|s| s.name.as_str()).collect();
        if names.is_empty() { "<module>".into() } else { names.join(".") }
    }

    fn lookup(&self, key: &str) -> Option<&Binding> {
        self.stack.iter().rev().find_map(|s| s.bindings.get(key))
    }

    fn resolve(&self, chain: &str) -> Option<(Binding, Vec<String>)> {
        let segs: Vec<&str> = chain.split('.').collect();
        for k in (1..=segs.len()).rev() {
            if let Some(b) = self.lookup(&segs[..k].join(".")) {
                return Some((b.clone(), segs[k..].iter().map(|s| s.to_string()).collect()));
            }
        }
        for (g, spec) in self.lang.globals() {
            if chain == *g {
                return Some((Binding { spec: spec.to_string(), member: String::new(), arg: None, host: None }, vec![]));
            }
        }
        None
    }

    fn def_name(&self, n: Node) -> Option<String> {
        let k = n.kind();
        if k == "method_declaration" && self.lang == Lang::Go {
            let recv = n.child_by_field_name("receiver").map(|r| self.text(r)).unwrap_or("");
            let ty = recv.trim_matches(|c| c == '(' || c == ')').split_whitespace().last().unwrap_or("").trim_start_matches('*');
            let ty = ty.split('[').next().unwrap_or(ty);
            let name = n.child_by_field_name("name").map(|x| self.text(x)).unwrap_or("");
            return Some(if ty.is_empty() { name.to_string() } else { format!("{ty}.{name}") });
        }
        if let Some(name) = n.child_by_field_name("name") {
            return Some(self.text(name).to_string());
        }
        if matches!(k, "arrow_function" | "function_expression" | "function") {
            let p = n.parent()?;
            return match p.kind() {
                "variable_declarator" => p.child_by_field_name("name").map(|x| self.text(x).to_string()),
                "pair" => p.child_by_field_name("key").map(|x| self.text(x).to_string()),
                "public_field_definition" | "field_definition" => {
                    p.child_by_field_name("name").or_else(|| p.child_by_field_name("property")).map(|x| self.text(x).to_string())
                }
                "assignment_expression" => {
                    p.child_by_field_name("left").map(|x| self.text(x).rsplit('.').next().unwrap_or("").to_string())
                }
                _ => None,
            };
        }
        None
    }

    /// A host from a URL literal in any of the call's arguments (Go: NewRequest("POST", "https://...")).
    fn url_arg(&self, call: Node) -> Option<String> {
        let args = call.child_by_field_name("arguments")?;
        let mut cur = args.walk();
        for a in args.named_children(&mut cur).take(4) {
            let a = if a.kind() == "keyword_argument" { a.child_by_field_name("value")? } else { a };
            if self.lang.string_kinds().contains(&a.kind()) {
                let t = self.text(a);
                if let Some(i) = t.find("://") {
                    let start = t[..i].rfind(|c: char| !c.is_ascii_alphabetic()).map(|j| j + 1).unwrap_or(0);
                    if let Some(h) = host_of(&t[start..]) {
                        return Some(h);
                    }
                }
            }
        }
        None
    }

    /// An argument that is a variable bound to a request carrying a URL host: client.Do(req)
    fn arg_binding_host(&self, call: Node) -> Option<String> {
        let args = call.child_by_field_name("arguments")?;
        let mut cur = args.walk();
        let found = args.named_children(&mut cur).take(4)
            .filter(|a| a.kind() == "identifier")
            .find_map(|a| self.lookup(self.text(a)).and_then(|b| b.host.clone()));
        found
    }

    fn first_string_arg(&self, call: Node) -> Option<String> {
        let args = call.child_by_field_name("arguments")?;
        let mut cur = args.walk();
        let first = args.named_children(&mut cur).next()?;
        let first = if first.kind() == "keyword_argument" { return None } else { first };
        if self.lang.string_kinds().contains(&first.kind()) {
            let t = self.text(first);
            let t = t.trim_start_matches(|c: char| c.is_ascii_alphabetic() && c != '"' && c != '\'');
            return Some(t.trim_matches(|c| c == '"' || c == '\'' || c == '`').to_string());
        }
        None
    }

    fn visit(&mut self, n: Node) {
        let k = n.kind();
        let lang = self.lang;
        if lang.import_kinds().contains(&k) {
            for (local, b) in lang.parse_import(self.text(n)) {
                if let Some(l) = local {
                    let i = if lang == Lang::Python { self.stack.len() - 1 } else { 0 };
                    self.stack[i].bindings.insert(l, b);
                }
            }
            return;
        }
        let is_class = lang.class_kinds().contains(&k);
        if is_class || lang.function_kinds().contains(&k) {
            if let Some(name) = self.def_name(n) {
                if is_class && lang == Lang::Python {
                    self.settings_class(n, &name);
                }
                self.stack.push(Scope { name, bindings: HashMap::new() });
                if !is_class {
                    self.next_func += 1;
                    self.func_ids.push(self.next_func);
                    self.func_names.insert(self.next_func, self.func_name());
                }
                let mut cur = n.walk();
                let kids: Vec<Node> = n.children(&mut cur).collect();
                for c in kids {
                    self.visit(c);
                }
                if !is_class {
                    self.func_ids.pop();
                }
                self.stack.pop();
                return;
            }
        }
        if let Some((_, nf, tf)) = lang.param_kinds().iter().find(|(pk, _, _)| *pk == k) {
            self.bind_param(n, nf, tf);
            if k != "public_field_definition" {
                return;
            }
        }
        if lang.decl_kinds().contains(&k) {
            self.visit_children(n);
            self.bind_decl(n);
            return;
        }
        if lang.call_kinds().contains(&k) {
            self.handle_call(n);
        } else if lang.string_kinds().contains(&k) {
            let t = self.text(n);
            if t.contains("://") {
                static URL: OnceLock<Regex> = OnceLock::new();
                if let Some(m) = rx(&URL, r#"https?://[^\s'"`)]+"#).find(t) {
                    if let Some(h) = host_of(m.as_str()) {
                        let key = *self.func_ids.last().unwrap_or(&0);
                        let p = n.start_position();
                        self.urls_by_func.entry(key).or_default().push((h, p.row + 1, p.column));
                    }
                }
            }
            if k == "template_string" {
                self.visit_children(n); // `${process.env.API_BASE}/rates` and calls inside substitutions
            }
            return;
        } else if lang.is_js() && (k == "member_expression" || k == "subscript_expression") {
            static ENV: OnceLock<Regex> = OnceLock::new();
            let t = self.text(n);
            if t.len() < 120 {
                if let Some(c) = rx(&ENV, r#"^(?:process\.env|import\.meta\.env)(?:\.([A-Za-z_][\w]*)|\[\s*['"]([^'"]+)['"]\s*\])$"#).captures(t) {
                    let name = c.get(1).or(c.get(2)).unwrap().as_str().to_string();
                    let via = if t.starts_with("import.meta") { "import.meta.env" } else { "process.env" };
                    let default = n.parent().map(|p| {
                        p.kind() == "binary_expression" && p.child_by_field_name("left").map(|l| l.id()) == Some(n.id())
                            && matches!(p.child_by_field_name("operator").map(|o| self.text(o)), Some("??") | Some("||"))
                    }).unwrap_or(false);
                    self.env.push(EnvRead { name, line: n.start_position().row + 1, function: self.func_name(), via: via.into(), default });
                    return;
                }
            }
        } else if lang == Lang::Python && k == "subscript" {
            if let (Some(v), Some(idx)) = (n.child_by_field_name("value"), n.child_by_field_name("subscript")) {
                let chain = norm_chain(self.text(v));
                if let Some((b, rest)) = self.resolve(&chain) {
                    let sym = join_symbol(&b, &rest);
                    if sym == "os.environ" && self.lang.string_kinds().contains(&idx.kind()) {
                        let name = self.text(idx).trim_matches(|c| c == '"' || c == '\'').to_string();
                        self.env.push(EnvRead { name, line: n.start_position().row + 1, function: self.func_name(), via: "os.environ".into(), default: false });
                    }
                }
            }
        }
        self.visit_children(n);
    }

    fn visit_children(&mut self, n: Node) {
        let mut cur = n.walk();
        let kids: Vec<Node> = n.children(&mut cur).collect();
        for c in kids {
            self.visit(c);
        }
    }

    /// pydantic BaseSettings: every annotated field is read from an environment variable.
    fn settings_class(&mut self, n: Node, name: &str) {
        let supers = n.child_by_field_name("superclasses").map(|s| self.text(s)).unwrap_or("");
        if !supers.contains("BaseSettings") {
            return;
        }
        let Some(body) = n.child_by_field_name("body") else { return };
        let mut cur = body.walk();
        for stmt in body.named_children(&mut cur) {
            let mut c2 = stmt.walk();
            for a in stmt.named_children(&mut c2) {
                if a.kind() == "assignment" && a.child_by_field_name("type").is_some() {
                    if let Some(left) = a.child_by_field_name("left") {
                        let field = self.text(left);
                        if field.chars().all(|c| c.is_alphanumeric() || c == '_') && !field.starts_with('_') {
                            let default = a.child_by_field_name("right").is_some();
                            self.env.push(EnvRead { name: field.to_ascii_uppercase(), line: a.start_position().row + 1,
                                function: name.to_string(), via: "settings field".into(), default });
                        }
                    }
                }
            }
        }
    }

    fn callee(&self, n: Node) -> Option<String> {
        let f = n.child_by_field_name("function").or_else(|| n.child_by_field_name("constructor"))?;
        let t = self.text(f);
        if t.len() > 200 {
            return None;
        }
        Some(norm_chain(t))
    }

    fn handle_call(&mut self, n: Node) {
        let Some(chain) = self.callee(n) else { return };
        if chain.is_empty() {
            return;
        }
        let Some((b, rest)) = self.resolve(&chain) else { return };
        let symbol = join_symbol(&b, &rest);
        let arg = self.first_string_arg(n);
        let line = n.start_position().row + 1;
        let func = self.func_name();
        // environment variables
        if matches!(symbol.as_str(), "os.getenv" | "os.environ.get" | "os.environ.setdefault" | "os.Getenv" | "os.LookupEnv")
 {
            if let Some(a) = &arg {
                let nargs = n.child_by_field_name("arguments").map(|x| x.named_child_count()).unwrap_or(0);
                let default = nargs >= 2 || symbol == "os.LookupEnv";
                self.env.push(EnvRead { name: a.clone(), line, function: func, via: symbol.clone(), default });
            }
            return;
        }
        let lang = self.lang;
        let eco = lang.ecosystem();
        let middle: Vec<&str> = b.member.split('.').chain(rest.iter().take(rest.len().saturating_sub(1)).map(|s| s.as_str())).collect();
        let through_data = middle.iter().any(|r| NON_CLIENT_ATTRS.contains(&r.to_ascii_lowercase().as_str()));
        let last_lower = symbol.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if LIFECYCLE.contains(&last_lower.as_str()) || (through_data && !rest.is_empty()) {
            return;
        }
        if self.local_roots.contains(b.spec.split(['.', '/']).next().unwrap_or("")) && lang == Lang::Python {
            return; // the project's own package
        }
        if lang == Lang::Go && self.go_modules.iter().any(|m| b.spec == *m || b.spec.starts_with(&format!("{m}/"))) {
            return;
        }
        if lang.is_js() && (b.spec.starts_with('.') || b.spec.starts_with('/') || b.spec.starts_with("@/") || b.spec.starts_with("~/")) {
            return;
        }
        // an object returned by an earlier request (resp = client.get(...); resp.json(); ag = agents.get(); ag.get())
        let from_response = b.member.split('.').any(|m| SEND_VERBS.contains(&m.to_ascii_lowercase().as_str())) && !rest.is_empty();
        if from_response {
            return;
        }

        let std = is_stdlib(lang, &b.spec);
        // `from google import genai` -> look up "google.genai", not "google"
        let spec_full = match b.member.split('.').next() {
            Some(m) if lang == Lang::Python && !m.is_empty() && m.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false)
                && m != "default" => format!("{}.{}", b.spec, m),
            _ => b.spec.clone(),
        };
        let cands = if b.spec.starts_with("<global>") { vec![b.spec.clone()] } else { candidates(lang, &spec_full) };
        let s = n.start_position();
        let e = n.end_position();
        let mk = |hit: &Hit, via: &str, pkg: &str| CallSite {
            line, col: s.column, end_line: e.row + 1, end_col: e.column, function: func.clone(), symbol: symbol.clone(),
            package: pkg.to_string(), service: hit.service.clone(), category: hit.category.clone(), about: hit.about.clone(),
            via: via.to_string(), kind: String::new(),
        };
        let pkg = cands.first().cloned().unwrap_or_default();
        let setup = is_setup(n, &symbol, &rest, lang);
        let mk = |hit: &Hit, via: &str, pkg: &str| {
            let mut c = mk(hit, via, pkg);
            c.kind = if setup { "client setup".into() } else { "call".into() };
            c
        };
        if lang == Lang::Python {
            let ctor = [b.spec.as_str(), b.member.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(".");
            let probe = match (&arg, &b.arg) {
                (Some(a), _) => Some(format!("{symbol}|{a}")),
                (None, Some(a)) => Some(format!("{ctor}|{a}")),
                _ => None,
            };
            if let Some(hit) = probe.and_then(|p| self.cat.by_arg(&p)) {
                self.push(mk(&hit, "client argument", &pkg));
                return;
            }
        }
        let is_client = self.cat.is_client(eco, &cands);
        let data_type = symbol.split('.').any(|s| DATA_NAMESPACES.contains(&s.to_ascii_lowercase().as_str()));
        if !std && !data_type {
            if let Some(hit) = self.cat.by_package(eco, &cands, &symbol).filter(|_| sdk_object_ok(&b, &rest, &symbol, &pkg)) {
                self.push(mk(&hit, "package", &pkg));
                return;
            }
        }
        // generic clients (net/http, http, requests, axios...) also hold server-side and helper functions:
        // count only calls that send something, plus client setup
        // ...and only on the client itself: not resp.headers.get(), req.Header.Get(), or an object that
        // came back from an earlier request (resp = client.get(...); resp.json())
        let sends = setup || {
            let last = symbol.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            SEND_VERBS.contains(&last.as_str()) || (b.spec.starts_with("<global>") && rest.is_empty())
        };
        if is_client && sends {
            if let Some(h) = self.url_arg(n) {
                let key = *self.func_ids.last().unwrap_or(&0);
                self.claimed.entry(key).or_default().insert(h.clone());
                let hit = self.cat.by_host(&h).unwrap_or_else(|| host_hit(&h));
                self.push(mk(&hit, "URL argument", &pkg));
                return;
            }
            if let Some(h) = self.arg_binding_host(n).or(b.host.clone()) {
                let hit = self.cat.by_host(&h).unwrap_or_else(|| host_hit(&h));
                self.push(mk(&hit, "request object", &pkg));
                return;
            }
            let site = mk(&Hit { service: UNKNOWN.into(), category: "network client".into(),
                about: "A generic HTTP/network client; the destination is built at runtime.".into() }, "unknown destination", &pkg);
            let key = *self.func_ids.last().unwrap_or(&0);
            self.funcs_with_calls.insert(key);
            self.pending.push(Pending { site, func_key: key });
            return;
        }
        // a third-party package the catalog doesn't know: keep it for the dependency scan
        if !std && !is_client && !data_type && !b.spec.starts_with("<global>") && !self.cat.claims_package(eco, &cands)
            && sdk_object_ok(&b, &rest, &symbol, &pkg) {
            let site = mk(&Hit { service: String::new(), category: String::new(), about: String::new() }, "dependency scan", &pkg);
            // the symbol path inside the package, for symbol-level verdicts: PyJWKClient.fetch_data
            let inner = symbol.strip_prefix(&format!("{}.", b.spec)).unwrap_or("").to_string();
            self.unknown.push(UnknownCall { spec: spec_full.clone(), inner, site });
        }
    }

    fn push(&mut self, site: CallSite) {
        self.funcs_with_calls.insert(*self.func_ids.last().unwrap_or(&0));
        self.calls.push(site);
    }

    fn bind_decl(&mut self, n: Node) {
        let k = n.kind();
        let (name, val) = match k {
            "short_var_declaration" | "assignment_statement" => {
                let l = n.child_by_field_name("left").and_then(|l| l.named_child(0));
                let r = n.child_by_field_name("right").and_then(|r| r.named_child(0));
                (l, r)
            }
            "var_spec" => (n.child_by_field_name("name"), n.child_by_field_name("value").and_then(|v| v.named_child(0))),
            "as_pattern" => (n.child_by_field_name("alias").or_else(|| n.named_child(1)), n.named_child(0)),
            "with_item" => return,
            _ => (
                n.child_by_field_name("name").or_else(|| n.child_by_field_name("left")).or_else(|| n.child_by_field_name("property")),
                n.child_by_field_name("value").or_else(|| n.child_by_field_name("right")),
            ),
        };
        let (Some(name), Some(val)) = (name, val) else { return };
        let vt = self.text(val);
        // const x = require("pkg") / const { a } = require("pkg")
        if self.lang.is_js() {
            static REQ: OnceLock<Regex> = OnceLock::new();
            if let Some(c) = rx(&REQ, r#"^\s*(?:await\s+)?require\(\s*['"]([^'"]+)['"]\s*\)"#).captures(vt) {
                let src = c[1].to_string();
                if name.kind() == "object_pattern" {
                    static PROP: OnceLock<Regex> = OnceLock::new();
                    let props: Vec<(String, String)> = rx(&PROP, r"([\w$]+)\s*(?::\s*([\w$]+))?").captures_iter(self.text(name))
                        .map(|p| (p[1].to_string(), p.get(2).map(|x| x.as_str().to_string()).unwrap_or_else(|| p[1].to_string())))
                        .collect();
                    for (member, local) in props {
                        self.bind(&local, Binding { spec: src.clone(), member, arg: None, host: None });
                    }
                } else {
                    let key = norm_chain(self.text(name));
                    self.bind(&key, Binding { spec: src, member: String::new(), arg: None, host: None });
                }
                return;
            }
        }
        if vt.len() > 300 {
            return;
        }
        let mut key = norm_chain(self.text(name));
        if matches!(k, "public_field_definition" | "field_definition") && !key.starts_with("this.") {
            key = format!("this.{key}");
        }
        if key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
            return;
        }
        let mut v = val;
        while matches!(v.kind(), "await_expression" | "await" | "parenthesized_expression") {
            match v.named_child(v.named_child_count().saturating_sub(1)) {
                Some(c) => v = c,
                None => break,
            }
        }
        let is_call = self.lang.call_kinds().contains(&v.kind());
        let chain = if is_call { self.callee(v) } else { Some(norm_chain(self.text(v))) };
        let arg = if is_call { self.first_string_arg(v) } else { None };
        if let Some(chain) = chain {
            if let Some((b, rest)) = self.resolve(&chain) {
                let member = [b.member.as_str()].into_iter().filter(|m| !m.is_empty() && *m != "default")
                    .map(|m| m.to_string()).chain(rest).collect::<Vec<_>>().join(".");
                let arg = arg.or(b.arg);
                let host = if is_call { self.url_arg(v) } else { None }.or(b.host);
                self.bind(&key, Binding { spec: b.spec, member, arg, host });
            }
        }
    }

    fn bind_param(&mut self, n: Node, name_field: &str, type_field: &str) {
        let name = if name_field.is_empty() {
            let mut c = n.walk();
            let x = n.named_children(&mut c).find(|c| c.kind() == "identifier");
            x
        } else {
            n.child_by_field_name(name_field)
        };
        let (Some(name), Some(ty)) = (name, n.child_by_field_name(type_field)) else { return };
        let t = self.text(ty).trim_start_matches(':').trim().trim_start_matches('*').trim_start_matches('&');
        let t = t.split(['<', '[', '|', ' ']).next().unwrap_or("").trim_end_matches('?');
        if t.is_empty() || t.len() > 120 {
            return;
        }
        if let Some((b, rest)) = self.resolve(&norm_chain(t)) {
            let member = [b.member.as_str()].into_iter().filter(|m| !m.is_empty() && *m != "default")
                .map(|m| m.to_string()).chain(rest).collect::<Vec<_>>().join(".");
            let key = norm_chain(self.text(name));
            if !key.is_empty() {
                self.bind(&key, Binding { spec: b.spec, member, arg: b.arg, host: b.host });
            }
        }
    }

    fn bind(&mut self, key: &str, b: Binding) {
        // this.x / self.x belong to the enclosing class: bind them on the scope below the method
        let idx = if key.starts_with("this.") && self.stack.len() >= 3 { self.stack.len() - 2 } else { self.stack.len() - 1 };
        self.stack[idx].bindings.insert(key.to_string(), b);
    }

    fn finish(mut self, path: &str) -> FileResult {
        let pending = std::mem::take(&mut self.pending);
        for mut p in pending {
            let claimed = self.claimed.get(&p.func_key);
            let hosts: HashSet<&String> = self.urls_by_func.get(&p.func_key).map(|v| v.iter().map(|(h, _, _)| h)
                .filter(|h| claimed.map(|c| !c.contains(*h)).unwrap_or(true)).collect()).unwrap_or_default();
            let from_fn = if hosts.len() == 1 { hosts.into_iter().next().map(|h| (h.clone(), "URL in function")) } else { None };
            let found = from_fn;
            if let Some((h, via)) = found {
                let hit = self.cat.by_host(&h).unwrap_or_else(|| host_hit(&h));
                p.site.service = hit.service;
                p.site.category = hit.category;
                p.site.about = hit.about;
                p.site.via = via.into();
            }
            self.calls.push(p.site);
        }
        // a recognised service host in a function that makes no client call: the call goes through a project
        // wrapper, but the destination is still visible here
        for (key, hosts) in &self.urls_by_func {
            if self.funcs_with_calls.contains(key) {
                continue;
            }
            let mut seen = HashSet::new();
            for (h, line, col) in hosts {
                if let Some(hit) = self.cat.by_host(h) {
                    if seen.insert(hit.service.clone()) {
                        self.calls.push(CallSite { line: *line, col: *col, end_line: *line, end_col: *col + h.len(),
                            function: self.func_names.get(key).cloned().unwrap_or_else(|| "<module>".into()),
                            symbol: format!("<url {h}>"), package: String::new(), service: hit.service, category: hit.category,
                            about: hit.about, via: "URL literal".into(), kind: "reference".into() });
                    }
                }
            }
        }
        let rank = |k: &str| match k { "call" => 0, "client setup" => 1, _ => 2 };
        self.calls.sort_by_key(|c| (c.line, rank(&c.kind)));
        let mut seen = HashSet::new();
        self.calls.retain(|c| seen.insert((c.line, c.service.clone(), c.function.clone())));
        self.calls.sort_by_key(|c| (c.line, c.col));
        let mut seen_env = HashSet::new();
        self.env.retain(|e| seen_env.insert((e.name.clone(), e.line)));
        let mut seen_u = HashSet::new();
        self.unknown.retain(|u| seen_u.insert((u.site.line, u.spec.clone())));
        FileResult { path: path.to_string(), lang: self.lang.name().into(), calls: self.calls, env: self.env, unknown: self.unknown }
    }
}

/// Calls through a generic network client that actually send something.
const SEND_VERBS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options", "request", "send", "sendall",
    "fetch", "do", "roundtrip", "stream", "connect", "create_connection", "urlopen", "newcall", "execute", "exchange",
    "retrieve", "postform", "call", "invoke", "ws_connect", "websocket_connect", "dial", "dialcontext", "sendto",
    "getforobject", "postforobject", "getforentity", "postforentity", "getjson", "postjson", "putjson"];

/// Attributes of requests/responses, not clients: a "get" through them reads data, it doesn't send.
const NON_CLIENT_ATTRS: &[&str] = &["header", "headers", "json", "body", "cookies", "params", "query", "url", "data",
    "form", "files", "response", "status", "raw", "content", "text", "values", "args", "trailer", "postform", "metadata"];

/// For a service SDK: is this call on a client (or the SDK module), rather than on a data type or error?
fn sdk_object_ok(b: &Binding, rest: &[String], symbol: &str, pkg: &str) -> bool {
    static CLIENTISH: OnceLock<Regex> = OnceLock::new();
    let clientish = rx(&CLIENTISH, r"(?i)(client|session|connection|conn|pool|engine|service|api|sdk|credential|producer|consumer|publisher|subscriber|bot|socket|channel|agent|resource|table|bucket|collection|database|db|queue|topic|cluster|instance|transport)$");
    let last = symbol.rsplit('.').next().unwrap_or("");
    if last.ends_with("Error") || last.ends_with("Exception") || last.ends_with("Warning") {
        return false;
    }
    let brand: String = pkg.rsplit(['/', '@']).next().unwrap_or(pkg).chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let is_main = |name: &str| { let n = name.to_ascii_lowercase(); !n.is_empty() && (brand.contains(&n) || n.contains(&brand)) };
    // the object the call is made on: the bound member's first capitalised type, if any
    let objtype = b.member.split('.').find(|m| m.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false));
    match objtype {
        None => {
            // called on the module (stripe.PaymentIntent.create) or a function result; a bare capitalised
            // constructor must look like a client
            if rest.is_empty() && last.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false) && b.member.is_empty() {
                return clientish.is_match(last) || is_main(last);
            }
            true
        }
        Some(t) => clientish.is_match(t) || is_main(t) || b.member.split('.').any(|m| clientish.is_match(m) && !m.is_empty())
            || (rest.is_empty() && (clientish.is_match(last) || is_main(last))),
    }
}

/// Connection lifecycle, not traffic.
const LIFECYCLE: &[&str] = &["close", "aclose", "disconnect", "shutdown", "dispose", "__aenter__", "__aexit__", "__enter__", "__exit__"];

/// SDK namespaces that hold data types and errors, not network calls (google.genai.types.Part, stripe.error...).
const DATA_NAMESPACES: &[&str] = &["types", "typing", "errors", "error", "exceptions", "enums", "schemas", "constants",
    "utils", "util", "helpers", "structures", "params", "shapes"];

/// Does this line create a client/request (setup) rather than talk to the service?
fn is_setup(n: Node, symbol: &str, rest: &[String], lang: Lang) -> bool {
    if n.kind() == "new_expression" {
        return true;
    }
    let lower = symbol.to_ascii_lowercase();
    if lower.ends_with("createserver") || lower.ends_with("listenandserve") || lower.ends_with(".server") {
        return false;
    }
    let last = symbol.rsplit('.').next().unwrap_or("");
    static NOT_CLIENT: OnceLock<Regex> = OnceLock::new();
    // servers, routers and configuration objects are not outbound clients
    if rx(&NOT_CLIENT, r"(?i)(server|servemux|mux|router|handler|listener|credentials?|context|options|config|header|metadata|lazy)$").is_match(last) {
        return false;
    }
    let capital = last.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false);
    if lang == Lang::Go {
        // NewClient, NewClusterClient, NewSharedKeyCredential... but stripe-go's bare `New` creates a resource
        if last.starts_with("New") && last.len() > 3 || last == "Dial" || last == "DialContext" {
            return last.starts_with("New");
        }
    } else if capital && !SEND_VERBS.contains(&last.to_ascii_lowercase().as_str()) && rest.len() <= 1 {
        return true; // OpenAI(), httpx.AsyncClient(), urllib.request.Request(...), Stripe(...)
    }
    let _ = rest;
    matches!(last, "client" | "resource" | "Session" | "session" | "NewRequest" | "NewRequestWithContext" | "NewClient"
        | "NewFromConfig" | "create_client" | "from_env" | "Client" | "AsyncClient" | "LoadDefaultConfig")
}

fn join_symbol(b: &Binding, rest: &[String]) -> String {
    let mut parts: Vec<&str> = vec![b.spec.as_str()];
    if !b.member.is_empty() && b.member != "default" {
        parts.push(&b.member);
    }
    parts.extend(rest.iter().map(|s| s.as_str()));
    parts.join(".")
}

/// What belongs to the project itself: top-level Python packages and Go module paths.
pub struct Project {
    pub local_roots: std::collections::HashSet<String>,
    pub go_modules: Vec<String>,
}

pub fn analyze(path: &str, lang: Lang, src: &[u8], cat: &Catalog, parser: &mut Parser, project: &Project) -> FileResult {
    let Some(tree) = parser.parse(src, None) else {
        return FileResult { path: path.into(), lang: lang.name().into(), ..Default::default() };
    };
    let mut w = Walker {
        local_roots: &project.local_roots, go_modules: &project.go_modules,
        src, lang, cat,
        stack: vec![Scope { name: String::new(), bindings: HashMap::new() }],
        func_ids: vec![], next_func: 0, calls: vec![], pending: vec![], urls_by_func: HashMap::new(),
        funcs_with_calls: HashSet::new(), func_names: HashMap::new(), env: vec![], claimed: HashMap::new(), unknown: vec![],
    };
    w.visit(tree.root_node());
    w.finish(path)
}
