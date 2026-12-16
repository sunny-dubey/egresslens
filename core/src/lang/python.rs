//! Python: tree-sitter node kinds, built-in network functions, and how imports bind names.

use super::kinds::{PyField as F, PyKind as K};
use super::{b, Binding, NO_FIELD};

pub const FUNCTION_KINDS: &[&str] = &[K::FunctionDefinition.as_str()];
pub const CLASS_KINDS: &[&str] = &[K::ClassDefinition.as_str()];
pub const CALL_KINDS: &[&str] = &[K::Call.as_str()];
pub const STRING_KINDS: &[&str] = &[K::String.as_str()];
pub const IMPORT_KINDS: &[&str] = &[K::ImportStatement.as_str(), K::ImportFromStatement.as_str()];
pub const DECL_KINDS: &[&str] = &[K::Assignment.as_str(), K::WithItem.as_str(), K::AsPattern.as_str()];
pub const PARAM_KINDS: &[(&str, &str, &str)] = &[
    (K::TypedParameter.as_str(), NO_FIELD, F::Type.as_str()),
    (K::TypedDefaultParameter.as_str(), F::Name.as_str(), F::Type.as_str()),
];

pub const SEEDS: &[&str] = &[
    r"^socket\.(create_connection|socket\.(connect|connect_ex|sendto))$",
    r"^http\.client\.HTTPS?Connection(\.(request|putrequest|connect))?$",
    r"^urllib\.request\.(urlopen|urlretrieve|Request|build_opener\.open|OpenerDirector\.open)$",
    r"^(smtplib\.(SMTP|SMTP_SSL|LMTP)|ftplib\.FTP(_TLS)?|poplib\.POP3(_SSL)?|imaplib\.IMAP4(_SSL)?|telnetlib\.Telnet|xmlrpc\.client\.ServerProxy|nntplib\.NNTP)(\..+)?$",
    r"^asyncio\.(open_connection|open_unix_connection|.*\.(create_connection|create_unix_connection|create_datagram_endpoint|sock_connect))$",
];

pub const SEED_TOKENS: &[&str] = &["socket", "http.client", "urllib", "smtplib", "ftplib", "poplib", "imaplib", "telnetlib",
                                   "xmlrpc", "nntplib", "open_connection", "create_connection", "sock_connect"];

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
