# EgressLens

[![VS Code Marketplace](https://vsmarketplacebadges.dev/version-short/SunnyDubey.egresslens.svg)](https://marketplace.visualstudio.com/items?itemName=SunnyDubey.egresslens)
[![Installs](https://vsmarketplacebadges.dev/installs-short/SunnyDubey.egresslens.svg)](https://marketplace.visualstudio.com/items?itemName=SunnyDubey.egresslens)
[![Open VSX](https://img.shields.io/open-vsx/v/SunnyDubey/egresslens?label=Open%20VSX)](https://open-vsx.org/extension/SunnyDubey/egresslens)
[![CI](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml/badge.svg)](https://github.com/sunny-dubey/egresslens/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Shows what a project talks to over the network, where each call is made, and which environment variables it needs to run.

Static analysis only: no language models, no service catalog, deterministic output. Reads your code and your installed packages' source; never runs either.

## Features

- **Overview**: every service, package and address the code reaches, and which parts of the code use it.
- **Sidebar**: destinations with file and line; click to jump.
- **Inline labels**: `→ stripe`, `→ api.razorpay.com · HTTP API` above each network call.
- **Needed to run locally**: environment variables read, split into secrets, addresses and switches; those missing from `.env.example` are flagged.
- **Stack review**: usage and overlaps (e.g. `motor` + `pymongo`). **Export stack brief** writes it as Markdown.
- **Onboarding notes**: copies a Markdown summary.

Languages: Python, Go, TypeScript/JavaScript.

## Install

- **VS Code** (1.100+): `code --install-extension SunnyDubey.egresslens`, or search **EgressLens** in Extensions.
- **VSCodium, Cursor, Windsurf, Antigravity, Gitpod, Theia**: search **EgressLens** ([Open VSX](https://open-vsx.org/extension/SunnyDubey/egresslens)).
- **Offline**: `.vsix` per platform on the [latest release](https://github.com/sunny-dubey/egresslens/releases/latest).
- **From source** (Node 20+, Rust):

  ```bash
  git clone https://github.com/sunny-dubey/egresslens && cd egresslens
  npm ci && npm run build:core
  npx @vscode/vsce package -o egresslens.vsix
  code --install-extension egresslens.vsix --force
  ```

## Usage

Scans on open. Reopen the overview from **EgressLens** in the status bar.

Calls into packages that aren't installed are reported as *not checked*. To check them, either:

- run **EgressLens: Install dependencies**: types the install command into a terminal for you to run, then rescans; or
- set `egresslens.fetchPackages`: downloads the missing packages' source from npm, PyPI and the Go module proxy. Nothing is installed or run. Trusted workspaces only.

CLI: `egresslens scan <folder>` prints JSON lines (format not yet stable).

## How it works

1. **Seeds**: each language's built-in network functions (Python `socket`, `urllib`; Node `http`, `fetch`; Go `net/http`, `database/sql`).
2. **Package summaries**: which functions of each installed package reach a seed. Cached per package version.
3. **Your calls** are matched against the summaries and named from a URL in the code, a config name (`settings.API_URL`) or package metadata. Otherwise: *decided at runtime*.

Each finding records how it was recognised. Details: [CONTRIBUTING.md](CONTRIBUTING.md).

## Limitations

- Not a type checker: clients passed through deep dynamic code can be missed.
- Compiled code is read only to its symbol table, so drivers with network code in bundled C libraries (libpq, librdkafka) aren't detected.
- Test files are skipped unless `egresslens.includeTests` is on.

## Settings

| Setting | Default | |
|---|---|---|
| `egresslens.includeTests` | `false` | Scan test files |
| `egresslens.codeLens` | `true` | Inline labels |
| `egresslens.pythonSitePackages` | | `site-packages` path when the environment isn't detected |
| `egresslens.fetchPackages` | `false` | Download source of packages that aren't installed |
| `egresslens.openOverview` | `true` | Open the overview after the first scan |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). For wrong or missing results, include a minimal code sample.

## Security

Report vulnerabilities privately via the [Security tab](https://github.com/sunny-dubey/egresslens/security).

## License

[MIT](LICENSE). Bundled software: [ThirdPartyNotices.md](ThirdPartyNotices.md).
