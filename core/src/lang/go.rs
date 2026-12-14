//! Go: tree-sitter node kinds, built-in network functions, and how imports bind names.

use super::kinds::{GoField as F, GoKind as K};
use super::{b, Binding};
use regex::Regex;
use std::sync::OnceLock;

pub const FUNCTION_KINDS: &[&str] = &[K::FunctionDeclaration.as_str(), K::MethodDeclaration.as_str()];
pub const CLASS_KINDS: &[&str] = &[];
pub const CALL_KINDS: &[&str] = &[K::CallExpression.as_str()];
pub const STRING_KINDS: &[&str] = &[K::InterpretedStringLiteral.as_str(), K::RawStringLiteral.as_str()];
pub const IMPORT_KINDS: &[&str] = &[K::ImportDeclaration.as_str()];
pub const DECL_KINDS: &[&str] = &[K::ShortVarDeclaration.as_str(), K::VarSpec.as_str(), K::AssignmentStatement.as_str()];
pub const PARAM_KINDS: &[(&str, &str, &str)] = &[(K::ParameterDeclaration.as_str(), F::Name.as_str(), F::Type.as_str())];

pub const SEEDS: &[&str] = &[
    r"^net/http\.(Get|Post|PostForm|Head|NewRequest|NewRequestWithContext)$",
    r"^net/http\.(Client|DefaultClient|Transport|DefaultTransport|RoundTripper)\.(Do|Get|Post|PostForm|Head|RoundTrip)$",
    r"^net\.(Dial|DialTimeout|DialTCP|DialUDP|DialIP|DialUnix|Dialer\.(Dial|DialContext))$",
    r"^crypto/tls\.(Dial|DialWithDialer|Dialer\.(Dial|DialContext))$",
    r"^net/smtp\.(Dial|SendMail)$",
    r"^net/rpc(/jsonrpc)?\.(Dial|DialHTTP)$",
    // database/sql talks to whatever driver the program registers (sql.Register in the driver's own
    // source); classify.rs names the database after that driver, and drops it when no registered
    // driver reaches the network (an embedded SQLite)
    r"^database/sql\.(Open|OpenDB)$",
    r"^database/sql\.(DB|Conn|Tx|Stmt|Open|OpenDB)(\.\w+)*\.(Query|QueryContext|QueryRow|QueryRowContext|Exec|ExecContext|Ping|PingContext|Begin|BeginTx|Prepare|PrepareContext|Conn|Commit|Rollback)$",
];

pub const SEED_TOKENS: &[&str] = &["\"net/http\"", "\"net\"", "\"crypto/tls\"", "\"net/smtp\"", "\"net/rpc", "\"database/sql\""];

pub const ENV_TOKENS: &[&str] = &["os.Getenv", "os.LookupEnv"];

pub fn grammar() -> tree_sitter::Language {
    tree_sitter_go::LANGUAGE.into()
}

pub fn parse_import(text: &str) -> Vec<(Option<String>, Binding)> {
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
