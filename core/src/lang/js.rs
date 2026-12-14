//! JavaScript, TypeScript and TSX (one set of rules): tree-sitter node kinds, built-in network
//! functions, globals, and how imports bind names.

use super::{b, Binding};
use regex::Regex;
use std::sync::OnceLock;

pub const FUNCTION_KINDS: &[&str] = &["function_declaration", "generator_function_declaration", "method_definition", "arrow_function",
                                      "function_expression", "function"];
pub const CLASS_KINDS: &[&str] = &["class_declaration", "class", "abstract_class_declaration"];
pub const CALL_KINDS: &[&str] = &["call_expression", "new_expression"];
pub const STRING_KINDS: &[&str] = &["string", "template_string"];
pub const IMPORT_KINDS: &[&str] = &["import_statement"];
pub const DECL_KINDS: &[&str] = &["variable_declarator", "assignment_expression", "public_field_definition", "field_definition"];
pub const PARAM_KINDS: &[(&str, &str, &str)] = &[("required_parameter", "pattern", "type"), ("optional_parameter", "pattern", "type"),
                                                 ("public_field_definition", "name", "type")];

/// Network functions that need no import: (name in code, the symbol it stands for)
pub const GLOBALS: &[(&str, &str)] = &[("fetch", "<global>.fetch"), ("XMLHttpRequest", "<global>.XMLHttpRequest"),
                                       ("WebSocket", "<global>.WebSocket"), ("EventSource", "<global>.EventSource"),
                                       ("navigator.sendBeacon", "<global>.fetch")];

pub const SEEDS: &[&str] = &[
    r"^(node:)?https?\.(request|get)$",
    r"^(node:)?(net|tls)\.(connect|createConnection|Socket\.connect)$",
    r"^(node:)?http2\.connect$",
    r"^(node:)?dgram\.createSocket\.send$",
    r"^<global>\.(fetch|WebSocket|XMLHttpRequest|EventSource|sendBeacon)$",
];

pub const SEED_TOKENS: &[&str] = &["fetch(", "WebSocket(", "XMLHttpRequest", "EventSource(", "sendBeacon", "'http'", "\"http\"", "'https'",
                                   "\"https\"", "'node:http", "\"node:http", "'net'", "\"net\"", "'node:net'", "\"node:net\"", "'tls'",
                                   "\"tls\"", "'http2'", "\"http2\"", "'dgram'", "\"dgram\""];

pub const ENV_TOKENS: &[&str] = &["process.env", "import.meta.env"];

pub fn parse_import(text: &str) -> Vec<(Option<String>, Binding)> {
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
