# Changelog

## 0.1.0 (preview)

First release.

- **External services** view: every outbound network call in the project, grouped by service (80+ recognised, from Stripe and OpenAI to AWS S3 and Twilio), each with a one-line explanation, its files and exact lines.
- **Needed to run locally** view: environment variables the code reads, grouped under the service they configure.
- Inline labels above each line that leaves the machine.
- **Copy onboarding notes**: a Markdown summary for a README or first-week doc.
- Languages: TypeScript, JavaScript, Python, Go.
- Native scanner: about a second for repositories the size of Kubernetes or VS Code, cached afterwards; saving a file rescans only that file.
- Works in Restricted Mode: it only reads files, never runs the project's code. Nothing leaves your machine.
