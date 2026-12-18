# Changelog

## Unreleased

- **The overview stays short on large projects.** "Talks to" lists the named destinations, up to 40, and folds addresses from configuration and those decided at runtime into a collapsed group each, explained once instead of on every row. On a project with ~200 such addresses the page is a quarter of its old length.
- **The table says how busy each part is.** Each row of "Which parts of the code talk to what" shows its total, so a row whose calls are all in columns scrolled off to the right no longer looks empty. The shades for 1–2, 3–9 and 10+ calls are easier to tell apart.
- Group headings in the table no longer run into each other; a long one is cut short, with the full name on hover.
- JavaScript's built-in calls show as the code writes them (`fetch`), not `<global>.fetch`.
- "Where to start reading" puts tests and fixtures after the code they test.
- The Python environment line only appears when the project has Python code or Python packages to check, not for a Go project with a `pyproject.toml` for its linters.
- Rescan is a link next to the scan time instead of a third button; the header drawing is shorter; tags no longer break across lines.
- CodeLens on a call whose address is decided at runtime reads "→ network call · address decided at runtime" without repeating the file name.
- **Downloading packages checks the ones the project uses most.** With `egresslens.fetchPackages`, the packages the project imports are now downloaded first, most-called first and several at a time, before their own dependencies. Before, a large project could use up the download limit on dependencies of dependencies, leaving its main packages unchecked: on one large TypeScript monorepo, packages still unchecked went from 152 to 1 after one scan, and to none after a few rescans. When the limit is reached, the overview says so and offers Rescan to continue. Packages that couldn't be downloaded are no longer offered a download again.
- **The locked versions are downloaded.** Versions now come from `yarn.lock` and `pnpm-lock.yaml` as well as `package-lock.json`, instead of the latest release. npm aliases (`"io-ts": "npm:@bitgo-forks/io-ts@2.1.4"`) download the package they stand for.
- **Each rescan checks more.** A package summary that's missing a dependency because of the download limit is no longer saved, so the next scan works it out again with more packages downloaded. Summaries are recomputed once after updating.
- Fixed: imports that TypeScript resolves inside the project were taken for npm packages (and downloaded from npm): ones under a `baseUrl` (`modules/sdk` with `"baseUrl": "."`), and `paths` aliases such as `@components/*`.

## 0.5.1

- No longer marked as a preview on the VS Code Marketplace and Open VSX.
- README: install from the VS Code Marketplace, and how to check packages that aren't installed.

## 0.5.0

- **Results appear right away when package downloads are on.** With `egresslens.fetchPackages`, the overview used to stay empty until every package not installed had been downloaded and read, which took minutes on a large project. Now the results from the installed packages show within seconds, the Getting started checklist says which packages are being downloaded, and the results update when the downloads finish. The final results are the same as before.
- **Installing dependencies rescans when it's done.** "Install dependencies" still only types the command into a terminal for you to run; once it finishes successfully, EgressLens now rescans by itself, and if it fails it says so with the exit code. The message names the command and says to press Enter in the terminal. Needs the terminal's shell integration (on by default for bash, zsh, fish and PowerShell); without it, the Rescan button works as before.
- Fixed: when a scan was restarted (the Python environment arriving a moment after the folder opened, or a setting changing), the replaced scan's exit marked the new one as finished, so the overview showed nothing while it was still scanning. A replaced scan's leftover output is also ignored now.
- Fixed: in a Go repository with several `go.mod` files requiring one module at different versions, which version was read depended on the order the folders were listed in, so two machines could disagree. The highest version is now used. Versions are also compared as versions (v1.10.0 is after v1.9.0) when picking a dependency's newest cached version, and lines inside a `replace (…)` block are no longer read as requirements.

## 0.4.1

- **Published to the VS Code Marketplace.** The publisher ID is now `SunnyDubey` (the ID `sunny-dubey` was taken there), so the extension is `SunnyDubey.egresslens` on both the VS Code Marketplace and Open VSX. Earlier versions on Open VSX under `sunny-dubey` won't update to this one; uninstall them and install `SunnyDubey.egresslens`.
- **A monorepo's own packages are no longer "not checked".** In a JavaScript or TypeScript monorepo, packages listed in `pnpm-workspace.yaml`, the root `package.json`'s `workspaces` or `lerna.json` are the project's own code, as is a package importing its own name. On n8n the "not checked" list drops from 465 to 391 packages, and next.js, supabase-js, axios and consul's UI no longer list themselves. Scans are also faster: imports of the project's own packages no longer make a file worth parsing.
- Fixed: the global `fetch` handed on without being called (`const send = options.fetch ?? fetch`) was only found when the file also happened to import something else that needed parsing.

## 0.4.0

- **The map is now a table.** "Which parts of the code talk to what" has a row per part of your code and a column per thing it talks to, with the calls counted in each cell and related things grouped under one heading. On a real project the map's lines crossed into a tangle you had to click through; the table reads at a glance, works with the keyboard and screen readers, and clicking a number lists the exact lines. Cytoscape.js is no longer bundled, so the extension is smaller and has one dependency fewer.
- **A header drawn from the project.** The overview's header photo is replaced by a drawing of the project's code and what it talks to, in theme colours so light, dark and high-contrast themes all work. Python projects get a snake winding from the code to its destinations, Go projects parallel lanes with arrows, and other languages a network of curves. The main language's name is written on the right in a gradient of its colours. A line under the title names the languages and their share of the files, from the scanner's new per-language file counts. Everything is original drawing, with no logos or images to licence, and the same project always draws the same picture. The photo and its credit are removed.
- **Uses the Python environment VS Code already chose.** With the Python extension installed, EgressLens reads packages from the folder's selected environment (Poetry, Pipenv, conda, pyenv, uv), so packages installed outside the project are no longer "not checked". Nothing is run: the site-packages folder is found on disk. Switching environments rescans. The overview says which environment it read, with a link to change it, and offers "Select Python environment" when packages are missing from it. `egresslens.pythonSitePackages` still takes priority, and Restricted Mode ignores both.
- **Getting started.** The overview opens with a short checklist: install dependencies or download package source if some packages couldn't be checked, set the required keys, and the first file to read. The packages that weren't checked are listed in that step, so the install and download buttons appear only once.
- **A deeply nested file no longer stops the scan.** Code nested tens of thousands of levels deep (generated data tables) overflowed the stack and aborted the whole scan; the syntax tree is now walked without recursion.
- **The file cache checks content when timestamps can't be trusted.** A file edited without changing its size, within the same timestamp tick or with its modification time restored (`tar`, `rsync -a`), was served from the cache with its old findings. Such files are now compared by content.
- Fixed: a Python module beside the importing script, hidden from the scan by a `.gitignore` pattern, was reported as a package "not checked". It is the project's own.
- Tests: the same project now gives identical results with 1, 2 or 8 threads, from warm caches, and with the prefilter off; the extractor has unit tests for Python and Go.

## 0.3.1

- The Marketplace and Extensions view now show the overview screenshot and badges in the README.
- The overview has a header photo ("a delivery robot waits at a crosswalk at night", by Dima Pechurin on Unsplash), bundled with the extension and credited in `ThirdPartyNotices.md`.
- **Security:** a repository's own settings can no longer choose the program EgressLens runs (`egresslens.binaryPath` is now machine-scoped), and in Restricted Mode the path and download settings are ignored. Downloading package source needs your own consent: a repository that commits `"egresslens.fetchPackages": true` no longer turns it on.
- **Security:** package names and versions taken from a repository's lockfiles are checked before they become folders or URLs, so a crafted lockfile can't make a download write outside EgressLens's cache. Unpacking a download stops at 200 MB.
- Fixed: non-ASCII text right before a URL (`"请访问https://…"`) crashed the scan.
- Licences: TLS for downloads now uses your operating system's certificates instead of a bundled list (`webpki-roots`, whose CDLA licence isn't OSI-approved). `ThirdPartyNotices.md` now covers every Rust crate in the scanner.

## 0.3.0

- **A map you can zoom into.** The overview's map now shows the parts of your code on one side and what they talk to on the other, with lines weighted by calls. Things that belong together are grouped in boxes: addresses on the same site, packages built on each other, look-alike SDKs, packages that share a topic. Every group says why it exists. Click a box to zoom onto it; click anything to see what it's connected to. Positions are computed, not random, so the same project always draws the same map. Drawn with Cytoscape.js (MIT), bundled with the extension; nothing is loaded from the network.
- **Less noise.** A package the code uses to call URLs (httpx, requests) is a route, not a destination: its calls are listed by the address they reach, or as "address decided at runtime in <class>".
- **Keys sorted by what they are.** Secrets, addresses, switches and tuning, other settings. Only secrets and addresses with no default count as "must be set"; switches are optional and folded away.
- A key is linked to a service only when the variable's leading word names it (`GOOGLE_ADS_CLIENT_ID` is no longer tied to `googleapis.com`).
- Python namespace packages (`google-genai`, `google-cloud-*`) are named by the distribution that owns the module.
- Fixed: colour dots in the overview were blocked by the page's security policy.
- **Go databases are found.** `database/sql` calls are named after the driver the project imports (`_ "github.com/lib/pq"` → **lib/pq**), read from the driver's own `sql.Register` call. Query builders and wrappers that only reach the network through `database/sql` (squirrel, sqlx) are named after the same database. Drivers that don't use the network (an embedded SQLite, a mock with its own driver) aren't reported.
- **Addresses built from configuration are named.** EgressLens follows them through variables, clients and request objects: `url := fmt.Sprintf("%s/webhooks", cfg.Endpoint)`, `self.base_url = settings.API_URL`, `httpx.Client(base_url=settings.API_URL)`. Keyword arguments count only when their name says they're the address (`base_url=`, never `json=`).
- **Runtime addresses are grouped by where they're decided**, such as *address decided at runtime in WebhookDeliveryWorker*, instead of one bucket.
- **Python packages with compiled network code** (grpc's `cygrpc`) are followed: a call into the package's own compiled module counts when the binary uses the OS `connect` and `getaddrinfo`.
- Go struct fields declared on one line (`struct{ db *sql.DB }`) are followed.

## 0.2.1

- **No language models anywhere.** The optional advisor is removed: EgressLens is strictly deterministic static analysis. The same code and packages always give the same result, and a test checks it.
- Ties in package order are broken by name, and Go package docs are read in a fixed order, so the output never depends on hash or directory order.

## 0.2.0 (preview)

- **Deciding about the stack**:
  - **Usage profiles**: the API calls each service is used for, the parts of the project that use it, and how deep it goes (*one place*, *contained*, *spread*).
  - **Possible overlaps** with evidence: the same destination reached two ways, a package built on another that's also used directly, look-alike SDKs, shared topics.
  - **Export stack brief**: everything above as Markdown.
- **Go**:
  - package descriptions come from package doc comments;
  - calls through declared result types of the file's own functions and methods are followed;
  - functional options (`WithX`) aren't counted as network calls.
- Packages report their direct dependencies and keywords. The project's own modules are no longer listed as "not checked".

- **No more service catalog.** Detection comes from the packages the project uses:
  - EgressLens reads each one's installed source and works out which of its functions and classes reach the language's built-in network functions, following inheritance, attributes and dependencies;
  - calls are judged per function (`jwt.PyJWKClient` counts, `jwt.decode` doesn't);
  - summaries are cached per package version, across projects.
  
  It works for any SDK, including private ones.
- Names come from the code and the package's metadata:
  - hosts from URLs and URL constants;
  - configuration names such as `settings.PAYMENTS_BASE_URL` or `process.env.API_URL`;
  - package descriptions, homepages and the hosts their code connects to.
- **Overview page**:
  - a summary and a map of what the project talks to;
  - the keys you need;
  - where to start reading;
  - a legend;
  - a page per service or package.
  
  It opens the first time a project is scanned.
- **Packages that aren't installed** are listed as not checked. You can install the dependencies (the command is typed into a terminal for you), or let EgressLens download their source from npm, PyPI or the Go proxy to read it (`egresslens.fetchPackages`, opt-in, trusted workspaces only).
- Filter the services view; group it by kind.
- "Needed to run locally":
  - separates variables with and without a default;
  - flags ones missing from `.env.example`;
  - links keys to what they configure when they're named after it or passed straight into it.

## 0.1.0 (preview)

First release.

- **External services** view: every outbound network call in the project, grouped by service (80+ recognised, from Stripe and OpenAI to AWS S3 and Twilio), each with a one-line explanation, its files and exact lines.
- **Needed to run locally** view: environment variables the code reads, grouped under the service they configure.
- Inline labels above each line that leaves the machine.
- **Copy onboarding notes**: a Markdown summary for a README or first-week doc.
- Languages: TypeScript, JavaScript, Python, Go.
- Native scanner: about a second for repositories the size of Kubernetes or VS Code, cached afterwards; saving a file rescans only that file.
- Works in Restricted Mode: it only reads files, never runs the project's code. Nothing leaves your machine.
