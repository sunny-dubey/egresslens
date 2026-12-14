//! Python: tree-sitter node kinds, built-in network functions, and how imports bind names.

use super::{b, Binding};

pub const FUNCTION_KINDS: &[&str] = &["function_definition"];
pub const CLASS_KINDS: &[&str] = &["class_definition"];
pub const CALL_KINDS: &[&str] = &["call"];
pub const STRING_KINDS: &[&str] = &["string"];
pub const IMPORT_KINDS: &[&str] = &["import_statement", "import_from_statement"];
pub const DECL_KINDS: &[&str] = &["assignment", "with_item", "as_pattern"];
pub const PARAM_KINDS: &[(&str, &str, &str)] = &[("typed_parameter", "", "type"), ("typed_default_parameter", "name", "type")];

pub const SEEDS: &[&str] = &[
    r"^socket\.(create_connection|socket\.(connect|connect_ex|sendto))$",
    r"^http\.client\.HTTPS?Connection(\.(request|putrequest|connect))?$",
    r"^urllib\.request\.(urlopen|urlretrieve|Request|build_opener\.open|OpenerDirector\.open)$",
    r"^(smtplib\.(SMTP|SMTP_SSL|LMTP)|ftplib\.FTP(_TLS)?|poplib\.POP3(_SSL)?|imaplib\.IMAP4(_SSL)?|telnetlib\.Telnet|xmlrpc\.client\.ServerProxy|nntplib\.NNTP)(\..+)?$",
    r"^asyncio\.(open_connection|open_unix_connection|.*\.(create_connection|create_unix_connection|create_datagram_endpoint))$",
];

pub const SEED_TOKENS: &[&str] = &["socket", "http.client", "urllib", "smtplib", "ftplib", "poplib", "imaplib", "telnetlib",
                                   "xmlrpc", "nntplib", "open_connection", "create_connection"];

pub const ENV_TOKENS: &[&str] = &["environ", "getenv", "BaseSettings"];

pub fn grammar() -> tree_sitter::Language {
    tree_sitter_python::LANGUAGE.into()
}

pub fn parse_import(text: &str) -> Vec<(Option<String>, Binding)> {
    let text: String = text.replace(['(', ')', '\\', '\n'], " ");
    let t = text.trim();
    let mut out = vec![];
    if let Some(rest) = t.strip_prefix("from ") {
        let mut it = rest.splitn(2, " import ");
        let module = it.next().unwrap_or("").trim();
        let names = it.next().unwrap_or("");
        // relative imports are recorded too (spec starts with "."): following calls inside a package needs them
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
