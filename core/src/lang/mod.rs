//! Per-language knowledge: grammar, ecosystem, which syntax nodes matter, how to read imports, and the
//! language's own built-in network functions (the only network knowledge EgressLens starts from).
//! Each language's rules live in its own file (python.rs, go.rs, js.rs); this file holds what they share
//! and sends each question to the right file.
//! To add a language: add a variant, its grammar crate, and a file with its node-type names, import parser and seeds.

mod go;
mod js;
mod python;

/// `PyKind`, `GoKind`, `JsKind` (node kinds) and `PyField`, `GoField`, `JsField` (field names), generated
/// by `build.rs` from each grammar's node-types.json. The rule files name kinds through them, so a kind a
/// grammar update renames or removes stops the build instead of silently matching nothing.
mod kinds {
    include!(concat!(env!("OUT_DIR"), "/kinds.rs"));
}

/// In `PARAM_KINDS`: the parameter's name is a plain child, not a named field (Python's `typed_parameter`).
const NO_FIELD: &str = "";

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
    /// configuration its address comes from: req := http.NewRequest("GET", fmt.Sprintf("%s/x", cfg.Endpoint)),
    /// client = httpx.AsyncClient(base_url=settings.API_URL)
    pub cfg: Option<String>,
}

/// A binding with no argument, host or configuration: what an import statement creates.
fn b(spec: &str, member: &str) -> Binding {
    Binding { spec: spec.to_string(), member: member.to_string(), arg: None, host: None, cfg: None }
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
            Lang::Python => python::grammar(),
            Lang::Go => go::grammar(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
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
            Lang::Python => python::FUNCTION_KINDS,
            Lang::Go => go::FUNCTION_KINDS,
            _ => js::FUNCTION_KINDS,
        }
    }

    pub fn class_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::CLASS_KINDS,
            Lang::Go => go::CLASS_KINDS,
            _ => js::CLASS_KINDS,
        }
    }

    pub fn call_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::CALL_KINDS,
            Lang::Go => go::CALL_KINDS,
            _ => js::CALL_KINDS,
        }
    }

    pub fn string_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::STRING_KINDS,
            Lang::Go => go::STRING_KINDS,
            _ => js::STRING_KINDS,
        }
    }

    pub fn import_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::IMPORT_KINDS,
            Lang::Go => go::IMPORT_KINDS,
            _ => js::IMPORT_KINDS,
        }
    }

    pub fn decl_kinds(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::DECL_KINDS,
            Lang::Go => go::DECL_KINDS,
            _ => js::DECL_KINDS,
        }
    }

    /// Typed parameters: (node kind, name field, type field). `c *sqs.Client`, `s3: S3Client`, `client: httpx.AsyncClient`
    pub fn param_kinds(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            Lang::Python => python::PARAM_KINDS,
            Lang::Go => go::PARAM_KINDS,
            _ => js::PARAM_KINDS,
        }
    }

    pub fn globals(self) -> &'static [(&'static str, &'static str)] {
        if self.is_js() { js::GLOBALS } else { &[] }
    }

    /// The standard library's OUTBOUND network functions, as regexes on "<module>.<member chain>".
    /// Everything else is found by following code to these. Inbound ones (listen, bind, serve) are
    /// deliberately absent: a server receives traffic, it doesn't call out.
    pub fn seeds(self) -> &'static [Regex] {
        static PY: OnceLock<Vec<Regex>> = OnceLock::new();
        static JS: OnceLock<Vec<Regex>> = OnceLock::new();
        static GO: OnceLock<Vec<Regex>> = OnceLock::new();
        let mk = |v: &[&str]| v.iter().map(|r| Regex::new(r).unwrap()).collect::<Vec<_>>();
        match self {
            Lang::Python => PY.get_or_init(|| mk(python::SEEDS)),
            Lang::Go => GO.get_or_init(|| mk(go::SEEDS)),
            _ => JS.get_or_init(|| mk(js::SEEDS)),
        }
    }

    /// Modules worth parsing a file for even before any package is known to be network-capable.
    pub fn seed_tokens(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::SEED_TOKENS,
            Lang::Go => go::SEED_TOKENS,
            _ => js::SEED_TOKENS,
        }
    }

    /// Environment-variable accessors: a file reading config is worth parsing.
    pub fn env_tokens(self) -> &'static [&'static str] {
        match self {
            Lang::Python => python::ENV_TOKENS,
            Lang::Go => go::ENV_TOKENS,
            _ => js::ENV_TOKENS,
        }
    }

    /// Import statement text -> [(local name, binding)]; local name None = side-effect import.
    pub fn parse_import(self, text: &str) -> Vec<(Option<String>, Binding)> {
        match self {
            Lang::Python => python::parse_import(text),
            Lang::Go => go::parse_import(text),
            _ => js::parse_import(text),
        }
    }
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
