//! Syntax extraction: one file in, its facts out. No judgement about the network happens here.
//!
//! For every function it records the calls it makes, each resolved as far as syntax allows:
//! through imports and simple bindings (`s = requests.Session()`, `c := &http.Client{}`,
//! `self.s3 = boto3.client("s3")`, typed parameters, Go struct fields) to "<module>.<member chain>",
//! or left as the raw chain when it is the file's own code (`self._send`, `helper()`).
//! `graph.rs` later decides which calls reach the network by following these facts.

use crate::lang::{Binding, Lang};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use tree_sitter::{Node, Parser};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Call {
    /// enclosing definition ("Session.request", "main", "<module>")
    pub func: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    /// resolved through an import: the module/package spec ("requests", "net/http", ".utils" relative)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    /// member path inside `spec` ("Session.request", "Get"); or the raw chain when `spec` is None
    pub path: String,
    /// Go: the receiver's type when the chain starts at the receiver ("Client" for c.http.Do in func (c *Client))
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recv: Option<String>,
    /// constructs something (`new X()`, `X(...)` capitalised, Go `NewX`)
    #[serde(default)]
    pub ctor: bool,
    /// host of a URL literal in the arguments
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_host: Option<String>,
    /// host carried by a bound request object or client (`req := http.NewRequest(.., "https://..")`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_host: Option<String>,
    /// configuration the destination comes from (`process.env.API_URL`, `settings.PAYMENTS_BASE_URL`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Def {
    pub qual: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    pub line: usize,
    /// for a class: the names of the classes it extends (last segment)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bases: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnvRead {
    pub name: String,
    pub line: usize,
    pub function: String,
    pub via: String,
    /// the code supplies a fallback, so a newcomer doesn't have to set it to get started
    #[serde(default)]
    pub default: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FileFacts {
    pub path: String,
    pub lang: String,
    pub defs: Vec<Def>,
    pub calls: Vec<Call>,
    pub env: Vec<EnvRead>,
    /// (function, host, line) for URL literals anywhere in the code
    pub urls: Vec<(String, String, usize)>,
    /// import specs, as written (relative ones start with ".")
    pub imports: Vec<String>,
    /// self.attr = something.method (class, attr, method): calling self.attr() calls that method
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<(String, String, String)>,
    /// module-level imported names: (local name, spec, member), to follow re-exports
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported: Vec<(String, String, String)>,
    /// Go: struct type -> field -> (spec, member) of its declared type, for c.field.Method() calls
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub fields: HashMap<String, HashMap<String, (String, String)>>,
    /// Go: database/sql driver names this file registers: sql.Register("postgres", &Driver{})
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sql_drivers: Vec<String>,
}

struct Scope {
    name: String,
    class: bool,
    bindings: HashMap<String, Binding>,
    /// variables holding an address from configuration: url := fmt.Sprintf("%s/x", cfg.Endpoint) -> "cfg.Endpoint"
    cfgs: HashMap<String, String>,
    /// Go method scope: receiver variable and its type
    recv: Option<(String, String)>,
}

struct X<'a> {
    src: &'a [u8],
    lang: Lang,
    stack: Vec<Scope>,
    f: FileFacts,
    /// NAME = "https://host/..." constants in this file: a call passing NAME (or f"{NAME}/x") goes to host
    consts: HashMap<String, String>,
    /// Go: declared result types of this file's functions and methods ("Downloader.getClient" -> "github.Client"),
    /// so g.getClient().Repositories.Get resolves like a variable of that type
    go_ret: HashMap<String, String>,
}

/// What `visit` does once `enter` has handled a node.
enum After {
    /// the node is fully handled: don't walk its children
    Skip,
    /// walk its children
    Children,
    /// walk its children inside the scope `enter` pushed, then pop it
    PopScope,
    /// walk its children, then bind the declaration
    BindDecl,
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// `new OkHttpClient().newCall` -> `OkHttpClient.newCall`; `await self.client.get` -> `this.client.get`;
/// `&http.Client{Timeout: t}` -> `http.Client`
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
    let s = s.trim_start_matches(['&', '*']).to_string();
    let s = if let Some(r) = s.strip_prefix("self.") { format!("this.{r}") } else { s };
    s.trim_matches('.').to_string()
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#', '"', '\'', '`', '$', '{']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') || host.starts_with('.') || host.ends_with('.') {
        return None; // format strings, templates
    }
    if host.is_empty() || !host.contains('.') || host == "localhost" || host.starts_with("127.") || host.starts_with("0.0.0.0")
        || host.ends_with("example.com") || host.ends_with(".example") || host == "www.w3.org" || host.ends_with("schemas.microsoft.com")
        || host.ends_with("schemas.xmlsoap.org") || host.ends_with("json-schema.org") {
        return None;
    }
    Some(host)
}

fn join(b: &Binding, rest: &[String]) -> String {
    let mut parts: Vec<&str> = vec![];
    if !b.member.is_empty() && b.member != "default" {
        parts.push(&b.member);
    }
    parts.extend(rest.iter().map(|s| s.as_str()));
    parts.join(".")
}

impl<'a> X<'a> {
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

    fn receiver(&self) -> Option<&(String, String)> {
        self.stack.iter().rev().find_map(|s| s.recv.as_ref())
    }

    /// Longest bound prefix of a chain: ("requests", ["Session","get"]) for s.get with s = requests.Session()
    fn resolve(&self, chain: &str) -> Option<(Binding, Vec<String>)> {
        let segs: Vec<&str> = chain.split('.').collect();
        for k in (1..=segs.len()).rev() {
            if let Some(b) = self.lookup(&segs[..k].join(".")) {
                return Some((b.clone(), segs[k..].iter().map(|s| s.to_string()).collect()));
            }
        }
        // Go: a field of the method's receiver, by its declared type: s.db.BeginTx in func (s *Store), with
        // `type Store struct { db *sql.DB }` earlier in the file (so tx := s.db.BeginTx(..) is followed too)
        if self.lang == Lang::Go && segs.len() >= 2 {
            if let Some((var, ty)) = self.receiver() {
                if segs[0] == var {
                    if let Some((spec, member)) = self.f.fields.get(ty).and_then(|m| m.get(segs[1])) {
                        let b = Binding { spec: spec.clone(), member: member.clone(), arg: None, host: None, cfg: None };
                        return Some((b, segs[2..].iter().map(|s| s.to_string()).collect()));
                    }
                }
            }
        }
        // Go: the result of one of this file's functions or methods, by its declared type
        if self.lang == Lang::Go && !self.go_ret.is_empty() {
            let (key, at) = match self.receiver() {
                Some((var, ty)) if segs.len() >= 2 && segs[0] == var => (format!("{ty}.{}", segs[1]), 2),
                _ => (segs[0].to_string(), 1),
            };
            if let Some(t) = self.go_ret.get(&key) {
                let tsegs: Vec<&str> = t.split('.').collect();
                if let Some(b) = self.lookup(tsegs[0]) {
                    let mut rest: Vec<String> = tsegs[1..].iter().map(|s| s.to_string()).collect();
                    rest.extend(segs[at..].iter().map(|s| s.to_string()));
                    return Some((b.clone(), rest));
                }
            }
        }
        for (g, spec) in self.lang.globals() {
            if chain == *g {
                return Some((Binding { spec: spec.to_string(), member: String::new(), arg: None, host: None, cfg: None }, vec![]));
            }
        }
        None
    }

    fn def_name(&self, n: Node) -> Option<(String, Option<(String, String)>)> {
        let k = n.kind();
        if k == "method_declaration" && self.lang == Lang::Go {
            // func (c *Client) Do(...): name "Client.Do", receiver ("c", "Client")
            let recv = n.child_by_field_name("receiver").map(|r| self.text(r)).unwrap_or("");
            let parts: Vec<&str> = recv.trim_matches(|c| c == '(' || c == ')').split_whitespace().collect();
            let ty = parts.last().copied().unwrap_or("").trim_start_matches('*');
            let ty = ty.split('[').next().unwrap_or(ty).to_string();
            let var = if parts.len() >= 2 { Some(parts[0].to_string()) } else { None };
            let name = n.child_by_field_name("name").map(|x| self.text(x)).unwrap_or("");
            let full = if ty.is_empty() { name.to_string() } else { format!("{ty}.{name}") };
            return Some((full, var.map(|v| (v, ty))));
        }
        if let Some(name) = n.child_by_field_name("name") {
            return Some((self.text(name).to_string(), None));
        }
        if matches!(k, "arrow_function" | "function_expression" | "function") {
            let p = n.parent()?;
            let name = match p.kind() {
                "variable_declarator" => p.child_by_field_name("name").map(|x| self.text(x).to_string()),
                "pair" => p.child_by_field_name("key").map(|x| self.text(x).trim_matches(['"', '\'']).to_string()),
                "public_field_definition" | "field_definition" => {
                    p.child_by_field_name("name").or_else(|| p.child_by_field_name("property")).map(|x| self.text(x).to_string())
                }
                "assignment_expression" => p.child_by_field_name("left").map(|x| self.text(x).rsplit('.').next().unwrap_or("").to_string()),
                _ => None,
            };
            return name.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')).map(|s| (s, None));
        }
        None
    }

    fn args(&self, call: Node<'a>) -> Vec<Node<'a>> {
        let Some(args) = call.child_by_field_name("arguments") else { return vec![] };
        let mut cur = args.walk();
        args.named_children(&mut cur).take(6).map(|a| {
            if a.kind() == "keyword_argument" { a.child_by_field_name("value").unwrap_or(a) } else { a }
        }).collect()
    }

    fn url_in(&self, n: Node) -> Option<String> {
        let t = self.text(n);
        let i = t.find("://")?;
        // the scheme starts after the last non-letter, which may be several bytes long ("请访问https://…")
        let start = t[..i].char_indices().rev().find(|(_, c)| !c.is_ascii_alphabetic()).map(|(j, c)| j + c.len_utf8()).unwrap_or(0);
        host_of(&t[start..])
    }

    fn first_string_arg(&self, call: Node) -> Option<String> {
        let a = self.args(call).into_iter().next()?;
        if self.lang.string_kinds().contains(&a.kind()) {
            let t = self.text(a);
            let t = t.trim_start_matches(|c: char| c.is_ascii_alphabetic() && c != '"' && c != '\'');
            return Some(t.trim_matches(|c| c == '"' || c == '\'' || c == '`').to_string());
        }
        None
    }

    /// Which configuration a runtime destination comes from: an env var read in the arguments, or a
    /// setting whose name says it is an address (API_URL, settings.base_url, cfg.Endpoint).
    /// a URL constant passed in: client.post(_TOKEN_URL), get(f"{API}/users"), fetch(`${BASE}/x`)
    fn const_host(&self, call: Node) -> Option<String> {
        if self.consts.is_empty() {
            return None;
        }
        for a in self.args(call).into_iter().take(2) {
            let t = self.text(a);
            if t.len() > 300 {
                continue;
            }
            let words = t.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'));
            for w in words {
                if let Some(h) = self.consts.get(w) {
                    return Some(h.clone());
                }
            }
        }
        None
    }

    /// The configuration in the first arguments of a call (the address is the first, second or third:
    /// get(url), NewRequest(method, url), NewRequestWithContext(ctx, method, url)).
    /// Keyword arguments count only when their name says they're the address (base_url=, endpoint=), never the
    /// payload (json=, headers=, params=).
    fn cfg_of(&self, call: Node) -> Option<String> {
        static KW: OnceLock<Regex> = OnceLock::new();
        let kw = rx(&KW, r"(?i)(url|uri|host|endpoint|base|addr|address|server|domain|dsn|target)");
        let Some(args) = call.child_by_field_name("arguments") else { return None };
        let mut cur = args.walk();
        let mut positional = 0;
        for a in args.named_children(&mut cur).take(8) {
            let value = if a.kind() == "keyword_argument" {
                let name = a.child_by_field_name("name").map(|n| self.text(n)).unwrap_or("");
                if !kw.is_match(name) {
                    continue;
                }
                a.child_by_field_name("value")
            } else {
                positional += 1;
                if positional > 3 {
                    continue;
                }
                Some(a)
            };
            if let Some(c) = value.and_then(|v| self.cfg_expr(v)) {
                return Some(c);
            }
        }
        None
    }

    /// The configuration an expression's address comes from:
    ///   - an env var read that names an address (API_URL yes, BUCKET or STRIPE_KEY no);
    ///   - a setting: settings.PAYMENTS_BASE_URL, config.Endpoint, API_BASE (not a plain local variable);
    ///   - a variable or object assigned one earlier in scope: url := fmt.Sprintf("%s/x", cfg.Endpoint),
    ///     self.base = settings.API_URL, req := http.NewRequest("GET", url, nil).
    fn cfg_expr(&self, a: Node) -> Option<String> {
        static ENV: OnceLock<Regex> = OnceLock::new();
        static ADDR: OnceLock<Regex> = OnceLock::new();
        static CHAIN: OnceLock<Regex> = OnceLock::new();
        let env = rx(&ENV, r#"(?:process\.env\.([A-Za-z_]\w*)|import\.meta\.env\.([A-Za-z_]\w*)|environ(?:\.get)?\s*[\[(]\s*['"]([A-Za-z_]\w*)|getenv\(\s*['"]([A-Za-z_]\w*)|Getenv\(\s*"([A-Za-z_]\w*))"#);
        let addr = rx(&ADDR, r"(?i)\b([A-Za-z_][\w.]*(?:url|uri|host|endpoint|base|addr|address|server|domain)\w*)\b");
        let t = self.text(a);
        if t.len() > 200 {
            return None;
        }
        if let Some(c) = env.captures(t) {
            let name = (1..=5).find_map(|i| c.get(i)).map(|m| m.as_str().to_string()).unwrap_or_default();
            return (addr.is_match(&name) || name.to_ascii_lowercase().ends_with("_api")).then_some(name);
        }
        if let Some(c) = addr.captures(t) {
            let name = c[1].trim_start_matches("this.").trim_start_matches("self.").to_string();
            let last = name.rsplit('.').next().unwrap_or("");
            let lower = name.to_ascii_lowercase();
            let configured = (last.contains('_') && last.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_'))
                || ["settings.", "config.", "conf.", "cfg.", "options.", "opts.", "env."].iter().any(|p| lower.starts_with(p) || lower.contains(&format!(".{p}")));
            if configured {
                return Some(name);
            }
        }
        // names in the expression, longest first (self.base_url before self): a variable that carries configuration
        for m in rx(&CHAIN, r"[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*").find_iter(t) {
            let chain = norm_chain(m.as_str());
            let segs: Vec<&str> = chain.split('.').collect();
            for k in (1..=segs.len()).rev() {
                let key = segs[..k].join(".");
                if let Some(c) = self.stack.iter().rev().find_map(|s| s.cfgs.get(&key)) {
                    return Some(c.clone());
                }
                if let Some(c) = self.lookup(&key).and_then(|b| b.cfg.clone()) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// `name = <value>`: remember that `name` holds an address from configuration, when the value is one
    /// (a setting, a string built from one) or a call that builds one (fmt.Sprintf, urljoin, NewRequest).
    /// Does this call's result carry the address it was given? A URL or request it builds, or a client it
    /// constructs (httpx.Client(base_url=..), http.NewRequest(.., url, ..)) does; resp = client.get(url) doesn't.
    fn carries_address(&self, call: Node) -> bool {
        static BUILDER: OnceLock<Regex> = OnceLock::new();
        let Some(c) = self.callee(call) else { return false };
        let last = c.rsplit('.').next().unwrap_or("");
        let ctor = call.kind() == "new_expression" || last.chars().next().map(|ch| ch.is_ascii_uppercase()).unwrap_or(false)
            && (self.lang != Lang::Go || last.starts_with("New"));
        ctor || rx(&BUILDER, r"(?i)^(sprintf|format|join|urljoin|joinpath|join_url|build_url|url|urlparse|parse|parserequesturi|str|string|newrequest\w*|request|build_request|with_path|copy_with|client|session|connect|create_client|from_url)$").is_match(last)
    }

    fn remember_cfg(&mut self, key: &str, val: Node) {
        let cfg = if self.lang.call_kinds().contains(&val.kind()) {
            if self.carries_address(val) { self.cfg_of(val) } else { None }
        } else {
            self.cfg_expr(val)
        };
        let Some(cfg) = cfg else { return };
        let idx = if key.starts_with("this.") {
            self.stack.iter().rposition(|s| s.class || s.recv.is_some()).unwrap_or(self.stack.len() - 1)
        } else {
            self.stack.len() - 1
        };
        self.stack[idx].cfgs.insert(key.to_string(), cfg);
    }

    /// What one node does on the way down; the return value says whether to walk its children and what to do after them.
    fn enter(&mut self, n: Node) -> After {
        let k = n.kind();
        let lang = self.lang;
        if lang.import_kinds().contains(&k) {
            for (local, b) in lang.parse_import(self.text(n)) {
                self.f.imports.push(b.spec.clone());
                if let (Some(l), true) = (&local, self.stack.len() == 1) {
                    self.f.imported.push((l.clone(), b.spec.clone(), b.member.clone()));
                }
                if let Some(l) = local {
                    let i = if lang == Lang::Python { self.stack.len() - 1 } else { 0 };
                    self.stack[i].bindings.insert(l, b);
                }
            }
            return After::Skip;
        }
        if lang == Lang::Go && k == "type_spec" {
            self.go_struct(n);
        }
        let is_class = lang.class_kinds().contains(&k);
        if is_class || lang.function_kinds().contains(&k) {
            if let Some((name, recv)) = self.def_name(n) {
                if is_class && lang == Lang::Python {
                    self.settings_class(n, &name);
                }
                let parent_class = self.stack.last().filter(|s| s.class).map(|s| s.name.clone());
                self.stack.push(Scope { name: name.clone(), class: is_class, bindings: HashMap::new(), cfgs: HashMap::new(), recv });
                if !is_class {
                    let (class, short) = match name.split_once('.') {
                        Some((c, m)) if lang == Lang::Go => (Some(c.to_string()), m.to_string()),
                        _ => (parent_class, name.clone()),
                    };
                    self.f.defs.push(Def { qual: self.func_name(), name: short, class, line: n.start_position().row + 1, bases: vec![] });
                } else {
                    let bases = self.bases(n);
                    self.f.defs.push(Def { qual: self.func_name(), name: name.clone(), class: Some(name.clone()), line: n.start_position().row + 1, bases });
                }
                return After::PopScope;
            }
        }
        if let Some((_, nf, tf)) = lang.param_kinds().iter().find(|(pk, _, _)| *pk == k) {
            self.bind_param(n, nf, tf);
            if k != "public_field_definition" {
                return After::Skip;
            }
        }
        if lang.decl_kinds().contains(&k) {
            return After::BindDecl;
        }
        if lang.call_kinds().contains(&k) {
            self.call(n);
        } else if lang.string_kinds().contains(&k) {
            // a Python docstring is documentation, not a destination
            let docstring = lang == Lang::Python && n.parent().map(|p| p.kind() == "expression_statement" && p.named_child_count() == 1).unwrap_or(false);
            if !docstring && self.text(n).contains("://") {
                if let Some(h) = self.url_in(n) {
                    let f = self.func_name();
                    self.f.urls.push((f, h, n.start_position().row + 1));
                }
            }
            // `${process.env.API_BASE}/rates` and calls inside substitutions
            return if k == "template_string" { After::Children } else { After::Skip };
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
                    self.f.env.push(EnvRead { name, line: n.start_position().row + 1, function: self.func_name(), via: via.into(), default });
                    return After::Skip;
                }
            }
        } else if lang == Lang::Python && k == "subscript" {
            if let (Some(v), Some(idx)) = (n.child_by_field_name("value"), n.child_by_field_name("subscript")) {
                if let Some((b, rest)) = self.resolve(&norm_chain(self.text(v))) {
                    if format!("{}.{}", b.spec, join(&b, &rest)) == "os.environ" && lang.string_kinds().contains(&idx.kind()) {
                        let name = self.text(idx).trim_matches(|c| c == '"' || c == '\'').to_string();
                        self.f.env.push(EnvRead { name, line: n.start_position().row + 1, function: self.func_name(), via: "os.environ".into(), default: false });
                    }
                }
            }
        }
        After::Children
    }

    /// Depth-first, children in source order, without recursion: a deeply nested (often generated) file
    /// can't overflow the thread's stack. Same order as the recursive walk: a node's "after" step is pushed
    /// below its children, which are pushed last-first.
    fn visit(&mut self, root: Node) {
        enum Work<'t> {
            Enter(Node<'t>),
            PopScope,
            BindDecl(Node<'t>),
        }
        let mut work = vec![Work::Enter(root)];
        while let Some(w) = work.pop() {
            let n = match w {
                Work::Enter(n) => n,
                Work::PopScope => {
                    self.stack.pop();
                    continue;
                }
                Work::BindDecl(n) => {
                    self.bind_decl(n);
                    continue;
                }
            };
            match self.enter(n) {
                After::Skip => continue,
                After::Children => {}
                After::PopScope => work.push(Work::PopScope),
                After::BindDecl => work.push(Work::BindDecl(n)),
            }
            let mut cur = n.walk();
            let kids: Vec<Node> = n.children(&mut cur).collect();
            work.extend(kids.into_iter().rev().map(Work::Enter));
        }
    }

    /// Go: record each top-level function's declared result when it's another package's type: `*github.Client`,
    /// `(*s3.Client, error)`
    fn go_results(&mut self, root: Node) {
        static TY: OnceLock<Regex> = OnceLock::new();
        let re = rx(&TY, r"^\*?([A-Za-z_]\w*\.[A-Za-z_]\w*)$");
        let mut cur = root.walk();
        let decls: Vec<Node> = root.children(&mut cur).filter(|c| matches!(c.kind(), "function_declaration" | "method_declaration")).collect();
        for d in decls {
            let Some(res) = d.child_by_field_name("result") else { continue };
            let t = self.text(res).trim();
            // (c *github.Client, err error) -> *github.Client
            let first = t.trim_start_matches('(').split(',').next().unwrap_or("").trim();
            let ty = first.split_whitespace().last().unwrap_or("");
            let Some(c) = re.captures(ty) else { continue };
            if let Some((name, _)) = self.def_name(d) {
                self.go_ret.insert(name, c[1].to_string());
            }
        }
    }

    /// Go: `type Client struct { http *http.Client }` -> fields["Client"]["http"] = ("net/http", "Client")
    fn go_struct(&mut self, n: Node) {
        let (Some(name), Some(ty)) = (n.child_by_field_name("name"), n.child_by_field_name("type")) else { return };
        if ty.kind() != "struct_type" {
            return;
        }
        let tname = self.text(name).to_string();
        let body = self.text(ty);
        static FIELD: OnceLock<Regex> = OnceLock::new();
        // one field per line, or several on one: struct{ db *sql.DB; log *zap.Logger }
        let re = rx(&FIELD, r"(?m)(?:^|[{;])\s*([A-Za-z_]\w*)\s+\*?([A-Za-z_][\w]*\.[A-Za-z_]\w*)");
        let mut map = HashMap::new();
        for c in re.captures_iter(body) {
            if let Some((b, rest)) = self.resolve(&c[2]) {
                map.insert(c[1].to_string(), (b.spec.clone(), join(&b, &rest)));
            }
        }
        if !map.is_empty() {
            self.f.fields.insert(tname, map);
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
                            self.f.env.push(EnvRead { name: field.to_ascii_uppercase(), line: a.start_position().row + 1,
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
        if t.len() > 4000 {
            return None;
        }
        // Retryable(<long arguments>).run(): the arguments go, the chain stays
        let c = norm_chain(t);
        (c.len() <= 200).then_some(c)
    }

    fn call(&mut self, n: Node) {
        let Some(chain) = self.callee(n) else { return };
        if chain.is_empty() {
            return;
        }
        let s = n.start_position();
        let e = n.end_position();
        let line = s.row + 1;
        let func = self.func_name();
        let resolved = self.resolve(&chain);
        // environment variables read through a call: os.getenv("X", default), os.Getenv("X")
        if let Some((b, rest)) = &resolved {
            let sym = format!("{}.{}", b.spec, join(b, rest));
            if matches!(sym.as_str(), "os.getenv" | "os.environ.get" | "os.environ.setdefault" | "os.Getenv" | "os.LookupEnv") {
                if let Some(a) = self.first_string_arg(n) {
                    let nargs = self.args(n).len();
                    let default = nargs >= 2 || sym == "os.LookupEnv";
                    self.f.env.push(EnvRead { name: a, line, function: func, via: sym, default });
                }
                return;
            }
            // a database/sql driver registering itself, in the driver's own source: sql.Register("postgres", &Driver{})
            if sym == "database/sql.Register" {
                if let Some(a) = self.first_string_arg(n) {
                    self.f.sql_drivers.push(a);
                }
            }
        }
        let callee_last = chain.rsplit('.').next().unwrap_or("").to_string();
        let last = callee_last.as_str();
        let capital = last.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false);
        let ctor = n.kind() == "new_expression"
            || (self.lang == Lang::Go && last.starts_with("New") && last.len() > 3)
            || (self.lang != Lang::Go && capital);
        let url_host = self.args(n).into_iter().find_map(|a| if self.lang.string_kinds().contains(&a.kind()) { self.url_in(a) } else { None })
            .or_else(|| self.const_host(n));
        let bound_host = self.args(n).into_iter().filter(|a| a.kind() == "identifier")
            .find_map(|a| self.lookup(self.text(a)).and_then(|b| b.host.clone()));
        // the address from configuration: in the arguments, or carried by the client or request object called
        // (client = httpx.AsyncClient(base_url=settings.API_URL); client.get("/users"))
        let cfg = if url_host.is_none() { self.cfg_of(n).or_else(|| resolved.as_ref().and_then(|(b, _)| b.cfg.clone())) } else { None };
        let mut c = Call { func, line, col: s.column, end_line: e.row + 1, end_col: e.column, ctor, url_host, cfg, ..Default::default() };
        match resolved {
            Some((b, rest)) => {
                c.bound_host = bound_host.or(b.host.clone());
                c.path = join(&b, &rest);
                c.spec = Some(b.spec);
            }
            None => {
                c.bound_host = bound_host;
                // Go: c.http.Do in a method of *Client -> recv "Client", path "this.http.Do"
                if let Some((var, ty)) = self.receiver().cloned() {
                    if let Some(r) = chain.strip_prefix(&format!("{var}.")) {
                        c.recv = Some(ty);
                        c.path = format!("this.{r}");
                        self.f.calls.push(c);
                        return;
                    }
                }
                c.path = chain;
            }
        }
        self.f.calls.push(c);
        // a package function handed over to be called later: run_in_executor(None, stripe.Customer.create, ..),
        // asyncio.to_thread(client.get, url), retry(api.fetch)
        if !matches!(callee_last.as_str(), "isinstance" | "issubclass" | "getattr" | "hasattr" | "setattr" | "cast" | "type") {
            for a in self.args(n) {
                if !matches!(a.kind(), "attribute" | "member_expression" | "selector_expression") {
                    continue;
                }
                let t = norm_chain(self.text(a));
                let m = t.rsplit('.').next().unwrap_or("");
                if m.is_empty() || m.chars().next().map(|ch| ch.is_ascii_uppercase()).unwrap_or(true) || t.len() > 200 {
                    continue; // a class or constant, not a function
                }
                if let Some((b, rest)) = self.resolve(&t) {
                    let (s2, e2) = (a.start_position(), a.end_position());
                    self.f.calls.push(Call { func: self.func_name(), line: s2.row + 1, col: s2.column, end_line: e2.row + 1, end_col: e2.column,
                        spec: Some(b.spec.clone()), path: join(&b, &rest), bound_host: b.host.clone(), ..Default::default() });
                }
            }
        }
    }

    fn bases(&self, n: Node) -> Vec<String> {
        static B: OnceLock<Regex> = OnceLock::new();
        let text = match self.lang {
            Lang::Python => n.child_by_field_name("superclasses").map(|s| self.text(s)).unwrap_or(""),
            Lang::Go => "",
            _ => {
                let mut c = n.walk();
                let h = n.named_children(&mut c).find(|c| c.kind() == "class_heritage");
                h.map(|h| self.text(h)).unwrap_or("")
            }
        };
        let text = text.split("implements").next().unwrap_or("");
        // strip generics, keep dotted names: Generic[T], _base_client.SyncAPIClient, metaclass=ABCMeta
        let mut depth = 0;
        let flat: String = text.chars().filter(|c| {
            match c { '[' | '<' | '(' if depth > 0 => { depth += 1; false } '[' | '<' => { depth += 1; false } ']' | '>' | ')' if depth > 0 => { depth -= 1; false } _ => depth == 0 }
        }).collect();
        rx(&B, r"(?:^|[\s,(])([A-Za-z_$][\w$.]*)").captures_iter(&flat)
            .filter(|c| !flat[c.get(1).unwrap().end()..].trim_start().starts_with('='))
            .map(|c| c[1].rsplit('.').next().unwrap_or("").to_string())
            .filter(|b| !b.is_empty() && b != "extends" && b != "object")
            .collect()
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
        // Python annotations: `_client: httpx.Client` in a class body types self._client; `c: Client = ...` types c
        if k == "assignment" && self.lang == Lang::Python {
            if let (Some(nm), Some(ty)) = (name, n.child_by_field_name("type")) {
                if nm.kind() == "identifier" {
                    let t = self.text(ty).split(['[', '|', ' ']).next().unwrap_or("").trim_matches(['"', '\'']).to_string();
                    if let Some((b, rest)) = self.resolve(&norm_chain(&t)) {
                        let member = join(&b, &rest);
                        let in_class = self.stack.last().map(|s| s.class).unwrap_or(false);
                        let key = if in_class { format!("this.{}", self.text(nm)) } else { self.text(nm).to_string() };
                        self.bind(&key, Binding { spec: b.spec, member, arg: None, host: None, cfg: None });
                    }
                }
            }
        }
        let (Some(name), Some(val)) = (name, val) else { return };
        let vt = self.text(val);
        if self.lang.string_kinds().contains(&val.kind()) && vt.contains("://") {
            if let Some(h) = self.url_in(val) {
                let key = norm_chain(self.text(name));
                let last = key.rsplit('.').next().unwrap_or("").to_string();
                if !last.is_empty() {
                    self.consts.insert(last, h);
                }
            }
        }
        // const x = require("pkg") / const { a } = require("pkg")
        if self.lang.is_js() {
            static REQ: OnceLock<Regex> = OnceLock::new();
            if let Some(c) = rx(&REQ, r#"^\s*(?:await\s+)?require\(\s*['"]([^'"]+)['"]\s*\)"#).captures(vt) {
                let src = c[1].to_string();
                self.f.imports.push(src.clone());
                if name.kind() == "object_pattern" {
                    static PROP: OnceLock<Regex> = OnceLock::new();
                    let props: Vec<(String, String)> = rx(&PROP, r"([\w$]+)\s*(?::\s*([\w$]+))?").captures_iter(self.text(name))
                        .map(|p| (p[1].to_string(), p.get(2).map(|x| x.as_str().to_string()).unwrap_or_else(|| p[1].to_string())))
                        .collect();
                    for (member, local) in props {
                        self.bind(&local, Binding { spec: src.clone(), member, arg: None, host: None, cfg: None });
                    }
                } else {
                    let key = norm_chain(self.text(name));
                    self.bind(&key, Binding { spec: src, member: String::new(), arg: None, host: None, cfg: None });
                }
                return;
            }
        }
        let mut key = norm_chain(self.text(name));
        if matches!(k, "public_field_definition" | "field_definition") && !key.starts_with("this.") {
            key = format!("this.{key}");
        }
        if key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
            return;
        }
        let mut v = val;
        while matches!(v.kind(), "await_expression" | "await" | "parenthesized_expression" | "unary_expression") {
            match v.named_child(v.named_child_count().saturating_sub(1)) {
                Some(c) => v = c,
                None => break,
            }
        }
        self.remember_cfg(&key, v);
        // `client or httpx.Client()`, `opts.client ?? new Client()`: whichever side we can follow
        if v.kind() == "boolean_operator" || (v.kind() == "binary_expression"
            && v.child_by_field_name("operator").map(|o| matches!(self.text(o), "||" | "??")).unwrap_or(false)) {
            let sides = [v.child_by_field_name("left"), v.child_by_field_name("right")];
            if let Some(side) = sides.into_iter().flatten().find(|x| {
                let ch = if self.lang.call_kinds().contains(&x.kind()) { self.callee(*x) } else { Some(norm_chain(self.text(*x))) };
                ch.map(|c| self.resolve(&c).is_some()).unwrap_or(false)
            }) {
                v = side;
            }
        }
        let is_call = self.lang.call_kinds().contains(&v.kind());
        if !is_call && key.starts_with("this.") && key.matches('.').count() == 1 {
            let chain = norm_chain(self.text(v));
            if let Some((_, m)) = chain.rsplit_once('.') {
                if !m.is_empty() && chain.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '$') {
                    if let Some(cl) = self.stack.iter().rev().find(|s| s.class) {
                        self.f.aliases.push((cl.name.clone(), key[5..].to_string(), m.to_string()));
                    }
                }
            }
        }
        if !is_call && vt.len() > 300 {
            return; // a long literal or expression: not an object we can follow
        }
        let chain = if is_call { self.callee(v) } else { Some(norm_chain(self.text(v))) };
        if let Some(chain) = chain {
            if let Some((b, rest)) = self.resolve(&chain) {
                let member = join(&b, &rest);
                let arg = if is_call { self.first_string_arg(v) } else { None }.or(b.arg);
                let host = if is_call { self.args(v).into_iter().find_map(|a| self.url_in(a)) } else { None }.or(b.host);
                let cfg = if is_call { if self.carries_address(v) { self.cfg_of(v) } else { None } } else { b.cfg.clone() };
                self.bind(&key, Binding { spec: b.spec, member, arg, host, cfg });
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
            let member = join(&b, &rest);
            let key = norm_chain(self.text(name));
            if !key.is_empty() {
                self.bind(&key, Binding { spec: b.spec, member, arg: b.arg, host: b.host, cfg: b.cfg });
            }
        }
    }

    fn bind(&mut self, key: &str, b: Binding) {
        // this.x / self.x belong to the enclosing class: bind them on the class scope
        let idx = if key.starts_with("this.") {
            self.stack.iter().rposition(|s| s.class).unwrap_or(self.stack.len() - 1)
        } else {
            self.stack.len() - 1
        };
        self.stack[idx].bindings.insert(key.to_string(), b);
    }
}

pub fn extract(path: &str, lang: Lang, src: &[u8], parser: &mut Parser) -> FileFacts {
    let mut x = X {
        src, lang,
        stack: vec![Scope { name: String::new(), class: false, bindings: HashMap::new(), cfgs: HashMap::new(), recv: None }],
        f: FileFacts { path: path.to_string(), lang: lang.name().into(), ..Default::default() },
        consts: HashMap::new(),
        go_ret: HashMap::new(),
    };
    if let Some(tree) = parser.parse(src, None) {
        if lang == Lang::Go {
            x.go_results(tree.root_node());
        }
        x.visit(tree.root_node());
    }
    let mut f = x.f;
    f.imports.sort();
    f.imports.dedup();
    let mut seen = std::collections::HashSet::new();
    f.env.retain(|e| seen.insert((e.name.clone(), e.line)));
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(path: &str, src: &str) -> FileFacts {
        let lang = Lang::from_path(path).unwrap();
        let mut p = Parser::new();
        p.set_language(&lang.grammar()).unwrap();
        extract(path, lang, src.as_bytes(), &mut p)
    }

    /// Each call as "line func spec:path @host", resolved as far as syntax allows.
    fn calls(f: &FileFacts) -> Vec<String> {
        f.calls.iter().map(|c| {
            let host = c.url_host.as_deref().map(|h| format!(" @{h}")).unwrap_or_default();
            format!("{} {} {}:{}{host}", c.line, c.func, c.spec.as_deref().unwrap_or("-"), c.path)
        }).collect()
    }

    #[test]
    fn python_calls_resolve_through_imports_and_attributes() {
        let f = facts("a.py", r#"import requests as r
from httpx import AsyncClient


def first():
    r.get("https://api.one.io/v1")


class Repo:
    def __init__(self):
        self.http = AsyncClient()

    async def save(self):
        await self.http.post("https://api.two.io/save")


r.post("https://api.three.io")
"#);
        assert_eq!(calls(&f), [
            "6 first requests:get @api.one.io",
            "11 Repo.__init__ httpx:AsyncClient",           // `import x as y` and `from x import Y`
            "14 Repo.save httpx:AsyncClient.post @api.two.io", // self.http bound in __init__
            "17 <module> requests:post @api.three.io",      // the class scope was left again
        ]);
        let defs: Vec<_> = f.defs.iter().map(|d| (d.qual.as_str(), d.line)).collect();
        assert_eq!(defs, [("first", 5), ("Repo", 9), ("Repo.__init__", 10), ("Repo.save", 13)]);
        assert_eq!(f.imports, ["httpx", "requests"]);
    }

    #[test]
    fn python_docstring_urls_are_documentation() {
        let f = facts("a.py", "def f():\n    \"\"\"See https://docs.example.org/x\"\"\"\n    return \"https://api.one.io\"\n");
        assert_eq!(f.urls, [("f".to_string(), "api.one.io".to_string(), 3)]);
    }

    #[test]
    fn python_environment_reads() {
        let f = facts("a.py", r#"import os
from pydantic_settings import BaseSettings


class Settings(BaseSettings):
    db_url: str
    debug: bool = False
    _private: int = 0


key = os.environ["API_KEY"]
level = os.getenv("LEVEL", "info")
"#);
        let env: Vec<_> = f.env.iter().map(|e| (e.name.as_str(), e.line, e.via.as_str(), e.default)).collect();
        assert_eq!(env, [
            ("DB_URL", 6, "settings field", false),
            ("DEBUG", 7, "settings field", true),
            ("API_KEY", 11, "os.environ", false),
            ("LEVEL", 12, "os.getenv", true),
        ]);
    }

    #[test]
    fn go_calls_resolve_through_aliases_bindings_and_fields() {
        let f = facts("b.go", r#"package b

import (
	"net/http"
	"os"
	nh "net/http"
)

type Client struct {
	hc *http.Client
}

func (c *Client) Send(req *http.Request) {
	c.hc.Do(req)
}

func run() {
	cl := &http.Client{}
	cl.Get("https://api.four.io/x")
	nh.Get(os.Getenv("TARGET"))
}
"#);
        assert_eq!(calls(&f), [
            "14 Client.Send net/http:Client.Do",           // receiver field declared in the struct
            "19 run net/http:Client.Get @api.four.io",     // bound by `:=`
            "20 run net/http:Get",                         // import alias
        ]);
        assert_eq!(f.fields["Client"]["hc"], ("net/http".to_string(), "Client".to_string()));
        let env: Vec<_> = f.env.iter().map(|e| (e.name.as_str(), e.function.as_str(), e.via.as_str())).collect();
        assert_eq!(env, [("TARGET", "run", "os.Getenv")]);
    }
}
