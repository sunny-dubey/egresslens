# EgressLens

**See what your code talks to over the network: which services and packages, where, and what you need to run it.**

You've just opened a project you don't know. Before changing anything, you want to know what it talks to. Does it take payments? Call an LLM? Store files somewhere? Send email? And which keys will you need to run it locally?

EgressLens answers that the moment you open the project, from the code itself.

## What you get

**Overview page**: opens the first time you scan a project, or any time from the status bar.
- **Summary**: what the project talks to.
- **Map**: your project in the middle, everything it talks to around it.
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
- Grouped under what they configure (`STRIPE_SECRET_KEY` → stripe).
- Split into variables with and without a default.
- Flagged when they're missing from `.env.example`.

**Inline labels**: above every line that leaves the machine, for example `→ stripe`, `⚙ client for httpx` or `→ api.razorpay.com · HTTP API`.

**Onboarding notes**: one click copies a Markdown summary, ready for a README or a first-week doc.

## No list of services

EgressLens has no catalog of known services. It reads the packages your project actually uses:

1. **Seeds.** For each language, it knows the standard library's *outbound* network functions: Python's `socket`, `http.client` and `urllib`; Node's `http`, `net` and `fetch`; Go's `net/http` and `net`. Servers (`listen`, `bind`, `serve`) aren't included.
2. **Package summaries.** For every third-party package your code calls, it reads the installed source (`node_modules`, your Python environment, Go's module cache). It works out which of the package's functions and classes reach those seeds, following inheritance, attributes and the package's own dependencies. Each package is summarised once and cached on your machine.
3. **Your calls.** Each call into a package is judged against that summary at the level of the function or class:
   - `httpx.AsyncClient().get` counts;
   - `jwt.PyJWKClient` counts;
   - `jwt.decode` doesn't;
   - `numpy.array` doesn't.
4. **Names** come from the code and the package's own metadata:
   - a URL in the call (`api.razorpay.com`), or a URL constant passed in;
   - a configuration name (`settings.PAYMENTS_BASE_URL`, `process.env.API_URL`);
   - otherwise the package itself, with the description from its metadata and the hosts its code connects to.

So it works for any repository, including the SDK nobody has heard of and your company's internal client.

**Packages that aren't installed** are listed as *not checked*, never guessed. From that list you have two options:
- **Install dependencies**: EgressLens types the usual command (`npm ci`, `uv sync`, `pip install -r requirements.txt`, `go mod download`…) into a terminal, for you to check and run.
- **Download source to check**: EgressLens downloads the package source from npm, PyPI or the Go module proxy, using versions from your lockfiles where it can. It only reads the files: nothing is installed or run. This is opt-in (`egresslens.fetchPackages`) and only works in trusted workspaces.

## How far to trust it

- It reads code and never runs it. Nothing about your project is sent anywhere. (The optional download only requests package names and versions from the public registries.)
- Every finding says **how it was recognised**: from the package, from the URL in the call, from a request object, or *probably*, from the only URL in the same function. Hover a finding, or open its page.
- It follows imports, assignments, constructor arguments, class attributes and inheritance, but it isn't a type checker. A client handed through many layers of dynamic code can be missed, and a package that builds its API at runtime is judged as a whole.
- Test files are skipped by default, since they usually call mocks. Turn on `egresslens.includeTests` to include them.

Speed on a laptop:

| Repository | Files | First scan | Afterwards |
|---|---|---|---|
| Python + TS backend, 30 network packages | 1,250 | 3.9 s | 0.6 s |
| Gitea (Go + JS) | 2,095 | 2.7 s | 0.3 s |

The first scan includes summarising the dependencies. Summaries are cached per package version and shared across projects, so the next project that uses the same packages starts faster. Results stream in as files finish, and saving a file rescans only that file.

## Languages

TypeScript, JavaScript, Python and Go.

## Settings

| Setting | Default | |
|---|---|---|
| `egresslens.includeTests` | `false` | Also scan test files |
| `egresslens.codeLens` | `true` | Show what each line talks to, above the line |
| `egresslens.pythonSitePackages` | | A Python `site-packages` folder, if the environment isn't `.venv` / `venv` / `env` or `$VIRTUAL_ENV` |
| `egresslens.fetchPackages` | `false` | Download the source of packages that aren't installed, to check them |
| `egresslens.openOverview` | `true` | Open the overview the first time a project is scanned |

## Open source

MIT licensed, built only on open-source components:
- tree-sitter and its official grammars;
- ripgrep's `ignore` crate;
- rayon, regex and serde;
- ureq, flate2, tar and zip for the optional downloads.
