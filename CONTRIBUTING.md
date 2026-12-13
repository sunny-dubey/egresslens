# Contributing to EgressLens

EgressLens gets better mostly through two kinds of small change: **teaching it a service** and **teaching it a language**. Neither needs you to understand the whole codebase.

```
core/                 Rust scanner (the speed-critical part)
  data/services.json  the service catalog: packages, hosts → service   ← most contributions
  src/lang.rs         per-language knowledge (node types, imports)     ← new languages
  src/analyze.rs      one file in → its network calls out
  src/catalog.rs      loads services.json, builds the prefilter
  src/main.rs         walk, prefilter, parallel parse, cache, output
  tests/fixtures/     a small multi-language project with known answers
src/                  VS Code extension (TypeScript): views, inline labels, notes
test/                 runs the extension inside VS Code against the fixtures
```

## Add a service (5 lines)

Add an entry to `core/data/services.json`:

```json
{
 "name": "Postmark",
 "category": "email",
 "about": "Transactional email.",
 "packages": {"pypi": ["^postmarker$"], "npm": ["^postmark$"]},
 "hosts": ["postmarkapp\\.com$"]
}
```

- `about` is what a newcomer reads: one plain sentence about what the service does.
- `packages` are regexes on the package name per ecosystem (`pypi`, `npm`, `go`; `maven`, `cargo`, `gem`, `composer` and `nuget` are ready for when those languages land). Anchor them (`^...$`) so a project's own folder with the same name can't match.
- `hosts` are regexes on URL hosts. They catch calls made through a generic HTTP client (`fetch("https://api.postmarkapp.com/...")`).
- Optional `args` match a client argument (`boto3.client('s3')` → `"boto3\\.client\\|s3"`), and `symbols` restricts an SDK that is both client and server to its client parts (see the MCP entry).

Then add a line to a fixture that uses the service, run `cargo test --release` in `core/`, and update `tests/fixtures/mixed.expected` once you've checked the new line by hand.

## Add a language

1. Add the official tree-sitter grammar crate to `core/Cargo.toml` (it must be open source; check its licence).
2. In `core/src/lang.rs`, add a variant with: file extensions, ecosystem, the node types for functions, classes, calls, strings, imports and declarations, and an import parser. Use `tree-sitter parse file.ext` (or the probe scripts in the history) to see node names.
3. Add the ecosystem's standard-library rule in `is_stdlib` (`analyze.rs`) and package naming in `candidates`.
4. Add a fixture file in that language with known answers.

## The one rule for the prefilter

Before parsing, `main.rs` skips files whose bytes don't mention any known package, host or env accessor. That's where most of the speed on huge repos comes from, so it must never drop a finding. After changing tokens or the catalog, compare against an unfiltered run:

```bash
cd core && cargo build --release
./target/release/egresslens scan /some/big/repo > on.jsonl
EGRESSLENS_NO_PREFILTER=1 ./target/release/egresslens scan /some/big/repo > off.jsonl
# the findings in both must be identical
```

## Running everything

```bash
npm install
npm run build:core        # builds the Rust scanner and copies it to bin/
npm test                  # compiles, then runs the extension inside VS Code on the fixtures
cd core && cargo test --release
```

Press F5 in VS Code to try the extension on any folder.

## Principles

- **Newcomer first.** Every label should make sense to someone on their first day in the repo.
- **Honest over clever.** If the destination is decided at runtime, say so; don't guess. Every finding says how it was recognised.
- **Open source only.** No dependencies with source-available or commercial licences.
