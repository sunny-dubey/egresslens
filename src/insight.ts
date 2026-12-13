// Facts for deciding about a project's services: what each one is used for, how deep it goes, and where two seem to overlap.
// Everything here comes from the scan (the code and the packages' own metadata); nothing comes from a list of services.
import { CallSite, HTTP, INTERNAL, Located, Model, PACKAGE, PackageInfo, ServiceGroup } from './model';

export interface Operation {
	/** the API as the project calls it: "Customer.create", "AsyncClient.post", "httpx.post" */
	name: string;
	calls: number;
	files: number;
}

export interface Usage {
	/** what the code does with it, most used first (client setup excluded) */
	operations: Operation[];
	/** where it's created: "AsyncOpenAI", "MongoClient" */
	clients: Operation[];
	files: string[];
	functions: number;
	/** parts of the project that use it: "services/creative_chat", "integrations" */
	areas: { name: string; calls: number }[];
	/** how much changes if it's replaced */
	reach: 'one place' | 'contained' | 'spread';
	reachText: string;
}

export interface Overlap {
	members: string[];
	kind: 'same destination' | 'built on' | 'look alike' | 'same topic';
	reason: string;
}

// leading folders that hold a whole project rather than one part of it
const CONTAINERS = new Set(['app', 'apps', 'src', 'lib', 'libs', 'internal', 'pkg', 'packages', 'server', 'backend', 'source', 'python', 'go']);

/** The part of the project a file belongs to: app/services/creative_chat/x.py -> services/creative_chat */
export function areaOf(file: string): string {
	const dirs = file.split('/').slice(0, -1);
	while (dirs.length > 1 && CONTAINERS.has(dirs[0])) {
		dirs.shift();
	}
	if (!dirs.length) {
		return '(project root)';
	}
	return dirs.slice(0, 2).join('/');
}

/**
 * The API as the project calls it, without the import path: "openai.AsyncOpenAI.responses.create" -> "AsyncOpenAI.responses.create",
 * "motor.motor_asyncio.AsyncIOMotorClient.find_one" -> "AsyncIOMotorClient.find_one". A module-level function keeps its module: "httpx.post".
 */
export function operationOf(symbol: string): string {
	const segs = symbol.split('.').filter(s => !/^__\w+__$/.test(s));
	const cls = segs.findIndex((s, i) => i > 0 && /^[A-Z]/.test(s));
	if (cls > 0) {
		// a constructor function's result is the client: meilisearch.New(...).CreateIndex -> CreateIndex
		const rest = segs.slice(cls);
		return rest.length > 1 && /^New([A-Z]|$)/.test(rest[0]) ? rest.slice(1).join('.') : rest.join('.');
	}
	// a Go import path: github.com/stripe/stripe-go/v76/customer.New -> customer.New
	const last = segs.length > 1 ? segs.slice(-2).join('.') : segs.join('.');
	return last.includes('/') ? last.slice(last.lastIndexOf('/') + 1) : last;
}

export function usage(g: ServiceGroup): Usage {
	const count = (sites: Located<CallSite>[]) => {
		const m = new Map<string, { calls: number; files: Set<string> }>();
		for (const s of sites) {
			const op = operationOf(s.item.symbol);
			const e = m.get(op) ?? { calls: 0, files: new Set<string>() };
			e.calls++;
			e.files.add(s.file);
			m.set(op, e);
		}
		return [...m.entries()].map(([name, e]) => ({ name, calls: e.calls, files: e.files.size }))
			.sort((a, b) => b.calls - a.calls || a.name.localeCompare(b.name));
	};
	const calls = g.sites.filter(s => s.item.kind === 'call');
	const areas = new Map<string, number>();
	for (const s of g.sites) {
		const a = areaOf(s.file);
		areas.set(a, (areas.get(a) ?? 0) + 1);
	}
	const files = g.files;
	const functions = new Set(g.sites.map(s => `${s.file}#${s.item.function}`)).size;
	let reach: Usage['reach'];
	let reachText: string;
	if (files.length === 1) {
		reach = 'one place';
		reachText = `Everything goes through ${files[0]}. Replacing it means changing that one file.`;
	} else if (areas.size === 1 || files.length <= 3) {
		reach = 'contained';
		reachText = `Used in ${files.length} files${areas.size === 1 ? `, all in ${[...areas.keys()][0]}` : ''}. Replacing it is a local change.`;
	} else {
		reach = 'spread';
		reachText = `Used in ${files.length} files across ${areas.size} parts of the project. Replacing it touches all of them; `
			+ 'a wrapper in one place would make that easier.';
	}
	return {
		operations: count(calls),
		clients: count(g.sites.filter(s => s.item.kind === 'client setup')),
		files, functions,
		areas: [...areas.entries()].map(([name, calls]) => ({ name, calls })).sort((a, b) => b.calls - a.calls || a.name.localeCompare(b.name)),
		reach, reachText,
	};
}

/** pydantic_core and Pydantic-Core are one distribution */
function norm(name: string, ecosystem: string): string {
	return ecosystem === 'pypi' ? name.toLowerCase().replace(/[_.]/g, '-') : name;
}

// addresses every cloud SDK knows about; sharing one says nothing about two packages
const NOISE_HOSTS = /^(169\.254\.|metadata\.|localhost|127\.)/;

/** words of a description that say what it does, without the package's own name */
function describeWords(p: PackageInfo): Set<string> {
	const own = new Set(p.name.toLowerCase().split(/[^a-z0-9]+/));
	const stop = new Set(['the', 'a', 'an', 'for', 'and', 'of', 'to', 'in', 'with', 'python', 'go', 'node', 'library', 'client', 'sdk', 'official', 'package']);
	return new Set(p.summary.toLowerCase().split(/[^a-z0-9]+/).filter(w => w.length > 1 && !own.has(w) && !stop.has(w)));
}

function jaccard<T>(a: Set<T>, b: Set<T>): { score: number; shared: T[] } {
	const shared = [...a].filter(x => b.has(x));
	const union = new Set([...a, ...b]).size;
	return { score: union ? shared.length / union : 0, shared };
}

/**
 * Pairs of things the project talks to that seem to do one job, each with the evidence:
 * the same host reached two ways, a package built on another that's also used directly, look-alike packages, shared topics.
 */
export function overlaps(model: Model): Overlap[] {
	const groups = model.services().filter(g => g.named && g.sites.length);
	const used = new Set(groups.filter(g => g.category === PACKAGE).map(g => g.name));
	for (const g of groups) {
		g.packages.forEach(p => model.package(p) && used.add(p));
	}
	const pkgs = model.packages.filter(p => used.has(p.name));
	const out: Overlap[] = [];
	const seen = new Set<string>();
	const add = (a: string, b: string, kind: Overlap['kind'], reason: string) => {
		const key = [a, b].sort().join('|');
		if (a === b || seen.has(key)) {
			return;
		}
		seen.add(key);
		out.push({ members: [a, b], kind, reason });
	};

	// 1. one destination reached two ways: raw HTTP to generativelanguage.googleapis.com, and the google-genai package that talks to it
	for (const g of groups.filter(g => g.category === HTTP || g.category === INTERNAL)) {
		if (NOISE_HOSTS.test(g.name)) {
			continue;
		}
		for (const p of pkgs) {
			if (p.hosts.includes(g.name) && !g.packages.includes(p.name)) {
				const real = g.packages.filter(x => model.package(x));
				const builtin = g.packages.length > real.length ? ['the built-in HTTP client'] : [];
				const through = g.packages.length ? ` through ${[...real, ...builtin].join(' and ')}` : '';
				add(p.name, g.name, 'same destination',
					`The code calls ${g.name} directly${through}, and also uses ${p.name}, whose own code talks to ${g.name}. One way would do.`);
			}
		}
	}

	// a dependency many of the project's packages share is plumbing (httpx, requests), not a choice the project made
	const dependents = new Map<string, number>();
	for (const p of pkgs) {
		for (const r of new Set(p.requires ?? [])) {
			dependents.set(r, (dependents.get(r) ?? 0) + 1);
		}
	}
	// and a package the code itself uses to call URLs is a general client (httpx, axios, net/http wrappers)
	const transports = new Set(model.services().filter(g => g.category !== PACKAGE).flatMap(g => g.packages));
	const plumbing = (p: PackageInfo) => transports.has(p.name) || (dependents.get(norm(p.name, p.ecosystem)) ?? 0) >= 2
		|| (p.keywords ?? []).some(k => k.includes('www/http'));

	// 2. built on: motor is built on pymongo, and the project uses both
	for (const a of pkgs) {
		for (const b of pkgs) {
			if (a !== b && !plumbing(b) && (a.requires ?? []).includes(norm(b.name, b.ecosystem))) {
				add(a.name, b.name, 'built on', `${a.name} is built on ${b.name}, and the project uses both directly. `
					+ `Two ways to do one job: worth checking whether both are needed.`);
			}
		}
	}

	// 3. look-alikes: SDKs made the same way for similar APIs (same dependencies, same description apart from the name)
	for (let i = 0; i < pkgs.length; i++) {
		for (let j = i + 1; j < pkgs.length; j++) {
			const [a, b] = [pkgs[i], pkgs[j]];
			if (a.ecosystem !== b.ecosystem || plumbing(a) || plumbing(b)) {
				continue;
			}
			const deps = jaccard(new Set(a.requires ?? []), new Set(b.requires ?? []));
			const desc = jaccard(describeWords(a), describeWords(b));
			if ((deps.score >= 0.6 && deps.shared.length >= 4) || (desc.score >= 0.7 && desc.shared.length >= 3)) {
				const why = deps.score >= 0.6 ? `${deps.shared.length} of their dependencies are the same` : 'their descriptions are the same apart from the name';
				add(a.name, b.name, 'look alike', `${a.name} and ${b.name} are built the same way (${why}), which usually means SDKs for similar APIs. `
					+ 'Check whether the project needs both providers.');
			}
			// 4. same topic: motor and pymongo both say mongodb, bson, gridfs
			const generic = new Set(['api', 'sdk', 'client', 'python', 'library', 'async', 'asyncio', 'http', 'web', 'json', 'cloud', 'development']);
			const kw = (p: PackageInfo) => new Set((p.keywords ?? []).filter(k => !generic.has(k) && !p.name.toLowerCase().includes(k)));
			const topic = jaccard(kw(a), kw(b));
			if (topic.shared.length >= 2) {
				add(a.name, b.name, 'same topic', `Both describe themselves as ${topic.shared.slice(0, 4).join(', ')}.`);
			}
		}
	}
	return out;
}

/** Everything needed to discuss the stack, as data: used by the brief and by the advisor. */
export interface Stack {
	project: string;
	services: {
		name: string; kind: string; about: string; version?: string; ecosystem?: string; homepage?: string; hosts: string[];
		through: string[]; calls: number; files: number; reach: string; operations: string[]; areas: string[]; keys: string[];
	}[];
	overlaps: Overlap[];
	unchecked: string[];
}

export function stack(model: Model, project: string): Stack {
	const env = model.envVars();
	const services = model.services().filter(g => g.sites.length).map(g => {
		const u = usage(g);
		const pkg = g.category === PACKAGE ? model.package(g.name) : undefined;
		return {
			name: g.name, kind: g.category, about: pkg?.summary || g.about, version: pkg?.version, ecosystem: pkg?.ecosystem,
			homepage: pkg?.homepage || g.homepage, hosts: g.hosts.slice(0, 5), through: g.packages.filter(p => p !== g.name),
			calls: g.calls, files: g.files.length, reach: u.reach,
			operations: u.operations.slice(0, 12).map(o => `${o.name} ×${o.calls}`),
			areas: u.areas.slice(0, 6).map(a => a.name),
			keys: env.filter(v => v.service === g.name).map(v => v.name),
		};
	});
	return { project, services, overlaps: overlaps(model), unchecked: model.unchecked.map(u => u.name) };
}

function mdEscape(s: string): string {
	return s.replace(/\|/g, '\\|').replace(/\n/g, ' ');
}

/** A Markdown brief of the stack for a design doc, a review, or a conversation about alternatives. */
export function brief(model: Model, project: string, advice?: Advice): string {
	const s = stack(model, project);
	const named = s.services.filter(x => x.kind === PACKAGE || x.kind === HTTP || x.kind === INTERNAL);
	const rest = s.services.filter(x => !named.includes(x));
	const lines: string[] = [`# What ${project} talks to`, ''];
	lines.push(`${named.length} services and packages that talk to the network${rest.length ? `, plus ${rest.length} address${rest.length === 1 ? '' : 'es'} from configuration or decided at runtime` : ''}. `
		+ 'Found by EgressLens from the code and the installed packages\' source.', '');
	lines.push('| Service | Kind | What it is | Used for | Calls | Files | Reach |', '|---|---|---|---|---|---|---|');
	for (const x of s.services) {
		const ver = x.version ? ` ${x.version}` : '';
		lines.push(`| **${mdEscape(x.name)}**${ver} | ${x.kind} | ${mdEscape(x.about)} | ${mdEscape(x.operations.slice(0, 4).join(', '))} | ${x.calls} | ${x.files} | ${x.reach} |`);
	}
	lines.push('');
	if (s.overlaps.length) {
		lines.push('## Possible overlaps', '');
		for (const o of s.overlaps) {
			lines.push(`- **${o.members.join(' + ')}** (${o.kind}): ${o.reason}`);
		}
		lines.push('');
	}
	lines.push('## Each service', '');
	for (const x of named) {
		lines.push(`### ${x.name}`, '');
		lines.push(`${x.about}${x.homepage ? ` (${x.homepage})` : ''}`, '');
		if (x.through.length) {
			lines.push(`- Reached through: ${x.through.join(', ')}`);
		}
		if (x.hosts.length) {
			lines.push(`- Connects to: ${x.hosts.join(', ')}`);
		}
		lines.push(`- Used for: ${x.operations.join(', ') || 'only set up'}`);
		lines.push(`- Where: ${x.areas.join(', ')} (${x.files} file${x.files === 1 ? '' : 's'}, ${x.reach})`);
		if (x.keys.length) {
			lines.push(`- Keys: ${x.keys.join(', ')}`);
		}
		const a = advice?.services.find(v => v.name === x.name);
		if (a) {
			lines.push(`- Role (advisor): ${a.role}`);
			for (const alt of a.alternatives) {
				lines.push(`  - Alternative (advisor): **${alt.name}**: ${alt.why}${alt.tradeoff ? ` Trade-off: ${alt.tradeoff}` : ''}`);
			}
		}
		lines.push('');
	}
	if (s.unchecked.length) {
		lines.push('## Not checked', '', `Imported but not installed, so not checked: ${s.unchecked.join(', ')}.`, '');
	}
	if (advice) {
		lines.push(`## Advisor notes (${advice.model}, ${advice.at.slice(0, 10)})`, '', advice.summary, '');
		for (const n of advice.notes) {
			lines.push(`- ${n}`);
		}
		lines.push('', '_Suggestions from a language model, not from the code. Check them before acting._', '');
	}
	return lines.join('\n');
}

/** What the advisor said about the stack. */
export interface Advice {
	model: string;
	endpoint: string;
	at: string;
	/** fingerprint of the stack it was asked about, to tell when it's out of date */
	stack: string;
	summary: string;
	services: { name: string; role: string; alternatives: { name: string; why: string; tradeoff?: string }[] }[];
	notes: string[];
}
