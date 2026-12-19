# EgressLens: system design and architecture

This document describes how EgressLens is built: the parts, how they talk to each other, how data moves through them, and why they were built this way. It is for contributors, and describes version 0.6.0. For using the extension, see [README.md](../README.md). For step-by-step contribution recipes, see [CONTRIBUTING.md](../CONTRIBUTING.md).

![EgressLens architecture: the VS Code extension spawns the Rust core once per scan and reads JSON lines back; the core runs three phases over the workspace, installed packages and two caches](architecture.svg)

---

## 1. What the system does

EgressLens is a VS Code extension. It answers three questions for someone opening an unfamiliar repository for the first time:

1. **What does this code talk to over the network?** Services, packages, HTTP APIs and configured addresses.
2. **Where?** Every call site, by file and line, and which parts of the code use which destination.
3. **What do I need to run it?** The environment variables it reads, sorted into secrets, addresses and switches, and checked against `.env.example`.

It does this with **deterministic static analysis only**. It reads source code and the source of installed packages. It never runs any of it.

### 1.1 Constraints that shape the design

These rules come from [CLAUDE.md](../CLAUDE.md). Every major design choice below follows from one of them.

| Constraint | What it forces in the design |
|---|---|
| No language models | All detection is rules you can read: tree-sitter parsing, regexes, and a fixpoint over call graphs. |
| No service catalog | Detection has to *follow code* down to the standard library's network functions (the "seeds"). Names come from URLs and configuration in the code, and from package metadata. |
| Byte-identical output | Everything is sorted, ties are broken by name, and nothing depends on hash-map order, directory listing order or timing. A test checks this. |
| Reads code, never runs it | Package installs are only *typed* into a terminal for the user. Package downloads are opt-in, need a trusted workspace, and only unpack archives. |
| Never read a real `.env` | Only `.env.example`-style files are read. |
| Honest over clever | There are explicit "decided at runtime" and "not checked" outcomes. Every finding records how it was recognised (`via`). |
| Fast on very large repos | The heavy work is in a Rust binary: a parallel walk, a byte-level prefilter, and two layers of cache. TypeScript only displays results. |
| OSI licences only | Dependencies are chosen for this. For example, TLS uses `rustls`+`ring` with the OS certificate store, because `webpki-roots` uses CDLA, which is not OSI-approved. |

---

## 2. System context

```mermaid
flowchart LR
    user([Newcomer in VS Code])
    subgraph vscode[VS Code]
        ext[EgressLens extension<br/>TypeScript]
        pyext[Python extension<br/>ms-python.python, optional]
    end
    core[[egresslens core binary<br/>Rust, bundled per platform]]
    repo[(Workspace source<br/>+ .env.example)]
    installed[(Installed packages<br/>.venv · node_modules · Go module cache)]
    cache[(Caches<br/>project file cache · machine-wide summaries)]
    registries[(npm · PyPI · proxy.golang.org)]

    user <--> ext
    ext -- "spawn: scan &lt;root&gt; …" --> core
    core -- "JSON lines on stdout" --> ext
    ext -. "active environment" .- pyext
    ext -- "reads .env.example only" --> repo
    core -- reads --> repo
    core -- reads --> installed
    core <--> cache
    core -. "--fetch only, opt-in,<br/>trusted workspace" .-> registries
```

There are two runtime processes: the **extension host** (TypeScript) and a short-lived **core process** (Rust), started once per scan. They communicate through command-line arguments in one direction and newline-delimited JSON on stdout in the other. There is no long-running server, no socket and no shared memory.

---

## 3. Repository layout

```
core/                      Rust scanner: all detection logic
  build.rs                 generates node-kind enums from each grammar's node-types.json
  src/main.rs              CLI, walk, prefilter, project file cache, the phase pipeline, output
  src/lang/{mod,python,go,js}.rs   per-language knowledge: node kinds, import parsing, seeds
  src/extract.rs           one file → FileFacts (defs, calls, bindings, URLs, env reads)
  src/graph.rs             a package's FileFacts → Summary (which functions reach the network)
  src/deps.rs              find installed packages, read metadata, cache summaries, Resolver
  src/fetch.rs             opt-in download of package source from public registries
  src/classify.rs          a project call → a finding (service, category, via)
  data/python_stdlib.txt   Python standard library module names
  tests/                   known answers (fixtures), determinism, robustness, project detection
src/                       VS Code extension (TypeScript): display only
  extension.ts             activation, wiring, commands, watchers
  scanner.ts               runs the core, streams its output into the Model
  model.ts                 in-memory results; grouping into services and env vars
  views.ts                 sidebar trees (services, env) and CodeLens
  overview.ts              the overview webview: home page and per-service pages
  insight.ts               usage profiles, overlaps, clusters, the stack brief
  notes.ts                 onboarding notes (Markdown)
  banner.ts                deterministic header drawing for the overview
  actions.ts               install-dependencies and fetch-consent flows
  pyenv.ts                 asks the Python extension for the selected environment
test/                      runs the extension inside VS Code against the core fixtures
scripts/                   copy-binary, third-party notices, preview
.github/workflows/ci.yml   test matrix, per-platform VSIX packaging, publishing
```

---

## 4. The core (Rust)

### 4.1 Command-line interface

```
egresslens scan <root> [--cache FILE] [--tests] [--only REL]... [--threads N] [--python-site DIR] [--fetch]
egresslens facts FILE...           # debug: print the extractor's FileFacts for each file
```

| Flag | Purpose |
|---|---|
| `--cache FILE` | Per-project file cache (the extension passes `<workspace storage>/scan-cache.json`). |
| `--tests` | Include test files, which are skipped by default (`Lang::is_test_file`). |
| `--only REL` | Scan only these files (repeatable). Used for rescans on save. |
| `--threads N` | Size of the rayon pool (0 means one per core). |
| `--python-site DIR` | Extra site-packages folder, from the user setting or the Python extension. |
| `--fetch` | Download the source of packages that aren't installed. |

Environment variables: `EGRESSLENS_CACHE` (summary cache root), `EGRESSLENS_NO_PREFILTER` (parse every file, used to check the prefilter), `EGRESSLENS_TRACE` (log verdicts to stderr), plus `GOMODCACHE`, `GOPATH`, `VIRTUAL_ENV` and `XDG_CACHE_HOME` for discovery.

### 4.2 Output protocol (JSON lines)

Each line on stdout is one JSON object. Lines are written as soon as results are ready, so the UI can fill in while a large repository is still being scanned.

| `type` | When | Contents |
|---|---|---|
| `file` | once for each file with findings | `path`, `lang`, `calls: CallSite[]`, `env: EnvRead[]` |
| `deps` | once per pass, after the files | `packages[]` (name, ecosystem, version, summary, homepage, hosts, via, calls, requires, keywords), `unchecked[]`, `fetched[]`, `manifests[]`, `python_site[]`; `downloading: true` on a preview pass; `fetch` / `fetch_limited` when downloading was on and when it stopped at the per-scan limit |
| `done` | last | `files`, `languages[]`, `parsed`, `prefiltered`, `cached`, `skipped_large`, `ms`, `deps_*` statistics |

`CallSite` is the central record:

```jsonc
{
  "line": 42, "col": 8, "end_line": 42, "end_col": 51,
  "function": "PaymentService.charge",
  "symbol": "stripe.PaymentIntent.create",   // what the code calls, resolved through imports
  "package": "stripe",                        // the package or built-in module it goes through
  "service": "stripe",                        // what the user sees: a package, host, config name, or runtime group
  "category": "package",                      // package | HTTP API | internal service | address from config | address decided at runtime
  "about": "…from the package's own metadata…",
  "homepage": "https://…", "hosts": ["api.stripe.com"],
  "via": "package",                           // how it was recognised (see 4.6)
  "kind": "call"                              // call | client setup
}
```

**Two-pass protocol (`--fetch`).** Downloads can take minutes, so phases 2–3 run twice. The first pass uses only installed packages: it streams `file` lines, then a `deps` line with `downloading: true`. The second pass starts again with downloads enabled and sends only the `file` lines that *changed*. If a file had findings before and has none now, it gets a `file` line with empty `calls` and `env`, which tells the consumer to delete it. The final answer is identical to a single full pass.

### 4.3 Scan pipeline

```mermaid
flowchart TD
    A[parse_args] --> B[walk<br/>ignore crate · parallel · gitignore-aware<br/>skips node_modules, vendor, .venv, dist…<br/>sorted]
    B --> C[project_info<br/>own Python roots · go.mod modules · npm workspaces<br/>tsconfig/jsconfig baseUrl + paths]
    C --> P1

    subgraph P1[Phase 1: cheap, every file, parallel]
      D{cache entry<br/>size+mtime match?}
      D -- "yes, not racy" --> E[reuse imports, seedy, facts]
      D -- "racy" --> D2{CRC-32 match?}
      D2 -- yes --> E
      D2 -- no --> F
      D -- no --> F[read file<br/>skip >2 MB or >400 bytes/line]
      F --> G[quick_imports: regex, no parse<br/>seedy: mentions a seed module or env accessor]
    end

    P1 --> P2
    subgraph P2[Phase 2: package summaries]
      H[for each third-party import spec] --> I[Resolver.summary<br/>locate → parse package → graph::summarise<br/>recursive · cached machine-wide]
      I --> J[pkg_state: reaches network? installed?]
      I --> K[Go: collect sql.Register drivers]
    end

    P2 --> P3
    subgraph P3[Phase 3: parse + classify]
      L{needs_parse?<br/>seedy OR imports a network<br/>or uninstalled package}
      L -- no --> M[prefiltered]
      L -- yes --> N[extract::extract via tree-sitter<br/>thread-local parsers, parallel]
      N --> O[classify::classify<br/>sequential, shares the Resolver]
      O --> Q[stream file lines<br/>only if changed since the last pass]
    end

    P3 --> R[deps line<br/>packages sorted by calls, then name]
    R --> S{another pass?<br/>--fetch}
    S -- yes --> P2
    S -- no --> T[write project cache] --> U[done line]
```

**The prefilter rule.** Phase 3 parses a file only if it mentions a seed module or env accessor (`seedy`), or imports a third-party package that reaches the network or isn't installed. Most of the speed on large repositories comes from this, so it must **never drop a finding**. Check this with `EGRESSLENS_NO_PREFILTER=1`.

### 4.4 Module responsibilities

```mermaid
flowchart LR
    main[main.rs<br/>orchestration] --> lang
    main --> extract
    main --> deps
    main --> classify
    classify --> graph
    classify --> deps
    deps --> graph
    deps --> extract
    deps --> fetch
    graph --> extract
    extract --> lang
    lang -.generated.-> kinds[(build.rs → kinds.rs)]
```

#### `lang/`: per-language knowledge
- `Lang` enum: `Python`, `JavaScript`, `TypeScript`, `Tsx`, `Go`. Maps extension → grammar → ecosystem (`pypi` / `npm` / `go`).
- For each language: the node kinds for functions, classes, calls, strings, imports, declarations and typed parameters, plus `parse_import` (import statement text → `(local name, Binding)`).
- **Seeds**: regexes over `<module>.<member chain>` that match the standard library's **outbound** network functions only (Python `socket.create_connection`, `urllib.request.urlopen`; Go `net/http.Client.Do`, `database/sql.Open`; JS `https.request`, `<global>.fetch`). Inbound functions (`listen`, `bind`, `serve`) are left out on purpose, so servers don't count.
- `seed_tokens` / `env_tokens`: plain substrings used by the phase-1 prefilter.
- `build.rs` generates `PyKind`/`GoKind`/`JsKind` (and field enums) from each grammar's `node-types.json`. If a grammar update renames a node kind, the build fails instead of the rule silently matching nothing.

#### `extract.rs`: syntax → facts (no network judgement)
Walks the tree-sitter tree iteratively, with an explicit stack so deeply nested generated files can't overflow the thread stack, and keeps a stack of `Scope`s. It produces `FileFacts`:

| Field | Meaning |
|---|---|
| `defs` | functions, methods and classes (with base classes) |
| `calls` | each call: enclosing function, position, `spec` + `path` resolved through bindings, Go receiver type, `ctor`, `url_host`, `bound_host`, `cfg` |
| `env` | environment reads (`os.getenv`, `process.env.X`, pydantic `BaseSettings` fields), with a `default` flag |
| `urls` | `(function, host, line)` for URL literals |
| `imports`, `imported`, `aliases` | for following re-exports and `self.x = obj.method` aliases inside packages |
| `fields` | Go: struct → field → declared type, for `c.http.Do()` |
| `sql_drivers` | Go: `sql.Register("postgres", …)` in a driver's own source |

Resolution is *syntactic but deep*. It follows imports, `s = requests.Session()`, `self.s3 = boto3.client("s3")`, typed parameters, Go struct fields and declared return types, `x or Client()` fallbacks, and functions passed as values (`run_in_executor(None, stripe.Customer.create)`). It also tracks where an address comes from: `cfg_expr` / `remember_cfg` carry a configuration name (`settings.API_URL`, `cfg.Endpoint`) through variables, clients and request objects, but not through responses.

#### `graph.rs`: which package functions reach the network
`summarise(files, is_own, native, ext)` builds a `Summary` for one package (in Go, one package directory) with a **fixpoint**. A function is network if it:
1. calls a seed;
2. calls a network function or method of the same package. This is resolved by name, through `self`, class hierarchy, aliases and imports: generous inside a package, but common names (`get`, `run`) only count when most classes defining them reach the network;
3. calls into another package whose verdict is network (the `ext` callback, which recurses through `deps`);
4. (Python) calls into the package's own compiled module when that binary links `connect` and `getaddrinfo`.

The summary records `net_funcs`, `net_methods`, `net_classes`, `net_factories`, `reexports`, `hosts` (URLs in network code, most frequent first), `via` (what it reaches the network through), `centric`, `sql_drivers`, and `why` (evidence for each verdict).

- **Client**: a class where a real share of its methods reach the network, including inherited ones (`Anthropic(SyncAPIClient)`).
- **Centric**: networking is what the package is *for*, judged by the share of its code that touches the network. Only centric packages treat names created at runtime (boto3's `put_object`, motor's `find`) as network calls.

`query(summary, path) → Verdict` answers a single call: `Net`, `Client`, `NotNet`, `Unchecked`, or `None`, which means "re-exported, ask the other package". It treats chains through results correctly: `resp.headers.get` is on a response, not on the client.

#### `deps.rs`: finding packages and caching summaries
- **`Env::discover`** finds where packages live:
  - Python: site-packages of `.venv`/`venv`/`env`/`$VIRTUAL_ENV`/`--python-site`; `RECORD` files map module prefixes to distributions, so namespaces like `google.*` split correctly.
  - npm: the nearest `node_modules` up from the importing file (monorepos, nested installs).
  - Go: `vendor/`, then the module cache, with versions taken from every `go.mod` (highest version wins, as in a Go build).
- **Metadata** (`py_meta`, `npm_meta`, `go_doc`) gives name, version, summary, homepage, requires, optional extras and keywords. This is the *only* source of descriptive text.
- **`Resolver`** is a memoised `locate` + `summary` + `verdict`:
  - Summary key: `ENGINE | ecosystem | dir | stamp`, where the stamp changes with the installed version.
  - Cycle guard (`in_progress`), depth limit (`MAX_DEPTH = 12`), re-export following (up to 4 hops).
  - Calls into *optional* extras (`pydantic[email]`) count as `NotNet`.
  - Workspace packages that link back into the repo count as the project's own code.
  - JS/TS imports that TypeScript resolves inside the project count as its own code too: those under a tsconfig/jsconfig `baseUrl`, and `paths` aliases such as `@components/*` (`Project::is_own`, using the deepest config that covers the file).
- `parse_package` parses a package's files in parallel, capped at 6000 files and skipping tests, examples, docs and generated Go.
- `links_network` scans a compiled binary's symbol table for OS network functions.

#### `classify.rs`: project calls → findings
For each call in a project file, it decides a `Target`, gets a verdict, then picks a name with a fixed **naming ladder**. The first rule that applies wins:

```mermaid
flowchart TD
    C[call] --> T{graph::target}
    T -- Seed: database/sql --> DB[named after the registered driver<br/>dropped if every driver is local, e.g. SQLite]
    T -- Seed --> S1{url_host?}
    S1 -- yes --> H1[host · via URL argument]
    S1 -- no --> S2{bound_host?} -- yes --> H2[host · via request object]
    S2 -- no --> S3{one unclaimed URL<br/>in the same function?} -- yes --> H3[host · via URL in function]
    S3 -- no --> S4{cfg?} -- yes --> H4[config name · address from config]
    S4 -- no --> H5[address decided at runtime in Type/file]
    T -- External --> V{Resolver.verdict}
    V -- Net/Client --> E1{url_host / bound_host?} -- yes --> X1[host]
    E1 -- no --> E2{package has its own hosts?} -- yes --> X2[package name · service SDK]
    E2 -- no --> E3{URL in function?} -- yes --> X3[host]
    E3 -- no --> E4{cfg?} -- yes --> X4[config name]
    E4 -- no --> X5[package name]
    V -- Unchecked --> U[count under unchecked<br/>unless it's a local sibling module]
    V -- NotNet --> N[dropped]
```

Results are deduplicated to one finding per (line, service). On the same line, a `call` beats a `client setup`.

#### `fetch.rs`: opt-in source download
- Sources: npm tarball, PyPI wheel or sdist, Go proxy zip. Versions come from lockfiles (`package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `requirements*.txt`, `poetry.lock`, `uv.lock`, `go.mod`), otherwise the latest release. npm aliases (`"x": "npm:@scope/y@1.2.3"`) download the package they stand for.
- **Most-used first.** Before phase 2, `prefetch` downloads the packages the project imports directly, in parallel and most-called first (at most `MAX_DIRECT` = 300). Their own dependencies are then fetched one at a time while summarising (at most `MAX_DEP_REQUESTS` = 400). When a limit is hit, the `deps` line says `fetch_limited` and the overview offers a rescan to continue.
- A summary computed while a dependency was refused by the limit is incomplete, so it is **not saved** to the machine-wide cache. The next scan, with more packages downloaded, works it out again.
- Hardened against malicious input:
  - names and versions are validated (`npm_name_ok`, `go_module_ok`, `version_ok`);
  - every path must stay inside the cache (`inside`);
  - limits: download ≤ 60 MB, unpacked ≤ 200 MB, ≤ 50 000 entries, ≤ 300 direct and ≤ 400 dependency downloads per scan;
  - zip entries go through `enclosed_name`, and the tar crate refuses entries that escape.
- Only package names and versions leave the machine.

### 4.5 Caching

| Cache | Location | Key / validity | Holds |
|---|---|---|---|
| **Project file cache** | `--cache` (workspace storage `scan-cache.json`) | `CACHE_VERSION` (currently `c15`). Per file: size + mtime; if the mtime is within 2 s of when it was last read ("racy"), the CRC-32 must match too | imports, seedy flag, `FileFacts` |
| **Package summary cache** | `$EGRESSLENS_CACHE` or `~/Library/Caches/egresslens` / `~/.cache/egresslens` / `%LOCALAPPDATA%`, under `summaries/<hash>.json` | `ENGINE` (currently `g28`) + ecosystem + package dir + version stamp. The full key is stored inside the file and checked when read | `Summary` |
| **Fetched sources** | same root, under a package cache | name + version | unpacked source |

Shared by every project on the machine: a package version is summarised once. Two kinds of summary are never *written*, because they might be missing a dependency: those from a preview pass (the first pass with `--fetch`), and those computed while the download limit refused a dependency.

**When to bump the versions:** bump `ENGINE` when summaries are computed differently. Bump `CACHE_VERSION` when what's extracted from a file changes.

### 4.6 Provenance (`via`)

Every finding says how it was recognised. This is the user-visible part of "honest over clever":

`package` · `URL argument` · `request object` · `URL in function` · `configuration` · `built-in network call` · `database driver`

### 4.7 Concurrency model

- **Walk** and **phase 1**: parallel (`ignore` parallel walker, rayon `par_iter`). Results are collected into a `Vec` and **sorted**.
- **Phase 2**: sequential in the main thread through one `Resolver`, which is a mutable memo with a cycle guard. Inside each package, files are parsed in parallel.
- **Phase 3 parse**: parallel, with one `tree_sitter::Parser` per thread per language (`thread_local!`).
- **Phase 3 classify**: sequential, because it shares `&mut Resolver` and the `used` / `unchecked` maps.
- rayon threads get 16 MB stacks for deeply recursive grammars.

### 4.8 Determinism

The output must not depend on scheduling or hash order:
- The file list is sorted after the parallel walk. `project_info` walks use `sort_by_file_name`.
- Packages are sorted by `(calls desc, name)`, unchecked by `(calls desc, (name, ecosystem))`, languages by `(files desc, name)`, and emptied files by path.
- Python distributions are scanned in name order. Go versions are compared semantically (`go_version_cmp`), and the highest wins.
- `build.rs` writes generated enums in `BTreeSet` order.
- `core/tests/fixtures_test.rs::same_input_same_output` runs four scans, each with an empty cache, and checks they are byte-identical.

The summary-cache *filename* uses `DefaultHasher`. This is harmless: the full key is stored inside the file and checked, so a hash that differs between toolchains only causes a cache miss.

---

## 5. The extension (TypeScript)

### 5.1 Component diagram

```mermaid
flowchart TB
    subgraph Host[Extension host]
      EXT[extension.ts<br/>activate · commands · watchers]
      SC[Scanner<br/>spawn core · parse lines]
      M[(Model<br/>files · packages · unchecked · env docs<br/>onDidChange)]
      ST[ServicesTree]
      ET[EnvTree]
      CL[Lenses<br/>CodeLens]
      OV[Overview<br/>webview panel]
      IN[insight.ts<br/>usage · overlaps · clusters · brief]
      NO[notes.ts]
      AC[actions.ts<br/>install · fetch consent]
      PY[pyenv.ts]
      SB[status bar item]
    end
    CORE[[core binary]]
    PYX[Python extension API]

    EXT --> SC --> CORE
    CORE -- JSON lines --> SC -- set/setDeps/notify --> M
    M --> ST & ET & CL & OV & SB
    OV --> IN
    OV --> NO
    EXT --> AC
    EXT --> PY --> PYX
    OV -- postMessage cmds --> EXT
```

The **Model is the single source of truth**. Views never talk to the core. They subscribe to `Model.onDidChange` and work out what to show from the model.

### 5.2 Activation sequence

```mermaid
sequenceDiagram
    participant VS as VS Code
    participant E as extension.ts
    participant S as Scanner
    participant C as core
    participant M as Model
    participant P as Python ext

    VS->>E: activate (onStartupFinished)
    E->>E: findBinary (setting only if trusted → bin/ → core/target/release)
    E->>M: new Model; create trees, status bar, CodeLens
    E->>E: loadDocumented (.env.example-style files only) + watcher
    E->>S: scanAll()
    S->>M: clear(); scanning = true
    S->>C: spawn scan root --cache … [--tests] [--python-site] [--fetch]
    loop each stdout line
        C-->>S: {"type":"file"|"deps"|"done"}
        S->>M: set / setDeps / stats (notify debounced 150 ms)
    end
    E->>P: activeEnvironment(folder) (async)
    P-->>E: site-packages
    alt site-packages changed
        E->>S: scanAll() (kills the old process; its output is ignored)
    end
    C-->>S: exit
    S->>M: scanning = false; notify
    E->>VS: first time only: open Overview
```

Later triggers:
- **File saved**: `scanFiles([rel])` → `--only rel`. The cache makes this cheap.
- **Setting changed** (`includeTests`, `pythonSitePackages`) or **Python environment changed**: a full rescan.
- **`.env.example` changed**: reload the documented names.

### 5.3 Scanner

- Only one whole-project scan runs at a time. Starting a new one kills the old process. `replaced()` makes sure a killed scan's leftover lines and its `close` event change nothing (this fixed a bug in 0.5.0).
- Partial scans (`--only`) run alongside it and never touch `scanning`, `deps` or `stats`.
- Model notifications are debounced (150 ms in Scanner, 300 ms more in the Overview) so a flood of `file` lines doesn't re-render on every line.

### 5.4 Model: from findings to answers

The Model holds raw `FileResult`s keyed by path, and works out views of them when asked:

- **`transports()`**: packages used to reach *at least two* different addresses (httpx, axios). For these, a call where no address can be seen gets **reclassified as "address decided at runtime"** instead of "calls to httpx". So a generic HTTP client is shown as a route to destinations, not as a destination itself.
- **`services()`** groups calls by `service` into `ServiceGroup`s: sites, files, packages, hosts, call count. They're ranked with named categories first (package / HTTP API together), then by whether the code actually calls them, then call count, then sites, then name.
- **`envVars()`** merges reads by name:
  - `required` if any read has no default;
  - `kind` comes from naming words: `secret` / `address` / `flag` / `setting`;
  - `documented` is checked against `.env.example`;
  - the **service it configures** is either the destination it's passed to on the same line, or a whole-word name match (the leading word must name the vendor; a package beats a host on a tie).
- `mustSet(v)`: required **and** a secret or address. This is the "you need this before running" list.

### 5.5 Presentation surfaces

| Surface | File | What it shows |
|---|---|---|
| Sidebar: "What it talks to" | `views.ts` `ServicesTree` | services grouped by category (or kind), each with call sites; click to jump. Filter, setup-lines toggle |
| Sidebar: "Needed to run locally" | `views.ts` `EnvTree` | env vars by kind, required or undocumented flags, read sites |
| CodeLens | `views.ts` `Lenses` | `→ stripe`, `→ api.x.com · HTTP API`, `⚙ client for …`, `→ address from cfg · via httpx` |
| Status bar | `extension.ts` | spinner while scanning, otherwise the count of named destinations; opens the overview |
| Overview webview | `overview.ts` | home: banner, language mix, getting-started checklist, Python environment line, "talks to" list, area × destination table, overlaps, keys, where to start reading. Service page: usage, operations, clients, areas, reach, call sites |
| Stack brief | `insight.ts` `brief` | Markdown export of usage and overlaps |
| Onboarding notes | `notes.ts` | Markdown copied to the clipboard |

**Insight** (`insight.ts`) is based only on evidence from the scan:
- `usage()`: operations, clients, areas (folder-based), and reach (`one place` / `contained` / `spread`).
- `overlaps()`: groups of services that overlap, by `same destination`, `built on` (one requires the other), `look alike` (Jaccard similarity of metadata words) or `same topic` (shared keywords).
- `clusters()`: union-find over overlaps plus same-site hosts (`siteOf`, which knows about `co.uk`).
- `areaLinks()`: the area × destination matrix behind the "which parts talk to what" table.

**The overview webview:**
- **Security:** strict CSP (`default-src 'none'`), a nonce for inline style and script on every render, `localResourceRoots: []`.
- **Rendering:** each render replaces the HTML entirely (no client-side state). The only script on the page posts messages.
- **Messages back to the extension:** `open` (file:line), `service`, `home`, `install`, `fetch`, `pickEnv`, `notes`, `brief`, `scan`, `link`. `link` only opens `http(s)` URLs.

### 5.6 Python environment integration (`pyenv.ts`)
If `ms-python.python` is installed, the extension asks it for the active environment and finds its `site-packages` on disk. Nothing is run. Which Python folder is used, in priority order: the user setting `egresslens.pythonSitePackages`, then the Python extension's selected environment, then what the core finds itself (`.venv`, `venv`, `env`, `$VIRTUAL_ENV`). An environment change triggers a rescan only if it changes which folder is read.

### 5.7 Actions (`actions.ts`)
- **Install dependencies:** picks the usual command for each manifest (`npm ci` / `pnpm install` / `uv sync` / `poetry install` / venv + pip / `go mod download`), **types it into a terminal without pressing Enter**, then uses shell integration to rescan when it exits successfully.
- **Fetch packages:** a modal consent prompt. Consent is stored in `workspaceState`, outside the repo.

---

## 6. Trust and security model

| Threat | Mitigation |
|---|---|
| A repository picks a binary to run | `egresslens.binaryPath` is machine-scoped and ignored unless the workspace is trusted. Listed in `restrictedConfigurations`. |
| A repository turns on network downloads | `fetchAllowed` needs a trusted workspace **and** either the user's *global* setting or consent stored in workspaceState. A committed `"egresslens.fetchPackages": true` alone is not enough. |
| A repository points at a folder to read | `pythonSitePackages` is ignored in Restricted Mode. |
| Running project code | Never done. Installs are typed for the user. Package archives are only unpacked, never built (no `setup.py`, no npm scripts). |
| Malicious archive (zip slip, zip bomb) | Validated names and versions, `inside()` path check, size, entry and fetch limits, `enclosed_name`. |
| Leaking secrets | No real `.env` is ever read. Only package names and versions go to registries. |
| Webview injection | CSP with a fresh nonce per render, no local resource roots, escaped HTML, allow-listed message commands, `link` limited to http(s). |
| Very large or generated input | Files over 2 MB or over 400 bytes per line are skipped. Iterative tree walk. 16 MB thread stacks. Package caps (6000 files, depth 12). |

---

## 7. Build, test, release

```mermaid
flowchart LR
    subgraph Dev
      a[cargo build --release] --> b[scripts/copy-binary.js → bin/]
      b --> c[tsc → out/]
    end
    subgraph CI[ci.yml on push / PR]
      t1[cargo test --release] --> t2[npm ci + build:core] --> t3[eslint src] --> t4[npm test in VS Code<br/>xvfb on Linux]
    end
    subgraph Release[tag vX.Y.Z]
      p1[cross-build 6 targets<br/>darwin arm64/x64 · linux x64/arm64 · win32 x64/arm64] --> p2[vsce package --target<br/>one VSIX per platform with its own binary]
      p2 --> p3[GitHub release] --> p4[VS Code Marketplace] --> p5[Open VSX]
    end
    Dev --> CI --> Release
```

**Tests:**
- `core/tests/fixtures_test.rs`: known answers for `tests/fixtures/mixed`. That's a small multi-language project whose dependencies are *fake but faithful* packages installed next to it (`.venv`, `node_modules`, `../gomodcache`): `requests` over `socket`, `boto3` over `botocore`, `axios` over `follow-redirects`. It also contains the determinism test. Expected output (`mixed.expected`) changes only after checking every changed line by hand.
- `core/tests/project_test.rs`: project and workspace detection. `robustness_test.rs`: hostile or odd input.
- Unit tests in each module (import parsing, globs, CRLF imports, Go version order, archive limits, symbol scanning).
- `test/suite.js`: activates the real extension in VS Code against the fixtures and checks the services, the transport reclassification, env vars, notes, brief and clusters through the `TestApi` returned by `activate`.

**Release:** a `vX.Y.Z` tag on `main`. Keep `CHANGELOG.md` and the version in `package.json` in step. Each marketplace step is skipped if its token secret isn't set.

---

## 8. Extension points

| Change | Where | Also do |
|---|---|---|
| A missed standard-library network function | add a regex to `SEEDS` (and a token to `SEED_TOKENS`) in `core/src/lang/<lang>.rs` | add a fixture; bump `ENGINE` |
| A code pattern that isn't followed (a binding form, a wrapper) | `extract.rs` (`bind_decl`, `call`, `resolve`) | bump `CACHE_VERSION`; compare with `EGRESSLENS_NO_PREFILTER=1` |
| How package functions are judged | `graph.rs` (`summarise`, `query`) | bump `ENGINE` |
| How a finding is named | `classify.rs` naming ladder | update the fixture expectations by hand |
| A new language (only when asked) | new `lang/<x>.rs`, grammar crate, `build.rs` entry, `is_stdlib`/`package_of` in `graph.rs`, discovery and metadata in `deps.rs`, fixture packages | check the licence is OSI-approved |
| A new UI view | read from `Model`, subscribe to `onDidChange` | look at the rendered overview, not only the tests |

---

## 9. Design trade-offs and known limits

- **Syntactic, not typed.** Resolution follows bindings, parameters, fields and return types inside a file, but there's no type checker. Clients passed through deep dynamic code can be missed. Inside a package, matching by name is deliberately generous (kept in check by the "distinctive name" and majority rules). Across packages it is exact.
- **Compiled code.** Only symbol tables are read, and only for a Python package's own extension modules. Drivers whose networking is in bundled C libraries (libpq, librdkafka) aren't found unless they come with source that reaches a seed.
- **Unknown destinations are kept, not guessed.** They're grouped as "address decided at runtime in `<Type or file>`", so they stay countable and easy to find.
- **One process per scan, no daemon.** Simpler and more robust. The project file cache and the machine-wide summary cache make repeat and per-save scans cheap.
- **Classification is sequential.** Phase 3 classification shares one mutable `Resolver`. Parsing is the expensive part, and that runs in parallel. Classification could be made parallel later by splitting the resolver's memo from its mutation.
- **The output format isn't stable yet.** The JSON-lines format is internal between the core and the extension (`egresslens scan` is documented as "format not yet stable").
- **The extension uses only the first workspace folder.**

---

## 10. Invariants checklist

Before calling a change done:

- [ ] `cd core && cargo test --release` passes (known answers and determinism)
- [ ] `npm run compile && npx eslint src && npm test` passes
- [ ] Extractor or prefilter changed → findings identical with `EGRESSLENS_NO_PREFILTER=1`
- [ ] Summary logic or seeds changed → bump `ENGINE` (`core/src/deps.rs`)
- [ ] What's extracted from a file changed → bump `CACHE_VERSION` (`core/src/main.rs`)
- [ ] Every new ordering is a sort with a tie-break by name
- [ ] No service names hard-coded; no LLMs; no real `.env` reads; new dependencies are OSI-licensed
- [ ] UI change → looked at the rendered overview
