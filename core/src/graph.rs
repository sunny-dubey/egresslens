//! Which functions reach the network, found by following code. No list of services anywhere.
//!
//! A package is summarised from its own source: a function is network if it calls one of the
//! language's built-in outbound functions (lang.rs seeds), a function of the same package that is
//! network (fixpoint), or a function of another package that is network (that package is
//! summarised in turn). Inbound functions (listen, serve) are never seeds, so servers drop out.
//!
//! Calls are matched by NAME inside a package (`self._send()` -> any method `_send`), which is
//! deliberately generous within one package and exact across packages.

use crate::extract::{Call, FileFacts};
use crate::lang::Lang;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Summary {
    /// some of the package's code reaches the network
    pub network: bool,
    /// it is built on another network package (httpx -> httpcore), or a large share of its code makes
    /// network calls: calls to functions it doesn't define in source (created at runtime, compiled)
    /// count as network
    pub centric: bool,
    pub net_funcs: HashSet<String>,
    pub net_methods: HashSet<String>,
    pub net_classes: HashSet<String>,
    pub defined: HashSet<String>,
    pub classes: HashSet<String>,
    /// functions that construct a network client and hand it back (boto3.client, botocore.make_client)
    #[serde(default)]
    pub net_factories: HashSet<String>,
    /// names this package re-exports from another package: name -> (spec, member)
    #[serde(default)]
    pub reexports: HashMap<String, (String, String)>,
    /// "Class.method" for every method defined in the package, and those that reach the network
    #[serde(default)]
    pub methods: HashSet<String>,
    #[serde(default)]
    pub net_pairs: HashSet<String>,
    /// evidence: network function -> the call that makes it network (to show how a verdict was reached)
    #[serde(default)]
    pub why: BTreeMap<String, String>,
    /// hosts in the package's own code, most frequent first ("api.stripe.com")
    pub hosts: Vec<String>,
    /// what it reaches the network through: built-in modules or other packages ("urllib3", "net/http")
    pub via: Vec<String>,
    pub files: usize,
    /// Go: database/sql driver names the package registers (sql.Register("postgres", ..)): a blank import of it
    /// decides what the program's database/sql calls talk to
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sql_drivers: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// the called function reaches the network
    Net,
    /// it constructs or returns a network client (a class with network methods, or a factory for one)
    Client,
    NotNet,
    /// the package isn't installed (and couldn't be fetched): nothing can be said
    Unchecked,
}

/// Is `spec` part of the language's standard library?
pub fn is_stdlib(lang: Lang, spec: &str) -> bool {
    use std::sync::OnceLock;
    static PY: OnceLock<HashSet<&'static str>> = OnceLock::new();
    const NODE: &[&str] = &["assert", "buffer", "child_process", "cluster", "crypto", "dgram", "dns", "events", "fs", "fs/promises",
        "http", "http2", "https", "net", "os", "path", "process", "querystring", "readline", "stream", "tls", "url", "util",
        "worker_threads", "zlib", "timers", "string_decoder", "v8", "vm", "perf_hooks", "async_hooks", "module", "inspector"];
    if spec.starts_with("<global>") {
        return true;
    }
    match lang {
        Lang::Python => PY.get_or_init(|| include_str!("../data/python_stdlib.txt").lines().collect())
            .contains(spec.split('.').next().unwrap_or("")),
        Lang::Go => !spec.split('/').next().unwrap_or("").contains('.'),
        _ => spec.starts_with("node:") || NODE.contains(&spec.split('/').next().unwrap_or("")),
    }
}

pub fn is_seed(lang: Lang, spec: &str, path: &str) -> bool {
    let sym = if path.is_empty() { spec.to_string() } else { format!("{spec}.{path}") };
    lang.seeds().iter().any(|r| r.is_match(&sym))
}

/// The package an import spec belongs to (the unit that gets summarised).
pub fn package_of(lang: Lang, spec: &str) -> String {
    match lang {
        Lang::Python => {
            let segs: Vec<&str> = spec.split('.').collect();
            const NS: &[&str] = &["google", "azure", "opentelemetry", "aws_cdk", "zope", "jaraco", "backports"];
            if NS.contains(&segs[0]) && segs.len() > 1 { format!("{}.{}", segs[0], segs[1]) } else { segs[0].to_string() }
        }
        Lang::Go => spec.to_string(),
        _ => if spec.starts_with('@') { spec.splitn(3, '/').take(2).collect::<Vec<_>>().join("/") } else {
            spec.split('/').next().unwrap_or(spec).to_string()
        },
    }
}

pub enum Target {
    Seed,
    /// another package: (spec, path inside it)
    External(String, String),
    /// this unit's own code: a method name, or a function name (bare call)
    Method(String),
    /// self.m() / this.m(): a method of the enclosing class
    SelfMethod(String),
    Function(String),
    /// a name explicitly imported from the unit's own modules: any function or method by that name
    /// (name, the segment before it: a class or module, if any)
    Own(String, Option<String>),
    Ignore,
}

/// Hosts that are documentation, specs or placeholders: never where a package sends requests.
pub fn is_doc_host(h: &str) -> bool {
    const D: &[&str] = &["github.com", "gitlab.com", "bitbucket.org", "wikipedia.org", "readthedocs.io", "readthedocs.org",
        "stackoverflow.com", "mozilla.org", "w3.org", "ietf.org", "rfc-editor.org", "python.org", "nodejs.org", "npmjs.com",
        "golang.org", "go.dev", "pkg.go.dev", "iso.org", "json-schema.org", "schema.org", "opensource.org", "apache.org",
        "creativecommons.org", "semver.org", "spdx.org", "codespeak.net", "purl.org", "purl.oclc.org", "xmlsoap.org",
        "localhost", "127.0.0.1", "0.0.0.0", "dochub.mongodb.org", "googleapis.dev", "googlesource.com", "microsoft.com"];
    let h = h.trim_start_matches("www.");
    h.starts_with("docs.") || h.starts_with("doc.") || h.starts_with("developer.") || h.starts_with("developers.")
        || h.starts_with("help.") || h.starts_with("support.") || h.starts_with("blog.") || h.starts_with("platform.")
        || h.starts_with("example.") || h.ends_with(".example") || h.ends_with(".test") || h.ends_with(".local") || h.ends_with(".invalid")
        || h.contains("example.") || D.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

/// Method names of built-in types (str, bytes, dict, list, arrays, numpy) and other names too common to
/// say which class an object is: an unknown receiver calling one of these is no evidence of anything.
pub fn is_generic_name(m: &str) -> bool {
    const G: &[&str] = &[
        "get", "set", "items", "keys", "values", "update", "pop", "copy", "clear", "setdefault", "append", "extend",
        "insert", "remove", "index", "count", "sort", "reverse", "encode", "decode", "strip", "lstrip", "rstrip",
        "split", "rsplit", "splitlines", "join", "startswith", "endswith", "lower", "upper", "replace", "format",
        "find", "rfind", "isdigit", "isoformat", "hex", "astype", "tolist", "reshape", "map", "filter", "reduce",
        "forEach", "push", "slice", "splice", "includes", "indexOf", "toString", "toJSON", "valueOf", "trim",
        "then", "catch", "finally", "bind", "call", "apply", "has", "add", "delete", "close", "open", "read",
        "write", "flush", "json", "text", "dict", "model_dump", "to_dict", "from_dict", "parse", "dumps", "loads",
        "String", "Error", "Len", "Close", "Read", "Write", "init", "run", "start", "stop", "__init__",
    ];
    G.contains(&m)
}

/// What a call points at, from inside a unit whose own code is recognised by `is_own`.
pub fn target(lang: Lang, c: &Call, fields: &HashMap<String, HashMap<String, (String, String)>>, is_own: &dyn Fn(&str) -> bool) -> Target {
    let classify = |spec: &str, path: &str| -> Target {
        if is_stdlib(lang, spec) {
            return if is_seed(lang, spec, path) { Target::Seed } else { Target::Ignore };
        }
        if is_own(spec) {
            // the unit's own module, reached through an import: a function or method by name
            let segs: Vec<&str> = path.split('.').filter(|x| !x.is_empty()).collect();
            return match segs.last() {
                Some(n) => Target::Own(n.to_string(), (segs.len() > 1).then(|| segs[segs.len() - 2].to_string())),
                None => Target::Ignore,
            };
        }
        Target::External(spec.to_string(), path.to_string())
    };
    if let Some(spec) = &c.spec {
        return classify(spec, &c.path);
    }
    // Go: c.http.Do inside a method of *Client: look up the field's declared type
    if let Some(ty) = &c.recv {
        let rest = c.path.strip_prefix("this.").unwrap_or(&c.path);
        let mut segs = rest.splitn(2, '.');
        let (first, more) = (segs.next().unwrap_or(""), segs.next());
        if let (Some(more), Some((spec, member))) = (more, fields.get(ty).and_then(|f| f.get(first))) {
            let path = if member.is_empty() { more.to_string() } else { format!("{member}.{more}") };
            return classify(spec, &path);
        }
        return Target::Method(c.path.rsplit('.').next().unwrap_or("").to_string());
    }
    let segs: Vec<&str> = c.path.split('.').collect();
    match segs.len() {
        0 => Target::Ignore,
        1 => Target::Function(segs[0].to_string()),
        2 if segs[0] == "this" => Target::SelfMethod(segs[1].to_string()),
        _ => Target::Method(segs[segs.len() - 1].to_string()),
    }
}

/// Summarise one unit (a package) from its files. `ext` answers for calls into other packages.
/// `ext(lang, spec, path)` answers for calls into other packages.
/// `native(file, call)` names the package's own compiled module a call goes into, when that module uses the
/// operating system's network functions (deps.rs reads the binary): such a call counts like a built-in one.
pub fn summarise(lang_of: &dyn Fn(&FileFacts) -> Lang, files: &[FileFacts], is_own: &dyn Fn(&str) -> bool,
                 native: &dyn Fn(&FileFacts, &Call) -> Option<String>,
                 ext: &mut dyn FnMut(Lang, &str, &str) -> Verdict) -> Summary {
    let mut fields: HashMap<String, HashMap<String, (String, String)>> = HashMap::new();
    for f in files {
        for (k, v) in &f.fields {
            fields.entry(k.clone()).or_default().extend(v.clone());
        }
    }
    // definitions: per file, qual -> (name, is_method, class)
    let mut defined = HashSet::new();
    let mut classes = HashSet::new();
    for f in files {
        for d in &f.defs {
            defined.insert(d.name.clone());
            if d.class.as_deref() == Some(d.name.as_str()) {
                classes.insert(d.name.clone());
            }
        }
    }
    // resolve every call once; external verdicts asked once per (spec, path)
    let mut ext_memo: HashMap<(String, String), Verdict> = HashMap::new();
    let mut via: BTreeMap<String, usize> = BTreeMap::new();
    // files that reach a network package's client (boto3 -> botocore, axios -> follow-redirects)
    let mut ext_net_files: HashSet<usize> = HashSet::new();
    struct C<'a> { file: usize, func: &'a str, path: &'a str, t: Target, ctor: bool, seed: Option<String>, native: Option<String> }
    let mut calls: Vec<C> = vec![];
    for (i, f) in files.iter().enumerate() {
        let lang = lang_of(f);
        for c in &f.calls {
            let t = target(lang, c, &fields, is_own);
            if let Target::External(spec, path) = &t {
                let k = (spec.clone(), path.clone());
                if !ext_memo.contains_key(&k) {
                    let v = ext(lang, spec, path);
                    if std::env::var_os("EGRESSLENS_TRACE").is_some() {
                        eprintln!("trace: {} -> {spec} {path}: {v:?}", f.path);
                    }
                    ext_memo.insert(k.clone(), v);
                }
                if matches!(ext_memo[&k], Verdict::Net | Verdict::Client) {
                    ext_net_files.insert(i);
                }
                if ext_memo[&k] == Verdict::Net {
                    *via.entry(package_of(lang, spec)).or_default() += 1;
                }
            }
            if let Target::Seed = &t {
                *via.entry(c.spec.clone().unwrap_or_default()).or_default() += 1;
            }
            let seed = matches!(t, Target::Seed).then(|| format!("{}.{}", c.spec.clone().unwrap_or_default(), c.path));
            let native = native(f, c);
            if native.is_some() {
                *via.entry("compiled code".into()).or_default() += 1;
            }
            calls.push(C { file: i, func: c.func.as_str(), path: c.path.as_str(), t, ctor: c.ctor, seed, native });
        }
    }
    // fixpoint over (file, qual) definitions
    let mut net_defs: HashSet<(usize, String)> = HashSet::new();
    let mut net_funcs: HashSet<String> = HashSet::new();
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    let mut net_file_funcs: HashSet<(usize, String)> = HashSet::new();
    let mut net_methods: HashSet<String> = HashSet::new();
    // a bare call resolves to a function in the same file (Python, JS: anything else must be imported, or
    // it's a builtin like open()); in Go, to the whole package
    let go = files.first().map(|f| lang_of(f) == Lang::Go).unwrap_or(false);
    let defs: Vec<(usize, &crate::extract::Def)> = files.iter().enumerate().flat_map(|(i, f)| f.defs.iter().map(move |d| (i, d))).collect();
    let def_index: HashMap<(usize, &str), &crate::extract::Def> = defs.iter().map(|(i, d)| ((*i, d.qual.as_str()), *d)).collect();
    // how many classes define each method name; which (class, method) pairs are network
    let mut method_defs: HashMap<&str, usize> = HashMap::new();
    let mut class_methods: HashSet<(&str, &str)> = HashSet::new();
    for (_, d) in &defs {
        if let Some(cl) = &d.class {
            if cl != &d.name {
                *method_defs.entry(d.name.as_str()).or_default() += 1;
                class_methods.insert((cl.as_str(), d.name.as_str()));
            }
        }
    }
    // class hierarchy (by name, within the package) and self.attr = obj.method aliases
    let mut bases: HashMap<&str, Vec<&str>> = HashMap::new();
    for (_, d) in &defs {
        if d.class.as_deref() == Some(d.name.as_str()) && !d.bases.is_empty() {
            bases.entry(d.name.as_str()).or_default().extend(d.bases.iter().map(|b| b.as_str()));
        }
    }
    let lineage = |cl: &str| -> Vec<String> {
        let mut out = vec![cl.to_string()];
        let mut i = 0;
        while i < out.len() && out.len() < 32 {
            for b in bases.get(out[i].as_str()).into_iter().flatten() {
                if !out.iter().any(|x| x == b) {
                    out.push(b.to_string());
                }
            }
            i += 1;
        }
        out
    };
    let mut aliases: HashMap<(String, String), String> = HashMap::new();
    for f in files {
        for (c, a, m) in &f.aliases {
            aliases.entry((c.clone(), a.clone())).or_insert(m.clone());
        }
    }
    let mut net_class_methods: HashSet<(String, String)> = HashSet::new();
    let mut net_method_count: HashMap<String, usize> = HashMap::new();
    // a method reached through an unknown object: only when the name is unambiguous in this package
    let unknown_receiver_net = |m: &str, net_method_count: &HashMap<String, usize>| -> bool {
        if m.starts_with("__") {
            return false;
        }
        let net = net_method_count.get(m).copied().unwrap_or(0);
        let total = method_defs.get(m).copied().unwrap_or(0);
        // a distinctive name (handle_request, _retryable_write) is evidence on its own; a common one (run,
        // get, close) only when most classes defining it in this package reach the network
        if is_generic_name(m) { net > 0 && net * 2 >= total } else { net > 0 }
    };
    let class_of = |file: usize, func: &str| -> Option<String> {
        def_index.get(&(file, func)).and_then(|d| d.class.clone())
            .or_else(|| func.rsplit_once('.').map(|(cl, _)| cl.rsplit('.').next().unwrap_or(cl).to_string()))
    };
    // methods without a body of their own: a Protocol's or interface's stub (`def request(self): ...`) or an abstract
    // `raise NotImplementedError`. The work is in the classes implementing it, so a call to one goes by name
    // (urllib3's `conn: BaseHTTPConnection; conn.request()` runs HTTPConnection.request)
    // A getter makes no calls either, so an empty body only counts on an interface (a Protocol or ABC subclass).
    let busy: HashSet<(usize, &str)> = calls.iter().filter(|c| c.path != "NotImplementedError").map(|c| (c.file, c.func)).collect();
    let raises: HashSet<(usize, &str)> = calls.iter().filter(|c| c.path == "NotImplementedError").map(|c| (c.file, c.func)).collect();
    let interface = |cl: &str| bases.get(cl).is_some_and(|bs| bs.iter()
        .any(|b| matches!(b.split('[').next().unwrap_or("").rsplit('.').next(), Some("Protocol" | "ABC"))));
    let stubs: HashSet<(&str, &str)> = defs.iter()
        .filter(|(i, d)| d.class.as_deref().is_some_and(|cl| cl != d.name && !busy.contains(&(*i, d.qual.as_str()))
            && (raises.contains(&(*i, d.qual.as_str())) || interface(cl))))
        .map(|(_, d)| (d.class.as_deref().unwrap_or(""), d.name.as_str())).collect();
    // Calls the package's own code can't answer, judged by the code outside it that they reach (call index -> why):
    let mut outside: HashMap<usize, String> = HashMap::new();
    let imported_of: Vec<HashMap<&str, (&str, &str)>> = files.iter()
        .map(|f| f.imported.iter().map(|(l, s, m)| (l.as_str(), (s.as_str(), m.as_str()))).collect()).collect();
    // 1. a method inherited from a standard-library class: urllib3's HTTPConnection(http.client.HTTPConnection)
    //    calling super().putrequest(). (Not from another package's class: what that package's summary says about a
    //    name it doesn't define is a guess, and lxml's compiled ElementBase would make every docx element network.)
    for (ci, c) in calls.iter().enumerate() {
        let (m, from_base) = match &c.t {
            Target::SelfMethod(m) => (m, 0),
            Target::Method(m) if c.path.strip_prefix("super.") == Some(m.as_str()) => (m, 1),
            _ => continue,
        };
        let Some(cl) = class_of(c.file, c.func) else { continue };
        let line = lineage(&cl);
        let line = &line[from_base.min(line.len())..];
        // defined (or aliased) inside the package: the fixpoint follows it there
        if line.iter().any(|k| class_methods.contains(&(k.as_str(), m.as_str())) || aliases.contains_key(&(k.clone(), m.clone()))) {
            continue;
        }
        let lang = lang_of(&files[c.file]);
        for base in line.iter().filter(|k| !classes.contains(k.as_str())) {
            let (head, rest) = base.split_once('.').unwrap_or((base, ""));
            let Some(&(spec, member)) = imported_of[c.file].get(head) else { continue };
            let path = [member, rest, m.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(".");
            if is_stdlib(lang, spec) && is_seed(lang, spec, &path) {
                outside.insert(ci, format!("{spec}.{path} (built-in, inherited)"));
                break;
            }
        }
    }
    // 2. a client from another package, then a method on it: requests' `conn = self.poolmanager.connection_from_url(u)`
    //    then `conn.urlopen(..)`. The receiver's type is lost on the way, but the file got a client from that package:
    //    a method name this package doesn't define, too distinctive to be a plain value's, is judged by that package.
    let mut client_specs: Vec<BTreeSet<String>> = vec![BTreeSet::new(); files.len()];
    for c in &calls {
        if let Target::External(spec, path) = &c.t {
            if ext_memo.get(&(spec.clone(), path.clone())) == Some(&Verdict::Client) {
                client_specs[c.file].insert(spec.clone());
            }
        }
    }
    for (ci, c) in calls.iter().enumerate() {
        let Target::Method(m) = &c.t else { continue };
        if outside.contains_key(&ci) || method_defs.contains_key(m.as_str()) || defined.contains(m) || is_generic_name(m) || m.starts_with("__") {
            continue;
        }
        let lang = lang_of(&files[c.file]);
        for spec in &client_specs[c.file] {
            let q = format!("{EXPLICIT}{m}");
            let v = *ext_memo.entry((spec.clone(), q.clone())).or_insert_with(|| ext(lang, spec, &q));
            if v == Verdict::Net {
                outside.insert(ci, format!("{spec}.{m} (on a client from {spec})"));
                break;
            }
        }
    }
    loop {
        let mut changed = false;
        for (ci, c) in calls.iter().enumerate() {
            // constructing a client isn't a network call: it mustn't make the constructor's caller "network"
            // (otherwise every __init__ that builds an http client would, by name, taint all __init__s)
            if c.func == "<module>" || c.ctor && !matches!(c.t, Target::Seed) && c.native.is_none() || net_defs.contains(&(c.file, c.func.to_string())) {
                continue;
            }
            let hit = c.native.is_some() || outside.contains_key(&ci) || match &c.t {
                Target::Seed => true,
                Target::External(spec, path) => ext_memo.get(&(spec.clone(), path.clone())) == Some(&Verdict::Net),
                Target::Method(m) => unknown_receiver_net(m, &net_method_count),
                Target::SelfMethod(m) => {
                    match class_of(c.file, c.func) {
                        Some(cl) => {
                            let line = lineage(&cl);
                            // the nearest class in the hierarchy that defines it; else an alias (self._post = client.post)
                            if let Some(owner) = line.iter().find(|k| class_methods.contains(&(k.as_str(), m.as_str()))) {
                                net_class_methods.contains(&(owner.clone(), m.clone()))
                                    || stubs.contains(&(owner.as_str(), m.as_str())) && unknown_receiver_net(m, &net_method_count)
                            } else if let Some(t) = line.iter().find_map(|k| aliases.get(&(k.clone(), m.clone()))) {
                                unknown_receiver_net(t, &net_method_count)
                            } else {
                                unknown_receiver_net(m, &net_method_count) // defined outside the package
                            }
                        }
                        None => unknown_receiver_net(m, &net_method_count),
                    }
                }
                // an imported function; Class.method of an imported class; or module.function
                Target::Own(n, None) => net_funcs.contains(n.as_str()),
                Target::Own(n, Some(owner)) => {
                    if class_methods.contains(&(owner.as_str(), n.as_str())) {
                        net_class_methods.contains(&(owner.clone(), n.clone()))
                            || stubs.contains(&(owner.as_str(), n.as_str())) && unknown_receiver_net(n, &net_method_count)
                    } else if classes.contains(owner.as_str()) {
                        unknown_receiver_net(n, &net_method_count) // inherited
                    } else {
                        net_funcs.contains(n.as_str()) || unknown_receiver_net(n, &net_method_count)
                    }
                }
                Target::Function(n) => if go { net_funcs.contains(n.as_str()) } else { net_file_funcs.contains(&(c.file, n.clone())) },
                Target::Ignore => false,
            };
            if hit {
                net_defs.insert((c.file, c.func.to_string()));
                let reason = if let Some(m) = &c.native { format!("{m} (compiled, uses the network)") }
                    else if let Some(w) = outside.get(&ci) { w.clone() } else { match &c.t {
                    Target::Seed => format!("{} (built-in)", c.seed.clone().unwrap_or_default()),
                    Target::External(spec, path) => format!("{spec}.{path}"),
                    Target::Method(m) => format!("?.{m}"),
                    Target::SelfMethod(m) => format!("self.{m}"),
                    Target::Own(n, o) => o.as_ref().map(|o| format!("{o}.{n}")).unwrap_or(n.clone()),
                    Target::Function(n) => n.clone(),
                    Target::Ignore => String::new(),
                } };
                why.entry(c.func.to_string()).or_insert(reason);
                if let Some(d) = def_index.get(&(c.file, c.func)) {
                    if d.class.is_some() && d.class.as_deref() != Some(d.name.as_str()) {
                        net_methods.insert(d.name.clone());
                        if net_class_methods.insert((d.class.clone().unwrap(), d.name.clone())) {
                            *net_method_count.entry(d.name.clone()).or_default() += 1;
                        }
                    } else {
                        net_funcs.insert(d.name.clone());
                        net_file_funcs.insert((c.file, d.name.clone()));
                    }
                } else if let Some(name) = c.func.rsplit('.').next() {
                    // nested function or arrow assigned to a property
                    net_funcs.insert(name.to_string());
                    net_file_funcs.insert((c.file, name.to_string()));
                }
                changed = true;
            }
        }
        // a network function defined inside another and handed on as a value, not called by name (aiohttp's
        // `handler = _connect_and_send_request; await handler(req)` in ClientSession._request): the enclosing
        // function is where it runs
        for (i, d) in &defs {
            let Some((parent, _)) = d.qual.rsplit_once('.') else { continue };
            if d.class.is_some() || !net_defs.contains(&(*i, d.qual.clone())) || net_defs.contains(&(*i, parent.to_string())) {
                continue;
            }
            let Some(p) = def_index.get(&(*i, parent)) else { continue };
            net_defs.insert((*i, parent.to_string()));
            why.entry(parent.to_string()).or_insert_with(|| d.name.clone());
            if p.class.is_some() && p.class.as_deref() != Some(p.name.as_str()) {
                net_methods.insert(p.name.clone());
                if net_class_methods.insert((p.class.clone().unwrap_or_default(), p.name.clone())) {
                    *net_method_count.entry(p.name.clone()).or_default() += 1;
                }
            } else {
                net_funcs.insert(p.name.clone());
                net_file_funcs.insert((*i, p.name.clone()));
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let mut net_classes: HashSet<String> = net_class_methods.iter().filter(|(_, m)| !m.starts_with("__") || m == "__init__" || m == "__call__")
        .map(|(c, _)| c.clone()).collect();
    // inherited: Anthropic(SyncAPIClient) is a client; Anthropic.post is SyncAPIClient.post
    let mut inherited: Vec<(String, String)> = vec![];
    for cl in &classes {
        let line = lineage(cl);
        if line.len() < 2 {
            continue;
        }
        if line[1..].iter().any(|a| net_classes.contains(a)) {
            for a in &line[1..] {
                for (_, m) in net_class_methods.iter().filter(|(k, _)| k == a) {
                    if !class_methods.contains(&(cl.as_str(), m.as_str())) {
                        inherited.push((cl.clone(), m.clone()));
                    }
                }
            }
        }
    }
    let mut inherited_pairs: HashSet<String> = HashSet::new();
    for (cl, m) in inherited {
        inherited_pairs.insert(format!("{cl}.{m}"));
        net_class_methods.insert((cl, m));
    }
    // a client is a class whose job is the network: a real share of its methods reach it (httpx.Client,
    // MongoClient), not one with a network corner (docx.Document fetching a picture by URL)
    let mut own_count: HashMap<&str, usize> = HashMap::new();
    for (c, m) in &class_methods {
        if !m.starts_with("__") {
            *own_count.entry(*c).or_default() += 1;
        }
    }
    let mut net_count: HashMap<&str, usize> = HashMap::new();
    for (c, m) in &net_class_methods {
        if !m.starts_with("__") || m == "__init__" || m == "__call__" || m == "__aenter__" || m == "__enter__" {
            *net_count.entry(c.as_str()).or_default() += 1;
        }
    }
    net_classes = net_count.iter().filter(|(c, n)| {
        let inherited = inherited_pairs.iter().filter(|p| p.starts_with(&format!("{c}."))).count();
        let all = own_count.get(*c).copied().unwrap_or(0) + inherited;
        **n * 4 >= all.max(1) || **n >= 3
    }).map(|(c, _)| c.to_string()).collect();
    // factories: functions that construct a network class (own, or another package's client)
    let mut net_factories = HashSet::new();
    for c in &calls {
        if !c.ctor && !matches!(&c.t, Target::External(..)) {
            continue;
        }
        let hit = match &c.t {
            Target::Function(n) | Target::Own(n, _) | Target::Method(n) => c.ctor && net_classes.contains(n.as_str()),
            Target::External(spec, path) => matches!(ext_memo.get(&(spec.clone(), path.clone())), Some(Verdict::Client)),
            _ => false,
        };
        if hit {
            if let Some(name) = c.func.rsplit('.').next() {
                if name != "<module>" && !name.starts_with("__") {
                    net_factories.insert(name.to_string());
                }
            }
        }
    }
    let mut reexports = HashMap::new();
    for f in files {
        for (local, spec, member) in &f.imported {
            if !is_own(spec) && !defined.contains(local) {
                reexports.insert(local.clone(), (spec.clone(), member.clone()));
            }
        }
    }
    // centric: networking is what this package is about (an SDK, a client, a driver), so names it creates at
    // runtime (motor's find, boto3's put_object, axios.get) are network calls; a package with a network
    // corner (scikit-image downloading sample data) isn't
    let mut net_files: HashSet<usize> = net_defs.iter().map(|(f, _)| *f).collect();
    net_files.extend(ext_net_files);
    // weighted by code: motor's one big core.py wrapping pymongo is most of motor
    let weight = |i: usize| files[i].defs.len() + files[i].calls.len() / 4 + 1;
    let total: usize = (0..files.len()).map(weight).sum();
    let share = net_files.iter().map(|&i| weight(i)).sum::<usize>() as f64 / total.max(1) as f64;
    let centric = !net_files.is_empty() && share >= 0.25;
    let network = !net_defs.is_empty() || centric;
    // where the package connects: URLs in the code that does networking, not links in error messages
    let mut hosts: BTreeMap<String, usize> = BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        let in_net_file = net_files.contains(&i);
        for (func, h, _) in &f.urls {
            if is_doc_host(h) {
                continue;
            }
            let weight = if net_defs.contains(&(i, func.clone())) { 4 } else if in_net_file || func == "<module>" { 1 } else { 0 };
            if weight > 0 {
                *hosts.entry(h.clone()).or_default() += weight;
            }
        }
    }
    let top = |m: BTreeMap<String, usize>, n: usize| {
        let mut v: Vec<(String, usize)> = m.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter().take(n).map(|(k, _)| k).collect::<Vec<_>>()
    };
    let mut methods: HashSet<String> = class_methods.iter().map(|(c, m)| format!("{c}.{m}")).collect();
    methods.extend(inherited_pairs);
    let net_pairs: HashSet<String> = net_class_methods.iter().map(|(c, m)| format!("{c}.{m}")).collect();
    let mut sql_drivers: Vec<String> = files.iter().flat_map(|f| f.sql_drivers.iter().cloned()).collect();
    sql_drivers.sort();
    sql_drivers.dedup();
    Summary { network, centric, net_funcs, net_methods, net_classes, defined, classes, net_factories, reexports, why, methods, net_pairs,
        hosts: top(hosts, 12), via: top(via, 4), files: files.len(), sql_drivers }
}

/// Prefix of a `query` path asking only what the package's own source shows: `!urlopen` is network if a function
/// or method by that name reaches the network, never by the guess made for names it doesn't define.
pub const EXPLICIT: &str = "!";

/// What does calling `path` inside a summarised package do? `None`: the name is re-exported from
/// another package, ask that one (`Summary::reexports`).
pub fn query(s: &Summary, path: &str) -> Option<Verdict> {
    if let Some(name) = path.strip_prefix(EXPLICIT) {
        return Some(if s.network && (s.net_funcs.contains(name) || s.net_methods.contains(name)) { Verdict::Net } else { Verdict::NotNet });
    }
    let segs: Vec<&str> = path.split('.').filter(|x| !x.is_empty()).collect();
    let Some(name) = segs.last().copied() else {
        return Some(if s.centric { Verdict::Client } else { Verdict::NotNet }); // the module itself, called
    };
    if !s.network {
        return Some(Verdict::NotNet);
    }
    // a functional option (Go's WithContext(ctx), WithTimeout(d)) only builds a value for a later call
    let b = name.as_bytes();
    if b.len() > 4 && name.starts_with("With") && b[4].is_ascii_uppercase() {
        // on a client (github.NewClient(nil).WithAuthToken(t)) it returns a configured client
        if segs.len() > 1 {
            return query(s, &segs[..segs.len() - 1].join(".")).map(|v| if v == Verdict::NotNet { v } else { Verdict::Client });
        }
        return Some(Verdict::NotNet);
    }
    let explicit = |n: &str| s.net_funcs.contains(n) || s.net_methods.contains(n);
    // a chain through the result of a call: resp = client.get(u); resp.headers.get(..) is on a response, not
    // the client; s3 = boto3.client("s3"); s3.put_object(..) is on a client
    for (i, seg) in segs.iter().take(segs.len().saturating_sub(1)).enumerate() {
        // the first segment is usually a module or class; only a function's result counts there
        if i == 0 && !(s.net_funcs.contains(*seg) || s.net_factories.contains(*seg)) {
            continue;
        }
        if s.classes.contains(*seg) {
            continue;
        }
        if s.net_factories.contains(*seg) {
            return Some(if s.defined.contains(name) && !explicit(name) { Verdict::NotNet } else { Verdict::Net });
        }
        if explicit(seg) {
            return Some(Verdict::NotNet); // the network call is the inner one, reported on its own
        }
        if s.defined.contains(*seg) {
            // a property or method's result: its type is unknown, so only a distinctive network name counts
            return Some(if explicit(name) && !is_generic_name(name) { Verdict::Net } else { Verdict::NotNet });
        }
    }
    // a method on a class: judge the class's own method if that pair is known
    if s.net_funcs.contains(name) || (segs.len() == 1 && s.net_methods.contains(name)) {
        return Some(Verdict::Net);
    }
    if segs.len() > 1 && s.net_methods.contains(name) {
        // Class.method directly (Session.get): judge that class; through attributes (OpenAI.chat.completions.create)
        // the receiver's class isn't known, so the method name decides
        // the class's own method decides; an inherited one (SOCKSProxy.handle_request from ConnectionPool) goes by name
        let pair = format!("{}.{name}", segs[segs.len() - 2]);
        return Some(if s.methods.contains(&pair) && !s.net_pairs.contains(&pair) { Verdict::NotNet } else { Verdict::Net });
    }
    if s.classes.contains(name) {
        return Some(if s.net_classes.contains(name) { Verdict::Client } else { Verdict::NotNet });
    }
    if s.net_factories.contains(name) {
        return Some(Verdict::Client);
    }
    if s.defined.contains(name) {
        return Some(Verdict::NotNet);
    }
    // the first segment, or the name, comes from another package
    if s.reexports.contains_key(segs[0]) || s.reexports.contains_key(name) {
        return None;
    }
    // not defined in source (created at runtime, compiled); a method of a plain value (bytes.decode on a
    // field, str.split) is not an API call even in a networking package
    const VALUE: &[&str] = &["decode", "encode", "strip", "lstrip", "rstrip", "split", "rsplit", "splitlines", "join",
        "startswith", "endswith", "lower", "upper", "replace", "format", "isdigit", "isoformat", "hex", "astype", "tolist",
        "reshape", "items", "keys", "values", "append", "extend", "json", "text", "toString", "trim", "slice", "includes",
        "indexOf", "copy", "setdefault", "removeprefix", "removesuffix", "tell", "seek", "get",
        "model_dump", "model_dump_json", "model_validate", "model_validate_json", "model_copy", "to_dict", "from_dict",
        "dict", "parse_obj", "to_json", "from_json"];
    if segs.len() > 1 && VALUE.contains(&name) {
        return Some(Verdict::NotNet);
    }
    Some(if s.centric { Verdict::Net } else { Verdict::NotNet })
}
