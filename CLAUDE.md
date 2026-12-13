# EgressLens: rules for working on this repo

EgressLens is a VS Code extension that shows a first-time contributor what an unfamiliar project talks to over the network: services, packages, HTTP APIs, configured addresses. It shows where each one is used, how they overlap, and which keys are needed to run the project. "Contributor-oriented" means the *users* are newcomers to the project being analysed.

## Hard rules

- **No language models, anywhere.** No LLM calls, no "AI" features, no model-backed suggestions, not even optional ones. EgressLens is strictly deterministic static analysis.
- **Deterministic output.** The same code and installed packages must give byte-identical results.
  - Never let output depend on hash-map iteration, directory listing order or timing: sort, and break ties by name.
  - `core/tests/fixtures_test.rs::same_input_same_output` checks this.
- **No service catalog.** Don't reintroduce a list of known services (the old `services.json`).
  - Detection comes from the code and from each package's installed source, followed down to the language's built-in outbound network functions (the seeds in `core/src/lang.rs`).
  - Names come from the code (URLs, configuration names) and from package metadata.
- **Open source only.** Every dependency needs an OSI-approved licence. No commercial or source-available backends.
- **Reads code, never runs it.**
  - Installing dependencies is only ever *typed* into a terminal for the user to run.
  - Downloading package source (`egresslens.fetchPackages`) is opt-in and only allowed in trusted workspaces.
- **Never read a real `.env`.** Only `.env.example`-style files.
- **Honest over clever.**
  - Unknown destinations are "decided at runtime".
  - Packages that aren't installed are "not checked", never guessed.
  - Every finding says how it was recognised.

## Scope

- Priority languages: **Python and Go**. JS/TS must keep working. Don't add more languages unless asked.
- Speed on very large repositories is a goal: the Rust core does the work, and the TypeScript side only displays it.

## Before you call something done

```bash
cd core && cargo test --release        # known answers + determinism
cd .. && npm run compile && npx eslint src && npm test   # extension inside VS Code
```

- After changing the extractor or the prefilter, compare a scan with `EGRESSLENS_NO_PREFILTER=1`. The findings must be identical.
- After changing how summaries are computed, bump `ENGINE` in `core/src/deps.rs`.
- After changing what's extracted from a file, bump `CACHE_VERSION` in `core/src/main.rs`.
- Fixture expectations (`core/tests/fixtures/mixed.expected`) change only after checking every changed line by hand.
- For UI changes, look at the rendered overview, not only the tests.

## Git

- Branch per change, then a PR to `main`. CI must pass on Linux and Windows.
- A release is a `vX.Y.Z` tag on `main`. Keep `CHANGELOG.md` and the version in `package.json` in step.
- Never commit secrets. Tokens are set by the maintainer with `gh secret set`.
