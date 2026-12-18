// What the core found, organised the way a newcomer asks about it: by what the code talks to.
import * as vscode from 'vscode';

/** How a destination is named. The core names each call by the most specific thing the code shows. */
export const PACKAGE = 'package';
export const HTTP = 'HTTP API';
export const INTERNAL = 'internal service';
export const CONFIG = 'address from config';
export const RUNTIME = 'address decided at runtime';

/** Order the categories are shown in: named destinations first, unnamed ones last. */
export const CATEGORY_ORDER = [PACKAGE, HTTP, INTERNAL, CONFIG, RUNTIME];

export const CATEGORY_TEXT: Record<string, string> = {
	[PACKAGE]: 'A library that talks to the network. EgressLens read its source to know.',
	[HTTP]: 'A web address written in the code.',
	[INTERNAL]: 'A host inside your own network (Kubernetes service, .internal, .local).',
	[CONFIG]: 'The address comes from configuration: an environment variable or a setting.',
	[RUNTIME]: 'A built-in network call whose address is only known when the code runs, grouped by the type or file it\'s in.',
};

export interface CallSite {
	line: number;
	col: number;
	end_line: number;
	end_col: number;
	function: string;
	symbol: string;
	/** the package (or built-in module) the call goes through */
	package: string;
	/** a package name, a host, a configuration name, or `${RUNTIME} in <type or file>` */
	service: string;
	category: string;
	about: string;
	homepage?: string;
	/** hosts the package's own code connects to (api.stripe.com) */
	hosts?: string[];
	/** how it was recognised: package, URL argument, request object, URL in function, configuration, built-in network call */
	via: string;
	/** call: talks to it; client setup: creates the client */
	kind: 'call' | 'client setup';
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

export interface PackageInfo {
	name: string;
	ecosystem: string;
	version: string;
	summary: string;
	homepage: string;
	hosts: string[];
	/** what it uses to reach the network: built-in modules or other packages */
	via: string[];
	calls: number;
	/** direct dependencies, normalised names */
	requires?: string[];
	/** keywords and topic classifiers from its metadata */
	keywords?: string[];
}

export interface DepsMessage {
	packages: PackageInfo[];
	/** packages downloaded to check them (only with fetching turned on) */
	fetched: string[];
	/** dependency files at the project root: package.json, requirements.txt, go.mod… */
	manifests: string[];
	/** imported third-party packages whose source wasn't available, so they couldn't be checked */
	unchecked: Unchecked[];
	/** site-packages folders Python packages were read from (empty: no Python environment found) */
	python_site?: string[];
	/** a first look from the installed packages only: the unchecked ones are being downloaded, and another deps message follows */
	downloading?: boolean;
	/** the scan downloaded the source of packages that weren't installed */
	fetch?: boolean;
	/** some packages weren't downloaded because of the per-scan limit: the most-used ones were */
	fetch_limited?: boolean;
}

/** An imported package that couldn't be checked; ecosystem is pypi, npm or go. */
export interface Unchecked { name: string; calls: number; ecosystem?: string }

/** The Python environment as the overview describes it. */
export interface PythonEnvInfo {
	/** where the folder EgressLens was given came from; undefined when it only looked inside the project */
	source?: 'setting' | 'python extension';
	/** "Python 3.12.1, Venv .venv", from the Python extension */
	label?: string;
	/** the Python extension is installed, so its environment picker can be offered */
	canSelect: boolean;
}

export interface Located<T> { file: string; item: T }

export interface ServiceGroup {
	name: string;
	category: string;
	about: string;
	homepage?: string;
	hosts: string[];
	/** packages the calls go through */
	packages: string[];
	sites: Located<CallSite>[];
	files: string[];
	/** lines that actually talk to it (not client setup) */
	calls: number;
	/** has a real name (a package or a host), as opposed to a config name or an unknown address */
	named: boolean;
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
	/** what kind of setting it is, from its name and how it's used */
	kind: EnvKind;
}

/**
 * secret: a credential you have to obtain (STRIPE_SECRET_KEY); address: where something is (MONGODB_URI, API_BASE);
 * flag: switches and tuning (CANVAS_FORCE_EDIT, LOG_LEVEL, MAX_RETRIES); setting: anything else.
 */
export type EnvKind = 'secret' | 'address' | 'flag' | 'setting';

export const ENV_KIND_LABEL: Record<EnvKind, string> = { secret: 'secret', address: 'address', flag: 'switch', setting: 'setting' };

export const ENV_KIND_TITLES: Record<EnvKind, string> = {
	secret: 'Secrets and credentials', address: 'Addresses', flag: 'Switches and tuning', setting: 'Other settings',
};

/** By naming convention, word by word: the same name is always the same kind. */
export function envKind(name: string): EnvKind {
	const words = name.toUpperCase().split(/[^A-Z0-9]+/).filter(Boolean);
	const has = (...ws: string[]) => words.some(w => ws.includes(w));
	if (has('KEY', 'SECRET', 'TOKEN', 'PASSWORD', 'PASSWD', 'PWD', 'CREDENTIAL', 'CREDENTIALS', 'PRIVATE', 'DSN', 'CERT', 'APIKEY', 'SALT', 'SIGNING')
		|| /CONNECTION_?STRING/.test(name.toUpperCase())) {
		return 'secret';
	}
	if (has('URL', 'URI', 'URLS', 'HOST', 'HOSTS', 'HOSTNAME', 'ENDPOINT', 'BASE', 'ADDR', 'ADDRESS', 'PORT', 'DOMAIN', 'BUCKET', 'REGION',
		'DATABASE', 'DB', 'QUEUE', 'TOPIC', 'CONTAINER', 'PROJECT', 'ACCOUNT', 'SERVER', 'BROKER', 'WEBHOOK')) {
		return 'address';
	}
	if (has('ENABLE', 'ENABLED', 'DISABLE', 'DISABLED', 'FORCE', 'DEBUG', 'FLAG', 'MODE', 'VERBOSE', 'LEVEL', 'TIMEOUT', 'LIMIT', 'MAX',
		'MIN', 'TTL', 'INTERVAL', 'COUNT', 'SIZE', 'RETRIES', 'RETRY', 'WORKERS', 'CONCURRENCY', 'THRESHOLD', 'USE', 'SKIP', 'DRY', 'ENV',
		'ENVIRONMENT', 'STAGE', 'RATE', 'SAMPLE', 'PERCENT', 'DELAY', 'BATCH', 'PAGE')) {
		return 'flag';
	}
	return 'setting';
}

/** A setting you must set before running: a secret or an address with no default in the code. */
export function mustSet(v: EnvVar): boolean {
	return v.required && (v.kind === 'secret' || v.kind === 'address');
}

/** Like the core's runtime_name: grouped by the class the call is in, else the file. */
export function runtimeName(path: string, func: string): string {
	const dot = func.indexOf('.');
	const owner = dot > 0 && /^[A-Z]/.test(func) ? func.slice(0, dot) : path.slice(path.lastIndexOf('/') + 1);
	return `${RUNTIME} in ${owner}`;
}

export function isNamed(category: string): boolean {
	return category === PACKAGE || category === HTTP || category === INTERNAL;
}

export class Model {
	private files = new Map<string, FileResult>();
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChange = this.changed.event;
	/** languages: every file of the project by language (typescript includes tsx), most files first */
	stats: { files: number; parsed: number; ms: number; languages?: { name: string; files: number }[] } | undefined;
	scanning = false;
	/** results so far come from the installed packages only; package source is being downloaded to check the rest */
	downloading = false;
	/** names from .env.example-style files; undefined if the project has none */
	documented: Set<string> | undefined;
	packages: PackageInfo[] = [];
	unchecked: Unchecked[] = [];
	manifests: string[] = [];
	pythonSite: string[] = [];
	python: PythonEnvInfo = { canSelect: false };
	fetched: string[] = [];
	/** this scan downloaded missing packages; fetchLimited: it stopped at the per-scan limit */
	fetchOn = false;
	fetchLimited = false;
	/** narrows the services view: matched against names, categories, packages and file paths */
	filter = '';
	private transportCache: Set<string> | undefined;

	setDeps(msg: DepsMessage): void {
		this.transportCache = undefined;
		this.downloading = msg.downloading === true;
		this.packages = msg.packages ?? [];
		this.unchecked = msg.unchecked ?? [];
		this.pythonSite = msg.python_site ?? [];
		this.manifests = msg.manifests ?? [];
		this.fetched = msg.fetched ?? [];
		this.fetchOn = msg.fetch === true;
		this.fetchLimited = msg.fetch_limited === true;
	}

	clear(): void {
		this.transportCache = undefined;
		this.downloading = false;
		this.files.clear();
		this.changed.fire();
	}

	/** A file's findings, replacing earlier ones; a result with nothing in it means the file has nothing now. */
	set(result: FileResult): void {
		this.transportCache = undefined;
		if (!result.calls.length && !result.env.length) {
			this.files.delete(result.path);
		} else {
			this.files.set(result.path, result);
		}
	}

	remove(path: string): void {
		this.transportCache = undefined;
		this.files.delete(path);
	}

	notify(): void {
		this.changed.fire();
	}

	file(path: string): FileResult | undefined {
		return this.files.get(path);
	}

	allFiles(): FileResult[] {
		return [...this.files.values()];
	}

	/** The project has Python code or Python dependency files, so which Python environment is used matters. */
	usesPython(): boolean {
		return this.manifests.some(m => ['requirements.txt', 'pyproject.toml', 'Pipfile', 'poetry.lock', 'uv.lock'].includes(m))
			|| this.unchecked.some(u => u.ecosystem === 'pypi') || this.packages.some(p => p.ecosystem === 'pypi')
			|| this.allFiles().some(f => f.lang === 'python');
	}

	package(name: string): PackageInfo | undefined {
		return this.packages.find(p => p.name === name);
	}

	/**
	 * Packages the code uses to call web addresses of its own (httpx, axios): general clients, not destinations.
	 * Their calls with no address in sight are runtime addresses reached through them, not "calls to httpx".
	 */
	transports(): Set<string> {
		if (this.transportCache) {
			return this.transportCache;
		}
		// a client pointed at one configured vendor address (AnthropicFoundry(base_url=…)) is still that vendor's SDK:
		// a transport reaches at least two different addresses
		const reached = new Map<string, Set<string>>();
		for (const f of this.files.values()) {
			for (const c of f.calls) {
				if (c.category !== PACKAGE && c.category !== RUNTIME && c.package && this.packages.some(p => p.name === c.package)) {
					reached.set(c.package, (reached.get(c.package) ?? new Set<string>()).add(c.service));
				}
			}
		}
		const out = new Set([...reached.entries()].filter(([, s]) => s.size >= 2).map(([p]) => p));
		this.transportCache = out;
		return out;
	}

	/** A file's calls as the views show them: calls through a transport with no address are runtime addresses. */
	callsIn(path: string): CallSite[] {
		const f = this.files.get(path);
		if (!f) {
			return [];
		}
		const transports = this.transports();
		return f.calls.map(c => c.category === PACKAGE && c.service === c.package && transports.has(c.package)
			? { ...c, category: RUNTIME, service: runtimeName(f.path, c.function), about: `A call through ${c.package} whose address is built at runtime.` }
			: c);
	}

	services(includeSetup = true, filter = ''): ServiceGroup[] {
		const byName = new Map<string, ServiceGroup>();
		for (const f of this.files.values()) {
			for (const c of this.callsIn(f.path)) {
				if (!includeSetup && c.kind !== 'call') {
					continue;
				}
				let g = byName.get(c.service);
				if (!g) {
					g = {
						name: c.service, category: c.category, about: c.about, homepage: c.homepage || undefined, hosts: [], packages: [],
						sites: [], files: [], calls: 0, named: isNamed(c.category),
					};
					byName.set(c.service, g);
				}
				g.sites.push({ file: f.path, item: c });
				if (c.kind === 'call') {
					g.calls++;
				}
				for (const h of c.hosts ?? []) {
					if (!g.hosts.includes(h)) {
						g.hosts.push(h);
					}
				}
				if (c.package && !g.packages.includes(c.package)) {
					g.packages.push(c.package);
				}
			}
		}
		for (const g of byName.values()) {
			g.files = [...new Set(g.sites.map(s => s.file))].sort();
			g.sites.sort((a, b) => a.file.localeCompare(b.file) || a.item.line - b.item.line);
		}
		let groups = [...byName.values()];
		const q = filter.trim().toLowerCase();
		if (q) {
			groups = groups.filter(g => g.name.toLowerCase().includes(q) || g.category.toLowerCase().includes(q)
				|| g.packages.some(p => p.toLowerCase().includes(q)) || g.files.some(f => f.toLowerCase().includes(q)));
		}
		// named destinations first; within a kind, the ones the code actually calls, most used first
		const rank = (g: ServiceGroup) => {
			const i = CATEGORY_ORDER.indexOf(g.category);
			return i < 0 ? CATEGORY_ORDER.length : i <= 1 ? 0 : i;
		};
		return groups.sort((a, b) => rank(a) - rank(b) || Number(b.calls > 0) - Number(a.calls > 0)
			|| b.calls - a.calls || b.sites.length - a.sites.length || a.name.localeCompare(b.name));
	}

	envVars(): EnvVar[] {
		const byName = new Map<string, EnvVar>();
		for (const f of this.files.values()) {
			for (const e of f.env) {
				let v = byName.get(e.name);
				if (!v) {
					v = { name: e.name, reads: [], required: false, kind: envKind(e.name) };
					byName.set(e.name, v);
				}
				v.reads.push({ file: f.path, item: e });
				v.required ||= !e.default;
			}
		}
		const services = this.services().filter(s => s.named);
		for (const v of byName.values()) {
			if (this.documented) {
				v.documented = this.documented.has(v.name);
			}
			// 1. passed straight into a client on the same statement: S3Client({ region: process.env.REGION })
			for (const r of v.reads) {
				const hit = this.files.get(r.file)?.calls.find(c => isNamed(c.category) && r.item.line >= c.line && r.item.line <= c.end_line);
				if (hit) {
					v.service = hit.service;
					v.reason = `passed to ${hit.service} in ${r.file}:${r.item.line}`;
					break;
				}
			}
			if (v.service) {
				continue;
			}
			// 2. named after it, as whole words: STRIPE_SECRET_KEY -> stripe, RESEND_API_KEY -> api.resend.com.
			// At least half of the distinctive words of the name must match, and the variable's leading word must be one of
			// them: by convention it names the vendor (AZURE_STORAGE_CONNECTION_STRING is Azure's, not google-cloud-storage's).
			const tokens = v.name.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
			const lead = tokens.find(t => !['app', 'my', 'the', 'default', 'prod', 'dev', 'test', 'local', 'next', 'public', 'vite', 'react'].includes(t)) ?? '';
			// a word in the variable may extend the service's (STRIPES_ -> stripe), never the reverse (GOOGLE_ is not googleapis)
			const matches = (w: string) => tokens.some(t => t === w || (w.length >= 5 && t.startsWith(w)));
			// on a tie, the package beats a host of the same name: OPENAI_API_KEY is for openai, not api.openai.com
			let best: { name: string; score: number; pkg: boolean } | undefined;
			for (const s of services) {
				const ws = serviceWords(s.name);
				if (!ws.length) {
					continue;
				}
				const hit = ws.filter(matches).length;
				const score = hit / ws.length;
				const leads = ws.some(w => w === lead || (w.length >= 5 && lead.startsWith(w)));
				if (!leads) {
					continue;
				}
				const pkg = s.category === PACKAGE;
				if (hit && score >= 0.5 && (!best || score > best.score || (score === best.score && pkg && !best.pkg))) {
					best = { name: s.name, score, pkg };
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

/**
 * Distinctive words of a package or host name: "@aws-sdk/client-s3" -> ["aws", "s3"], "api.resend.com" -> ["resend"],
 * "google-genai" -> ["genai"]. Generic words (api, client, sdk, cloud, com) say nothing about which service it is.
 */
export function serviceWords(service: string): string[] {
	const stop = new Set(['google', 'cloud', 'api', 'apis', 'the', 'and', 'sdk', 'client', 'clients', 'server', 'service', 'services',
		'python', 'node', 'nodejs', 'golang', 'lib', 'core', 'official', 'async', 'http', 'https', 'rest', 'www', 'com', 'org', 'net',
		'io', 'dev', 'app', 'admin', 'go', 'js', 'py', 'ts', 'v1', 'v2', 'v3', 'framework', 'agent', 'agents', 'lab', 'labs']);
	// short words only when they are real acronyms (aws, s3, sqs, ses); no "in", "or", "ai"
	const acronyms = new Set(['aws', 's3', 'sqs', 'sns', 'ses', 'gcs', 'mcp', 'kms', 'fal', 'jwt']);
	return [...new Set(service.toLowerCase().split(/[^a-z0-9]+/).filter(w => !stop.has(w) && (w.length >= 4 || acronyms.has(w))))];
}
