# Contributing to EgressLens

EgressLens has no list of services. It finds network calls by reading the packages a project uses. Most improvements are small and local: a missing seed, a pattern of code it doesn't follow yet, or a better name for what it found.

```
core/                    Rust scanner
  src/lang.rs            per-language knowledge: node types, imports, and the network seeds  ← start here
  src/extract.rs         one file in → its facts (definitions, calls, bindings, URLs, env reads)
  src/graph.rs           a package's facts → which of its functions/classes reach the network
  src/deps.rs            finding installed packages; package metadata; the summary cache
  src/fetch.rs           optional: downloading package source from npm, PyPI, the Go proxy
  src/classify.rs        a call in your code → what it talks to, and how we know
  src/main.rs            walk, prefilter, parallel parse, project cache, output
  tests/fixtures/        a small project with fake installed packages and known answers
src/                     VS Code extension (TypeScript): views, overview page, inline labels, notes
  src/insight.ts         usage profiles, overlaps, the stack brief: facts for decisions, from the scan only
test/                    runs the extension inside VS Code against the fixtures
```

## How detection works

1. **Seeds** (`lang.rs`, `seeds()`): regexes on `<module>.<member chain>` for each language's standard-library *outbound* network functions (`socket.create_connection`, `net/http.Client.Do`, `<global>.fetch`). Never servers: no `listen`, `bind` or `serve`.
2. **Summaries** (`graph.rs`, `summarise`): a fixpoint over a package's functions. A function is network if it:
   - calls a seed;
   - calls a network function or method of the same package (resolved through `self`, class bases, `self.x = obj.method` aliases, imports and bindings);
   - or calls into another package whose summary says so.
   
   - or (Python) calls into the package's own compiled module, when that binary names the OS `connect` and `getaddrinfo` (`deps.rs`, `links_network`).
   
   Calls into packages that are only optional extras (`pydantic[email]`) don't count. A package is *centric* when a quarter of its code touches the network; names it creates at runtime (motor's `find`, boto3's `put_object`) count only for centric packages.
3. **Verdicts** (`graph.rs`, `query`): calling `path` in a package gives `Net` (talks), `Client` (constructs a client), or `NotNet`. Chains through results (`resp.headers.get`) aren't calls to the package.
4. **Naming** (`classify.rs`), in order:
   1. the URL in the call, or a URL constant passed in;
   2. the URL of the request object;
   3. the package, when it has hosts of its own;
   4. the only URL in the same function;
   5. a configuration name: in the arguments, or carried by a variable, client or request built from one (`extract.rs`, `cfg_expr`, `remember_cfg`); a response doesn't carry it on;
   6. the package.
   
   Go's `database/sql` is named after the driver the project imports (`main.rs` collects each imported package's `sql.Register` names; `classify.rs`, `database`). Calls with no name at all are grouped by their type or file (`runtime_name`).

Debugging aids:

```bash
cd core && cargo build --release
./target/release/egresslens facts some/file.py                 # what the extractor sees in one file
EGRESSLENS_TRACE=1 ./target/release/egresslens scan . 2>trace.txt  # every cross-package verdict
EGRESSLENS_CACHE=/tmp/fresh ./target/release/egresslens scan .   # ignore cached package summaries
```

Each summary records `why`: for every network function, the call that made it network. The cached summaries are JSON files under the cache folder.

When you change how summaries are computed, bump `ENGINE` in `deps.rs` so old caches aren't reused. When you change what's extracted from a file, bump `CACHE_VERSION` in `main.rs`.

## Add a seed

If a language's standard library has an outbound network function EgressLens misses, add a regex to `seeds()` in `lang.rs`. Then add a fixture that uses it.

## Add a language

1. Add the official tree-sitter grammar crate to `core/Cargo.toml`. It must be open source: check its licence.
2. In `core/src/lang.rs`, add a variant with:
   - file extensions and ecosystem;
   - the node types for functions, classes, calls, strings, imports and declarations;
   - an import parser;
   - its seeds.
   
   `egresslens facts` shows what comes out.
3. Teach `graph.rs` its standard library (`is_stdlib`) and package naming (`package_of`). Teach `deps.rs` where its packages are installed and how to read their metadata.
4. Add fixture files and a fake installed package with known answers.

## Fixtures

`core/tests/fixtures/mixed` is a small project. Every package it uses is a fake installed next to it, in the same shape as the real one:
- Python packages in `.venv`;
- npm packages in `node_modules`;
- Go modules in `../gomodcache`.

Examples: `requests` over `socket`, `boto3` over `botocore`, `axios` over `follow-redirects`.

To add a case:
1. Write the fake package and a line in the project that uses it.
2. Run `cargo test --release` in `core/`.
3. Check every changed line of the output by hand, then update `tests/fixtures/mixed.expected`.

## The one rule for the prefilter

Before parsing, `main.rs` skips files that import nothing third-party and mention no seed module or env accessor. That's where most of the speed on big repositories comes from, so it must never drop a finding. After changing it, compare against an unfiltered run:

```bash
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
- **Honest over clever.** If the destination is decided at runtime, say so; don't guess. Every finding says how it was recognised. Packages that couldn't be read are listed, not guessed.
- **No lists of services.** Detection comes from code; names come from code and package metadata.
- **Deterministic, no language models.** Every result comes from rules you can read and trace. The same input gives byte-identical output (`same_input_same_output` checks it). Never let output depend on hash-map iteration, directory listing order or timing: sort, and break ties by name.
- **Open source only. No dependencies with source-available or commercial licences.
