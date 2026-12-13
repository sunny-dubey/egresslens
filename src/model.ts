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
}

export interface FileResult {
	path: string;
	lang: string;
	calls: CallSite[];
	env: EnvRead[];
}

export const UNKNOWN = 'HTTP / network (destination not in code)';
const GENERIC_CATEGORIES = new Set(['HTTP API', 'internal service', 'network client']);

export interface Located<T> { file: string; item: T }

export interface ServiceGroup {
	name: string;
	category: string;
	about: string;
	sites: Located<CallSite>[];
	files: string[];
	/** a named service (Stripe, AWS S3) rather than a bare host or unknown destination */
	known: boolean;
}

export interface EnvVar {
	name: string;
	reads: Located<EnvRead>[];
	/** service this variable most likely configures, and why */
	service?: string;
	reason?: string;
}

export class Model {
	private files = new Map<string, FileResult>();
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChange = this.changed.event;
	stats: { files: number; parsed: number; ms: number } | undefined;
	scanning = false;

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
					g = { name: c.service, category: c.category, about: c.about, sites: [], files: [], known: !GENERIC_CATEGORIES.has(c.category) };
					byName.set(c.service, g);
				}
				g.sites.push({ file: f.path, item: c });
			}
		}
		for (const g of byName.values()) {
			g.files = [...new Set(g.sites.map(s => s.file))].sort();
			g.sites.sort((a, b) => a.file.localeCompare(b.file) || a.item.line - b.item.line);
		}
		// named services first (most used first), then raw hosts, internal services, and unknown destinations last
		const rank = (g: ServiceGroup) => g.name === UNKNOWN ? 3 : g.category === 'internal service' ? 2 : g.known ? 0 : 1;
		return [...byName.values()].sort((a, b) => rank(a) - rank(b) || b.sites.length - a.sites.length || a.name.localeCompare(b.name));
	}

	envVars(): EnvVar[] {
		const byName = new Map<string, EnvVar>();
		for (const f of this.files.values()) {
			for (const e of f.env) {
				let v = byName.get(e.name);
				if (!v) {
					v = { name: e.name, reads: [] };
					byName.set(e.name, v);
				}
				v.reads.push({ file: f.path, item: e });
			}
		}
		const services = this.services().filter(s => s.known);
		for (const v of byName.values()) {
			const name = v.name.toLowerCase();
			// 1. the variable is named after the service: STRIPE_SECRET_KEY, AWS_REGION, OPENAI_API_KEY
			const byWord = services.find(s => serviceWords(s.name).some(w => name.includes(w)));
			if (byWord) {
				v.service = byWord.name;
				v.reason = 'named after it';
				continue;
			}
			// 2. it's read in the same function that talks to exactly one service
			const near = new Set<string>();
			for (const r of v.reads) {
				const f = this.files.get(r.file);
				for (const c of f?.calls ?? []) {
					if (c.function === r.item.function && !GENERIC_CATEGORIES.has(c.category)) {
						near.add(c.service);
					}
				}
			}
			if (near.size === 1) {
				v.service = [...near][0];
				v.reason = 'read where it is called';
			}
		}
		return [...byName.values()].sort((a, b) => a.name.localeCompare(b.name));
	}
}

/** Distinctive words of a service name: "AWS S3" -> ["aws", "s3"], "Google Gemini / Vertex AI" -> ["gemini", "vertex"]. */
export function serviceWords(service: string): string[] {
	const stop = new Set(['google', 'cloud', 'api', 'apis', 'the', 'and', 'or', 'sdk', 'server', 'remote', 'tools', 'service', 'ai']);
	return service.toLowerCase().split(/[^a-z0-9]+/).filter(w => w.length >= 2 && !stop.has(w));
}
