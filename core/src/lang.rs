//! Per-language knowledge: grammar, ecosystem, which syntax nodes matter, and how to read imports.
//! To add a language: add a variant, its grammar crate, node-type names, and an import parser.

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub spec: String,   // import path: "stripe", "@aws-sdk/client-s3", "net/http", "google.genai"
    pub member: String, // imported member, dotted: "Stripe", "S3Client" ("" = the module itself)
    pub arg: Option<String>, // first string argument of the call that created it: boto3.client("s3")
    pub host: Option<String>, // URL host baked into it: req := http.NewRequest("POST", "https://api.x.com")
}

impl Lang {
    pub fn from_path(path: &str) -> Option<Lang> {
        let ext = path.rsplit('.').next()?.to_ascii_lowercase();
        if path.ends_with(".d.ts") || path.ends_with(".min.js") {
            return None;
        }
        Some(match ext.as_str() {
            "py" => Lang::Python,
            "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "go" => Lang::Go,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Python => "python",
            Lang::JavaScript => "javascript",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::Go => "go",
        }
    }

    pub fn ecosystem(self) -> &'static str {
        match self {
            Lang::Python => "pypi",
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => "npm",
            Lang::Go => "go",
        }
    }

    pub fn grammar(self) -> tree_sitter::Language {
        match self {
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
        }
    }

    pub fn is_js(self) -> bool {
        matches!(self, Lang::JavaScript | Lang::TypeScript | Lang::Tsx)
    }

    /// Test files are skipped by default: they mostly call mocks, not real services.
    pub fn is_test_file(self, rel: &str) -> bool {
        static RX: OnceLock<Regex> = OnceLock::new();
        let rx = RX.get_or_init(|| {
            Regex::new(r"(^|/)(tests?|__tests__|__mocks__|spec|testdata|fixtures?)/|[._-](test|spec)\.[a-z]+$|_test\.go$|(^|/)test_[^/]*\.py$|(^|/)conftest\.py$")
                .unwrap()
        });
        rx.is_match(rel)
    }

    pub fn function_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["function_definition"],
            Lang::Go => &["function_declaration", "method_declaration"],
            _ => &["function_declaration", "generator_function_declaration", "method_definition", "arrow_function",
                   "function_expression", "function"],
        }
    }

    pub fn class_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["class_definition"],
            Lang::Go => &[],
            _ => &["class_declaration", "class", "abstract_class_declaration"],
        }
    }

    pub fn call_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["call"],
            Lang::Go => &["call_expression"],
            _ => &["call_expression", "new_expression"],
        }
    }

    pub fn string_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["string"],
            Lang::Go => &["interpreted_string_literal", "raw_string_literal"],
            _ => &["string", "template_string"],
        }
    }

    pub fn import_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["import_statement", "import_from_statement"],
            Lang::Go => &["import_declaration"],
            _ => &["import_statement"],
        }
    }

    pub fn decl_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => &["assignment", "with_item", "as_pattern"],
            Lang::Go => &["short_var_declaration", "var_spec", "assignment_statement"],
            _ => &["variable_declarator", "assignment_expression", "public_field_definition", "field_definition"],
        }
    }

    /// Typed parameters: (node kind, name field, type field). `c *sqs.Client`, `s3: S3Client`, `client: httpx.AsyncClient`
    pub fn param_kinds(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            Lang::Python => &[("typed_parameter", "", "type"), ("typed_default_parameter", "name", "type")],
            Lang::Go => &[("parameter_declaration", "name", "type")],
            _ => &[("required_parameter", "pattern", "type"), ("optional_parameter", "pattern", "type"),
                   ("public_field_definition", "name", "type")],
        }
    }

    pub fn globals(self) -> &'static [(&'static str, &'static str)] {
        if self.is_js() {
            &[("fetch", "<global>.fetch"), ("XMLHttpRequest", "<global>.XMLHttpRequest"), ("WebSocket", "<global>.WebSocket"),
              ("EventSource", "<global>.EventSource"), ("navigator.sendBeacon", "<global>.fetch")]
        } else {
            &[]
        }
    }

    /// Import statement text -> [(local name, binding)]; local name None = side-effect import.
    pub fn parse_import(self, text: &str) -> Vec<(Option<String>, Binding)> {
        match self {
            Lang::Python => py_import(text),
            Lang::Go => go_import(text),
            _ => js_import(text),
        }
    }
}

fn b(spec: &str, member: &str) -> Binding {
    Binding { spec: spec.to_string(), member: member.to_string(), arg: None, host: None }
}

fn js_import(text: &str) -> Vec<(Option<String>, Binding)> {
    static RX: OnceLock<[Regex; 5]> = OnceLock::new();
    let [from, bare, default, ns, named] = RX.get_or_init(|| {
        [
            Regex::new(r#"from\s*['"]([^'"]+)['"]"#).unwrap(),
            Regex::new(r#"^\s*import\s*['"]([^'"]+)['"]"#).unwrap(),
            Regex::new(r"^\s*import\s+([\w$]+)\s*(,|from)").unwrap(),
            Regex::new(r"\*\s*as\s+([\w$]+)").unwrap(),
            Regex::new(r"\{([^}]*)\}").unwrap(),
        ]
    });
    let (src, head) = if let Some(m) = from.captures(text) {
        (m.get(1).unwrap().as_str(), &text[..m.get(0).unwrap().start()])
    } else if let Some(m) = bare.captures(text) {
        return vec![(None, b(m.get(1).unwrap().as_str(), ""))];
    } else {
        return vec![];
    };
    if head.trim_start().starts_with("import type") {
        return vec![];
    }
    let mut out = vec![];
    if let Some(m) = default.captures(text) {
        out.push((Some(m[1].to_string()), b(src, "default")));
    }
    if let Some(m) = ns.captures(head) {
        out.push((Some(m[1].to_string()), b(src, "")));
    }
    if let Some(m) = named.captures(head) {
        for item in m[1].split(',') {
            let item = item.trim().trim_start_matches("type ").trim();
            if item.is_empty() {
                continue;
            }
            let parts: Vec<&str> = item.split(" as ").map(|s| s.trim()).collect();
            out.push((Some(parts[parts.len() - 1].to_string()), b(src, parts[0])));
        }
    }
    if out.is_empty() {
        out.push((None, b(src, "")));
    }
    out
}

fn py_import(text: &str) -> Vec<(Option<String>, Binding)> {
    let text: String = text.replace(['(', ')', '\\', '\n'], " ");
    let t = text.trim();
    let mut out = vec![];
    if let Some(rest) = t.strip_prefix("from ") {
        let mut it = rest.splitn(2, " import ");
        let module = it.next().unwrap_or("").trim();
        let names = it.next().unwrap_or("");
        if module.starts_with('.') {
            return out; // relative: the project itself
        }
        for item in names.split(',') {
            let item = item.trim();
            if item.is_empty() || item == "*" {
                continue;
            }
            let parts: Vec<&str> = item.split(" as ").map(|s| s.trim()).collect();
            out.push((Some(parts[parts.len() - 1].to_string()), b(module, parts[0])));
        }
    } else if let Some(rest) = t.strip_prefix("import ") {
        for item in rest.split(',') {
            let parts: Vec<&str> = item.trim().split(" as ").map(|s| s.trim()).collect();
            let module = parts[0];
            if module.is_empty() {
                continue;
            }
            if parts.len() > 1 {
                out.push((Some(parts[1].to_string()), b(module, "")));
            } else {
                // `import a.b.c` binds `a`; chains like a.b.c.f() resolve through the full path
                out.push((Some(module.to_string()), b(module, "")));
                let head = module.split('.').next().unwrap();
                out.push((Some(head.to_string()), b(head, "")));
            }
        }
    }
    out
}

fn go_import(text: &str) -> Vec<(Option<String>, Binding)> {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r#"(?m)^\s*(?:import\s*)?(?:\(\s*)?([\w.]+\s+)?"([^"]+)""#).unwrap());
    let ver = Regex::new(r"^v\d+$").unwrap();
    let mut out = vec![];
    for m in rx.captures_iter(text) {
        let path = &m[2];
        let alias = m.get(1).map(|a| a.as_str().trim().to_string()).unwrap_or_default();
        if alias == "_" || alias == "." {
            continue;
        }
        let alias = if alias.is_empty() {
            let segs: Vec<&str> = path.split('/').filter(|s| !ver.is_match(s)).collect();
            let last = segs.last().copied().unwrap_or(path);
            last.trim_start_matches("go-").trim_end_matches("-go").replace(['-', '.'], "")
        } else {
            alias
        };
        out.push((Some(alias), b(path, "")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports() {
        let v = Lang::TypeScript.parse_import(r#"import Stripe, { S3Client as S3 } from "stripe";"#);
        assert_eq!(v[0].0.as_deref(), Some("Stripe"));
        assert_eq!(v[1].0.as_deref(), Some("S3"));
        assert_eq!(v[1].1.member, "S3Client");
        let v = Lang::Python.parse_import("from google import genai as g");
        assert_eq!(v[0].0.as_deref(), Some("g"));
        assert_eq!(v[0].1.spec, "google");
        let v = Lang::Go.parse_import("import (\n \"net/http\"\n stripe \"github.com/stripe/stripe-go/v76\"\n \"github.com/aws/aws-sdk-go-v2/service/s3\"\n)");
        assert_eq!(v[0].0.as_deref(), Some("http"));
        assert_eq!(v[1].0.as_deref(), Some("stripe"));
        assert_eq!(v[2].0.as_deref(), Some("s3"));
    }
}
