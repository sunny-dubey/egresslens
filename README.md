# EgressLens

**See every network call your code makes: which external services, where, and what you need to run it.**

You've just opened a project you don't know. Before changing anything, you want to know what it talks to: does it take payments? call an LLM? store files somewhere? send email? And which API keys will you need to run it locally?

EgressLens answers that in the sidebar, in about a second, even on very large codebases.

## What you get

**External services**: everything the code reaches over the network, grouped by service, with a one-line explanation of each:

```
This project talks to 8 external services. 4 more calls go to addresses decided at runtime.

 💳 Stripe            payments · 3 calls in 2 files
 ✨ OpenAI            AI / LLM · 2 calls in 2 files
 🗄  AWS S3            cloud · 2 calls in 2 files
 ✉  Resend            email · 1 call in 1 file
 🌐 api.partner.com   HTTP API · 1 call in 1 file
 ❓ HTTP / network (destination not in code) · 4 calls
```

Expand a service to see the files and exact lines; click to jump there. That's where to start reading to understand that part of the project.

**Needed to run locally**: the environment variables the code reads, grouped under the service they configure (`STRIPE_SECRET_KEY` → Stripe, `OPENAI_API_KEY` → OpenAI). That's your list of keys for a local `.env`.

**Inline labels**: above every line that leaves the machine: `→ Stripe · payments`, `⚙ client for OpenAI`, `🔗 Slack`.

**Onboarding notes**: one click copies a Markdown summary (services, where to start reading, keys needed), ready for a README or a first-week doc.

## Languages

TypeScript, JavaScript, Python and Go. More languages are added as small spec files; see [CONTRIBUTING.md](CONTRIBUTING.md).

## How it works, and how far to trust it

A native scanner (Rust + [tree-sitter](https://tree-sitter.github.io/)) reads your source code. It never runs it, and it never sends anything anywhere: everything stays on your machine.

- It reads the syntax of each file, follows imports and simple assignments (`stripe = new Stripe(key)`, `self.s3 = boto3.client("s3")`, `c := s3.NewFromConfig(cfg)`), and recognises 80+ services by their SDK, by the client they create, or by URLs in the code.
- **SDKs it has never heard of are still found.** When your code calls a third-party package that isn't in the catalog, EgressLens reads that package's installed source (`node_modules`, your Python `.venv`, Go's module cache) and checks whether it makes network calls. A package built around an HTTP client counts fully; for any other package, only calls into the parts that actually make network calls count (`jwt.PyJWKClient` yes, `numpy.array` no). Packages that aren't installed are listed as "couldn't be checked", never guessed.
- Every finding says **how it was recognised** (hover it): from the library, from the URL it calls, or *probably* from a URL nearby. Calls whose address is built at runtime are listed honestly as "destination not in code" rather than guessed.
- It doesn't understand types, so a client handed through several layers of your own code may be missed. Test files are skipped by default (they usually call mocks); turn on `egresslens.includeTests` to include them.

Speed, measured on a 10-core laptop (cold scan / after the first scan):

| Repository | Files | Cold | Cached |
|---|---|---|---|
| Kubernetes (Go) | 9,296 | 0.55 s | 0.07 s |
| VS Code (TypeScript) | 11,113 | 0.64 s | 0.07 s |
| A 7,000-file Python + TS monorepo | 7,154 | 0.9 s | 0.05 s |

Results stream in as files finish, and saving a file rescans only that file.

## Settings

| Setting | Default | |
|---|---|---|
| `egresslens.includeTests` | `false` | Also scan test files |
| `egresslens.codeLens` | `true` | Show the service above each line |
| `egresslens.pythonSitePackages` | | Python `site-packages` to check unknown packages in, if the environment isn't `.venv` / `venv` / `env` |

## Open source

MIT licensed, built only on open-source components (tree-sitter, ripgrep's `ignore` crate, rayon, aho-corasick, serde).
