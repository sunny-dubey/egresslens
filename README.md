# EgressLens

[![Open VSX](https://img.shields.io/open-vsx/v/sunny-dubey/egresslens?label=Open%20VSX)](https://open-vsx.org/extension/sunny-dubey/egresslens)
[![Downloads](https://img.shields.io/open-vsx/dt/sunny-dubey/egresslens)](https://open-vsx.org/extension/sunny-dubey/egresslens)
[![CI](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml/badge.svg)](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**See what your code talks to over the network: which services and packages, what each is used for, where they overlap, and what you need to run it.**

Projects today are mostly glue: a language, a database or two, a few LLM providers and a handful of third-party APIs. EgressLens reads the code, and the source of the packages it uses, and tells you everything it reaches over the network. It needs no list of known services, sends nothing anywhere, and gives the same answer every time.

![The EgressLens overview for a small Python, Go and TypeScript app: its code on the left, the services and packages it talks to on the right, with the OpenAI SDK and api.openai.com grouped together](media/screenshot-overview.png)

## Why it's useful

Every outbound call is a dependency you have to run, pay for, secure and one day replace. They're also the hardest dependencies to see: they hide behind SDKs, wrapper classes, configuration and environment variables, spread across many files. EgressLens puts them on one page.

- **Know a codebase in minutes.** See what a project talks to before reading its code, and where each call lives.
- **Get it running without asking around.** Know which keys and addresses you need, and which are missing from `.env.example`.
- **See your stack as it is, not as the docs say.** Count the LLM providers, payment APIs and databases the code actually uses, and spot two tools doing one job.
- **Catch new dependencies early.** A new SDK, a new URL or a new key shows up as soon as the file is saved, and in review before it's merged.
- **Answer privacy and security questions with evidence.** Which third parties can our data reach, and from which line?
- **Trust the answer.** It's static analysis with no language models and no list of known services. The same code always gives the same result, and every finding says how it was recognised.

## Install

**VSCodium, Cursor, Windsurf, Gitpod, Eclipse Theia** and other editors that use [Open VSX](https://open-vsx.org/extension/sunny-dubey/egresslens): search for **EgressLens** in the Extensions view, or run

```bash
codium --install-extension sunny-dubey.egresslens   # or: cursor --install-extension …
```

**VS Code** (1.100 or later): download the file for your platform from the [latest release](https://github.com/sunny-dubey/egresslens/releases/latest) and install it. On an Apple Silicon Mac:

```bash
gh release download -R sunny-dubey/egresslens --pattern 'egresslens-darwin-arm64.vsix' --clobber
code --install-extension egresslens-darwin-arm64.vsix --force
```

Other platforms: `darwin-x64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`. Or use **Extensions: Install from VSIX…** in the Command Palette.

**From source** (Node 20+ and a Rust toolchain):

```bash
git clone https://github.com/sunny-dubey/egresslens && cd egresslens
npm ci && npm run build:core
npx @vscode/vsce package -o egresslens.vsix
code --install-extension egresslens.vsix --force
```

Open a project and the scan starts by itself. The overview opens on the first scan; after that, click **EgressLens** in the status bar.

For the best results, install the project's dependencies first (`.venv`, `node_modules`, `go mod download`): EgressLens reads them to tell a network call from an ordinary one. What isn't installed is listed as *not checked*, never guessed.

For Python, EgressLens reads packages from the environment VS Code has already selected for the folder (with the Python extension installed), as well as `.venv`, `venv` and `env` in the project. The overview shows which environment it read, with a link to change it.

## Ways to use it

**Your first hour in a new codebase.** Open the overview before reading any code. In one page you see what the project depends on at runtime, which parts of the code talk to what, and which files to read first. Click a service to see every call site.

**Getting it running locally.** *Needed to run locally* lists the keys and addresses the code reads with no default: the ones you have to get from someone before it starts. It also shows the ones missing from `.env.example`. **Copy onboarding notes** turns that into Markdown for a README or a first-week doc.

**Every day, while you code.** The labels above each line (`→ stripe`, `→ api.postmarkapp.com · HTTP API`) show when the code you're reading or writing leaves the machine. Saving a file rescans just that file, so a new SDK or URL shows up straight away.

**Reviewing a change.** Before approving a pull request, check the sidebar for destinations you didn't expect: a new third-party API, a raw HTTP call next to an SDK for the same service, a key nobody documented.

**Deciding about your stack.** Which LLM providers do we actually use, and for what? Do we need both `motor` and `pymongo`? How much code would replacing the email provider touch? The service pages, *How deep it goes* and *Possible overlaps* answer that with evidence. **Export stack brief** writes it all up for a design doc or an architecture review.

**Privacy and security reviews.** For a data-flow inventory, a vendor or subprocessor list, or a threat model, the overview is the list of every third party the code can send data to, with the line where it happens.

**Outside the editor.** The scanner is a standalone binary (`bin/egresslens` in the extension, or `core/` built from source). `egresslens scan <folder>` prints one JSON object per line, so you can script it. The output format isn't stable yet.

## What you get

**Overview page**: opens the first time you scan a project, or any time from the status bar.
- **Summary**: what the project talks to.
- **Map**: the parts of your code on the left, everything they talk to on the right, with lines weighted by calls. Things that belong together sit in one box, and every box says why: addresses on the same site (`googleapis.com`), packages built on each other (`motor` on `pymongo`), look-alike SDKs (`openai` and `anthropic`), packages that share a topic. Scroll to zoom, click a box to zoom onto it, click anything to see what it's connected to, double-click a service for its page. The layout is computed, not random, so the same project always draws the same map.
- **Keys you need**, with the line where each one is read.
- **Where to start reading**: the files that touch the most services.
- **Service pages**: one per service or package, with its description and homepage, the hosts it connects to, how it reaches the network, its settings, and every call site.

**What it talks to** (sidebar): everything the code reaches over the network, named by the most specific thing the code shows:

```
This project talks to 14 named destinations, plus 1 whose address comes from configuration.

 📦 stripe              package · 3 calls in 2 files        Python bindings for the Stripe API
 📦 motor               package · 24 calls in 30 files      Non-blocking MongoDB driver
 🌐 api.razorpay.com    HTTP API · 1 call in 1 file
 ⚙  settings.MAILER_URL  address from config · 1 call
 ❓ address decided at runtime · 4 calls
```

Expand any entry to see its files and exact lines, and click to jump there. You can also filter the list, or group it by kind.

**Needed to run locally**: the environment variables the code reads.
- Sorted by what they are: **secrets** (`STRIPE_SECRET_KEY`), **addresses** (`MONGODB_URI`, `LEDGER_API_BASE`), **switches and tuning** (`LOG_LEVEL`, `FEATURE_X_ENABLED`, `MAX_RETRIES`) and other settings. Only secrets and addresses without a default count as *must be set*; switches are optional and folded away.
- Grouped under the service they configure, when the variable's first word names it (`STRIPE_SECRET_KEY` → stripe, `MONGODB_URI` → motor).
- Flagged when they're missing from `.env.example`.

**Inline labels**: above every line that leaves the machine, for example `→ stripe`, `⚙ client for httpx` or `→ api.razorpay.com · HTTP API`.

**Onboarding notes**: one click copies a Markdown summary, ready for a README or a first-week doc.

## Deciding about your stack

EgressLens keeps track of every service the project uses, so you can decide what to keep, replace or merge.

- **What each one is used for.** A service's page lists the API calls the code makes, most used first: `AsyncOpenAI.responses.create ×3`, `Customer.create`, `AsyncIOMotorClient.find_one ×6`. It also shows which parts of the project use it.
- **How deep it goes.** Each service is marked as:
  - *one place*: everything goes through one file, so it's easy to swap;
  - *contained*: a local change;
  - *spread*: replacing it touches many parts of the project, so a wrapper would help.
- **Possible overlaps**, each with its evidence and no list of services behind it:
  - *same destination*: the code calls `generativelanguage.googleapis.com` over raw HTTP **and** uses the `google-genai` SDK, which talks to the same host;
  - *built on*: `motor` is built on `pymongo`, and the project uses both;
  - *look alike*: `openai` and `anthropic` are SDKs built the same way, for similar APIs;
  - *same topic*: packages that describe themselves with the same keywords.
- **Stack brief.** **EgressLens: Export stack brief** writes the whole picture as Markdown: services, versions, usage, reach, overlaps and keys. Paste it into a design doc or a review, or bring it to the discussion about alternatives.

## No list of services

EgressLens has no catalog of known services. It reads the packages your project actually uses:

1. **Seeds.** For each language, it knows the standard library's *outbound* network functions: Python's `socket`, `http.client` and `urllib`; Node's `http`, `net` and `fetch`; Go's `net/http`, `net` and `database/sql`. Servers (`listen`, `bind`, `serve`) aren't included.
2. **Package summaries.** For every third-party package your code calls, it reads the installed source (`node_modules`, your Python environment, Go's module cache). It works out which of the package's functions and classes reach those seeds, following inheritance, attributes and the package's own dependencies. Each package is summarised once and cached on your machine.
3. **Your calls.** Each call into a package is judged against that summary at the level of the function or class:
   - `httpx.AsyncClient().get` counts;
   - `jwt.PyJWKClient` counts;
   - `jwt.decode` doesn't;
   - `numpy.array` doesn't.
4. **Names** come from the code and the package's own metadata:
   - a URL in the call (`api.razorpay.com`), or a URL constant passed in;
   - a configuration name (`settings.PAYMENTS_BASE_URL`, `process.env.API_URL`), followed through variables and objects: `url := fmt.Sprintf("%s/webhooks", cfg.Endpoint)`, `self.base_url = settings.API_URL`, `httpx.Client(base_url=settings.API_URL)`;
   - otherwise the package itself, with the description from its metadata and the hosts its code connects to.
   
   An address nobody can name before the code runs is grouped by where it's decided: *address decided at runtime in WebhookDeliveryWorker*.

   A package the code uses only as a way to call URLs (`httpx`, `requests`, `fetch`) is a route, not a destination: its calls are listed under the address they reach.

So it works for any repository, including the SDK nobody has heard of and your company's internal client.

**Packages that aren't installed** are listed as *not checked*, never guessed. From that list you have two options:
- **Install dependencies**: EgressLens types the usual command (`npm ci`, `uv sync`, `pip install -r requirements.txt`, `go mod download`…) into a terminal, for you to check and run.
- **Download source to check**: EgressLens downloads the package source from npm, PyPI or the Go module proxy, using versions from your lockfiles where it can. It only reads the files: nothing is installed or run. This is opt-in (`egresslens.fetchPackages`) and only works in trusted workspaces.

## How far to trust it

- **Deterministic.** EgressLens is plain static analysis: no language models, no heuristics that change from run to run. The same code and the same installed packages always give the same answer, and every finding can be traced to the line and the rule that produced it. A test checks this: repeated cold scans give byte-identical output.

- It reads code and never runs it. Nothing about your project is sent anywhere. (The optional download only requests package names and versions from the public registries.)
- Every finding says **how it was recognised**: from the package, from the URL in the call, from a request object, or *probably*, from the only URL in the same function. Hover a finding, or open its page.
- It follows imports, assignments, constructor arguments, class attributes and inheritance, but it isn't a type checker. A client handed through many layers of dynamic code can be missed, and a package that builds its API at runtime is judged as a whole.
- **Compiled code** is read only as far as its symbol table. A Python package's own compiled module counts as network when it uses the operating system's `connect` and `getaddrinfo` (grpc's `cygrpc`). Libraries bundled next to it aren't read, so drivers whose network code lives in a bundled C library (psycopg2's libpq, confluent-kafka's librdkafka) aren't found yet, and neither is psycopg 3, which picks its implementation at runtime.
- Test files are skipped by default, since they usually call mocks. Turn on `egresslens.includeTests` to include them.

Speed on a laptop:

| Repository | Files | First scan | Afterwards |
|---|---|---|---|
| Python + TS backend, 30 network packages | 1,250 | 3.9 s | 0.6 s |
| Go + JS web app | 2,095 | 2.7 s | 0.3 s |

The first scan includes summarising the dependencies. Summaries are cached per package version and shared across projects, so the next project that uses the same packages starts faster. Results stream in as files finish, and saving a file rescans only that file.

## Languages

Python and Go first, then TypeScript and JavaScript:
- **Python:** the description, keywords and dependencies come from each package's metadata.
- **Go:** the description comes from the package doc comment. Calls through your own functions' declared result types and through struct fields are followed (`g.getClient().Repositories.Get`, `tx := s.db.BeginTx(..)`), and functional options (`WithContext`) aren't counted as calls.
- **Go databases:** `database/sql` calls, and libraries that only reach the network through it (squirrel, sqlx), are named after the driver the project imports: `_ "github.com/lib/pq"` makes them **lib/pq**, read from the driver's own `sql.Register("postgres", …)`. A driver that doesn't use the network (an embedded SQLite, a mock with its own driver) isn't reported.

## Settings

| Setting | Default | |
|---|---|---|
| `egresslens.includeTests` | `false` | Also scan test files |
| `egresslens.codeLens` | `true` | Show what each line talks to, above the line |
| `egresslens.pythonSitePackages` | | A Python `site-packages` folder to read packages from. Overrides the environment selected in the Python extension; only needed without it, when the environment isn't `.venv` / `venv` / `env` or `$VIRTUAL_ENV` |
| `egresslens.fetchPackages` | `false` | Download the source of packages that aren't installed, to check them |
| `egresslens.openOverview` | `true` | Open the overview the first time a project is scanned |

## Open source

MIT licensed, built only on open-source components:
- tree-sitter and its official grammars;
- ripgrep's `ignore` crate;
- rayon, regex and serde;
- ureq, flate2, tar and zip for the optional downloads;
- [Cytoscape.js](https://js.cytoscape.org) (MIT) to draw the map, bundled with the extension: the overview loads nothing from the network.

## Contributing

Issues and pull requests are welcome. Good first contributions:
- a network function a language's standard library has that EgressLens doesn't know yet (the seeds in `core/src/lang.rs`);
- a pattern of code it doesn't follow yet: open an issue with a few lines that reproduce it;
- wrong or missing results on a public repository: the repository and the line help most.

[CONTRIBUTING.md](CONTRIBUTING.md) explains how detection works and where each part lives. Before opening a pull request:

```bash
cd core && cargo test --release
cd .. && npm run compile && npx eslint src && npm test
```

The project's rules: no language models, deterministic output, no list of known services, and open-source dependencies only.

## Security

Please report security problems privately through **Report a vulnerability** on the repository's [Security tab](https://github.com/sunny-dubey/egresslens/security), not in a public issue.

## License

[MIT](LICENSE). Licences of the software bundled with the extension are in [ThirdPartyNotices.md](ThirdPartyNotices.md).
