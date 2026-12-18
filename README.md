# EgressLens

[![VS Code Marketplace](https://vsmarketplacebadges.dev/version-short/SunnyDubey.egresslens.svg)](https://marketplace.visualstudio.com/items?itemName=SunnyDubey.egresslens)
[![Installs](https://vsmarketplacebadges.dev/installs-short/SunnyDubey.egresslens.svg)](https://marketplace.visualstudio.com/items?itemName=SunnyDubey.egresslens)
[![Open VSX](https://img.shields.io/open-vsx/v/SunnyDubey/egresslens?label=Open%20VSX)](https://open-vsx.org/extension/SunnyDubey/egresslens)
[![Open VSX downloads](https://img.shields.io/open-vsx/dt/SunnyDubey/egresslens?label=Open%20VSX%20downloads)](https://open-vsx.org/extension/SunnyDubey/egresslens)
[![CI](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml/badge.svg)](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A VS Code extension that shows what a project talks to over the network (services, packages, HTTP APIs) and where in the code each call happens, plus which keys you need to run it.

It's static analysis: no language models, no built-in list of services, and the same code always gives the same result. It reads your code and the source of your installed packages. It never runs them, and it sends nothing about your project anywhere. The opt-in package download (`egresslens.fetchPackages`) only requests package names and versions from public registries.

![EgressLens overview of a Python, Go and TypeScript app](media/screenshot-overview.png)

## Features

- **Overview page**: every service, package and address the code reaches, which parts of the code use each one, and the files to read first.
- **Sidebar**: each destination with its files and lines. Click one to jump to the line.
- **Inline labels**: `→ stripe` or `→ api.razorpay.com · HTTP API` above every line that makes a network call.
- **Needed to run locally**: the environment variables the code reads, split into secrets, addresses and switches, with any missing from `.env.example` flagged.
- **Stack review**: what each service is used for, how widely it's used, and possible overlaps (for example `motor` together with `pymongo`). **Export stack brief** writes all of this as Markdown.
- **Onboarding notes**: copies a Markdown summary for a README or a first-week doc.

Supported languages: **Python**, **Go**, **TypeScript/JavaScript**.

## Install

**VS Code** (1.100+): search for **EgressLens** in the Extensions view, or install it from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=SunnyDubey.egresslens):

```bash
code --install-extension SunnyDubey.egresslens
```

**VSCodium, Cursor, Windsurf, Antigravity, Gitpod, Theia**: search for **EgressLens** in the Extensions view. These install from [Open VSX](https://open-vsx.org/extension/SunnyDubey/egresslens).

**Offline**: download the `.vsix` for your platform (`darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`, `win32-x64`, `win32-arm64`) from the [latest release](https://github.com/sunny-dubey/egresslens/releases/latest) and run `code --install-extension egresslens-<platform>.vsix`.

**From source** (needs Node 20+ and Rust):

```bash
git clone https://github.com/sunny-dubey/egresslens && cd egresslens
npm ci && npm run build:core
npx @vscode/vsce package -o egresslens.vsix
code --install-extension egresslens.vsix --force
```

## Usage

Open a project and the scan starts on its own. The overview opens after the first scan. To open it later, click **EgressLens** in the status bar.

EgressLens reads the project's installed packages (`.venv`, `node_modules`, the Go module cache) to work out which calls use the network. Packages that aren't installed show up as *not checked*. EgressLens never guesses about them. To check them:

- Run **EgressLens: Install dependencies**. It types the project's install command into a terminal for you to run, and rescans when the command finishes.
- Or turn on `egresslens.fetchPackages` to download just the source of the missing packages, without installing or running anything. Results from installed packages show right away and update when the downloads finish.

The scanner also works on its own: `egresslens scan <folder>` prints one JSON object per line. The output format isn't stable yet.

## How it works

1. **Seeds**: each language's built-in outbound network functions, such as Python's `socket` and `urllib`, Node's `http` and `fetch`, and Go's `net/http` and `database/sql`.
2. **Package summaries**: for each package your code calls, EgressLens reads its installed source and works out which of its functions reach a seed. Summaries are cached per package version.
3. **Your calls** are checked against those summaries. Each one is named from a URL in the code, a configuration name (`settings.API_URL`), or the package's own metadata. An address that's only known at runtime is labelled *decided at runtime*.

Every finding says how it was recognised. See [CONTRIBUTING.md](CONTRIBUTING.md) for the details.

## Limitations

- It isn't a type checker. A client passed through many layers of dynamic code can be missed.
- Compiled code is read only as far as its symbol table, so drivers whose network code is in a bundled C library (libpq, librdkafka) aren't detected yet.
- Test files are skipped unless `egresslens.includeTests` is on.

## Settings

| Setting | Default | Description |
|---|---|---|
| `egresslens.includeTests` | `false` | Also scan test files |
| `egresslens.codeLens` | `true` | Show inline labels above network calls |
| `egresslens.pythonSitePackages` | | `site-packages` folder to read when the environment isn't detected automatically |
| `egresslens.fetchPackages` | `false` | Download the source of packages that aren't installed, to check them (trusted workspaces only) |
| `egresslens.openOverview` | `true` | Open the overview after the first scan |

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. To report wrong or missing results, include a few lines of code that reproduce the problem.

## Security

Report vulnerabilities privately on the [Security tab](https://github.com/sunny-dubey/egresslens/security), not in a public issue.

## License

[MIT](LICENSE). Licences for the bundled software are in [ThirdPartyNotices.md](ThirdPartyNotices.md).
