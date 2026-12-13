# Changelog

## Unreleased

- **Dependency scanning**: calls into third-party SDKs that aren't in the catalog are found by reading the installed package's source (`node_modules`, Python environments, Go module cache). Network-centric packages count fully; other packages only where the called class or function makes network calls. Packages that aren't installed are reported as unchecked.
- "Needed to run locally" separates variables with and without a default, flags ones missing from `.env.example`, and links keys to a service only when they're named after it or passed straight into its client.
- Services that are only set up or mentioned say so, instead of "0 calls". Optional grouping by category.

## 0.1.0 (preview)

First release.

- **External services** view: every outbound network call in the project, grouped by service (80+ recognised, from Stripe and OpenAI to AWS S3 and Twilio), each with a one-line explanation, its files and exact lines.
- **Needed to run locally** view: environment variables the code reads, grouped under the service they configure.
- Inline labels above each line that leaves the machine.
- **Copy onboarding notes**: a Markdown summary for a README or first-week doc.
- Languages: TypeScript, JavaScript, Python, Go.
- Native scanner: about a second for repositories the size of Kubernetes or VS Code, cached afterwards; saving a file rescans only that file.
- Works in Restricted Mode: it only reads files, never runs the project's code. Nothing leaves your machine.
