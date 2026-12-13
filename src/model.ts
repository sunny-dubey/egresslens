// What the core found, organised the way a newcomer asks about it: by external service.
import * as vscode from 'vscode';

export interface CallSite {
	line: number;
	col: number;
	end_line: number;
	end_col: number;
	function: string;
	symbol: string;
	package: string;
	service: string;
	category: string;
	about: string;
	/** how the service was recognised: package, client argument, URL argument, request object, URL in function, URL literal, unknown destination */
	via: string;
	/** call: talks to the service; client setup: creates the client; reference: a URL to the service, used elsewhere */
	kind: 'call' | 'client setup' | 'reference';
}

export interface EnvRead {
	name: string;
	line: number;
	function: string;
	via: string;
	/** the code supplies a fallback, so a newcomer doesn't have to set it to get started */
	default: boolean;
}

export interface FileResult {
	path: string;
	lang: string;
	calls: CallSite[];
	env: EnvRead[];
}

export const UNKNOWN = 'HTTP / network (destination not in code)';
export const UNLISTED = 'SDK not in catalog';

export interface DepsMessage {
	packages: { name: string; ecosystem: string; network: boolean; centric: boolean; services: string[]; clients: string[]; calls: number }[];
	calls: Record<string, CallSite[]>;
	unchecked: { name: string; calls: number }[];
}
const GENERIC_CATEGORIES = new Set(['HTTP API', 'internal service', 'network client']);

export interface Located<T> { file: string; item: T }

export interface ServiceGroup {
	name: string;
	category: string;
	about: string;
	sites: Located<CallSite>[];
	files: string[];
	/** lines that actually talk to the service (not client setup or URL mentions) */
	calls: number;
	/** a named service (Stripe, AWS S3) rather than a bare host or unknown destination */
	known: boolean;
}

export interface EnvVar {
	name: string;
	reads: Located<EnvRead>[];
	/** read somewhere without a fallback: the code needs it set */
	required: boolean;
	/** listed in .env.example (or similar); undefined when the project has no such file */
	documented?: boolean;
	/** service this variable configures, and why we think so */
	service?: string;
	reason?: string;
}

export class Model {
	private files = new Map<string, FileResult>();
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChange = this.changed.event;
	stats: { files: number; parsed: number; ms: number } | undefined;
	scanning = false;
	/** names from .env.example-style files; undefined if the project has none */
	documented: Set<string> | undefined;
	/** third-party packages whose source wasn't installed, so the dependency scan couldn't check them */
	unchecked: { name: string; calls: number }[] = [];

	/** Calls found by scanning installed dependencies the catalog doesn't know. */
	addDeps(msg: DepsMessage, full: boolean): void {
		if (full) {
			this.unchecked = msg.unchecked;
		}
		for (const [path, calls] of Object.entries(msg.calls)) {
			const f = this.files.get(path) ?? { path, lang: '', calls: [], env: [] };
			f.calls = [...f.calls.filter(c => c.via !== 'dependency scan'), ...calls].sort((a, b) => a.line - b.line);
			this.files.set(path, f);
		}
	}

	clear(): void {
		this.files.clear();
		this.changed.fire();
	}

	set(result: FileResult): void {
		this.files.set(result.path, result);
	}

	remove(path: string): void {
		this.files.delete(path);
	}

	notify(): void {
		this.changed.fire();
	}

	file(path: string): FileResult | undefined {
		return this.files.get(path);
	}

	services(includeSetup = true): ServiceGroup[] {
		const byName = new Map<string, ServiceGroup>();
		for (const f of this.files.values()) {
			for (const c of f.calls) {
				if (!includeSetup && c.kind !== 'call') {
					continue;
				}
				let g = byName.get(c.service);
				if (!g) {
					g = { name: c.service, category: c.category, about: c.about, sites: [], files: [], calls: 0, known: !GENERIC_CATEGORIES.has(c.category) };
					byName.set(c.service, g);
				}
				g.sites.push({ file: f.path, item: c });
				if (c.kind === 'call') {
					g.calls++;
				}
			}
		}
		for (const g of byName.values()) {
			g.files = [...new Set(g.sites.map(s => s.file))].sort();
			g.sites.sort((a, b) => a.file.localeCompare(b.file) || a.item.line - b.item.line);
		}
		// named services first (most used first), then raw hosts, internal services, and unknown destinations last
		const rank = (g: ServiceGroup) => g.name === UNKNOWN ? 3 : g.category === 'internal service' ? 2 : g.known ? 0 : 1;
		// named services (catalog or found by dependency scan) the code actually calls come first, by how
		// much; then ones it only sets up or mentions; on a tie, catalog services before scanned packages
		return [...byName.values()].sort((a, b) => rank(a) - rank(b) || Number(b.calls > 0) - Number(a.calls > 0)
			|| b.calls - a.calls || Number(a.category === UNLISTED) - Number(b.category === UNLISTED)
			|| b.sites.length - a.sites.length || a.name.localeCompare(b.name));
	}

	envVars(): EnvVar[] {
		const byName = new Map<string, EnvVar>();
		for (const f of this.files.values()) {
			for (const e of f.env) {
				let v = byName.get(e.name);
				if (!v) {
					v = { name: e.name, reads: [], required: false };
					byName.set(e.name, v);
				}
				v.reads.push({ file: f.path, item: e });
				v.required ||= !e.default;
			}
		}
		const services = this.services().filter(s => s.known);
		for (const v of byName.values()) {
			if (this.documented) {
				v.documented = this.documented.has(v.name);
			}
			// 1. passed straight into a client on the same line/statement: S3Client({ region: process.env.REGION })
			for (const r of v.reads) {
				const hit = this.files.get(r.file)?.calls.find(c => !GENERIC_CATEGORIES.has(c.category)
					&& r.item.line >= c.line && r.item.line <= c.end_line);
				if (hit) {
					v.service = hit.service;
					v.reason = `passed to the ${hit.service} client in ${r.file}:${r.item.line}`;
					break;
				}
			}
			if (v.service) {
				continue;
			}
			// 2. named after the service, as a whole word: STRIPE_SECRET_KEY, AWS_REGION, MONGODB_URI (MONGO_URL too).
			// On a tie, the service whose name matches most completely wins: OPENAI_API_KEY -> OpenAI, not Azure OpenAI.
			const tokens = v.name.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
			const matches = (w: string) => tokens.some(t => t === w || (w.length >= 4 && t.startsWith(w)) || (t.length >= 5 && w.startsWith(t)));
			let best: { name: string; score: number } | undefined;
			for (const s of services) {
				const ws = serviceWords(s.name);
				const hit = ws.filter(matches).length;
				const score = hit / Math.max(ws.length, 1);
				// a package found by dependency scan has no curated name: every word of it must match
				// (DAYTONA_API_KEY -> daytona), or "agent" from agent_framework_openai would claim AGENTIC_*
				if (s.category === UNLISTED && score < 1) {
					continue;
				}
				if (hit && (!best || score > best.score)) {
					best = { name: s.name, score };
				}
			}
			if (best) {
				v.service = best.name;
				v.reason = `named after ${best.name}`;
			}
		}
		return [...byName.values()].sort((a, b) => Number(b.required) - Number(a.required) || a.name.localeCompare(b.name));
	}
}

/** Distinctive words of a service name: "AWS S3" -> ["aws", "s3"], "Google Gemini / Vertex AI" -> ["gemini", "vertex"]. */
export function serviceWords(service: string): string[] {
	const stop = new Set(['google', 'cloud', 'api', 'apis', 'the', 'and', 'sdk', 'server', 'remote', 'tools', 'service',
		'sign', 'graph', 'conversions', 'meta', 'database', 'storage', 'search', 'blob', 'http', 'network', 'orm', 'sql', 'task', 'queue', 'exporter']);
	// short words only when they are real acronyms (aws, s3, sqs, ses); no "in", "or", "ai"
	const acronyms = new Set(['aws', 's3', 'sqs', 'sns', 'ses', 'gcs', 'mcp', 'kms']);
	return service.toLowerCase().split(/[^a-z0-9]+/).filter(w => !stop.has(w) && (w.length >= 4 || acronyms.has(w)));
}
