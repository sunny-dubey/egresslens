# Changelog

## 0.2.0 (preview)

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
