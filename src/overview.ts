// The overview page: everything a newcomer asks first, on one screen, and a page per service.
import * as path from 'path';
import * as vscode from 'vscode';
import { areDepsInstalled } from './actions';
import { banner, LanguageShare, languageColor, languageLine } from './banner';
import { environmentFolder } from './pyenv';
import { areaLinks, clusters, Overlap, overlaps, usage } from './insight';
import { CATEGORY_ORDER, CATEGORY_TEXT, CONFIG, ENV_KIND_LABEL, EnvVar, mustSet, HTTP, INTERNAL, Model, PACKAGE, RUNTIME, ServiceGroup } from './model';
import { CATEGORY_TITLES, VIA_TEXT } from './views';

// colour classes, not inline style attributes: the page's Content Security Policy blocks those
const COLORS: Record<string, string> = { [PACKAGE]: 'c-pkg', [HTTP]: 'c-http', [INTERNAL]: 'c-int', [CONFIG]: 'c-cfg', [RUNTIME]: 'c-rt' };

const esc = (s: string) => s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', '\'': '&#39;' }[c]!));
const plural = (n: number, w: string, many = `${w}s`) => `${n} ${n === 1 ? w : many}`;

/** one Cytoscape element: a node (with its computed position) or an edge */
interface El { data: Record<string, string | number | boolean>; position?: { x: number; y: number } }

export class Overview {
	private static current: Overview | undefined;
	private service: string | undefined;
	private pending = false;

	/** set once at activation: where the bundled map library lives */
	static extensionUri: vscode.Uri | undefined;

	static show(model: Model, root: string, project: string, service?: string): void {
		if (Overview.current) {
			Overview.current.service = service;
			Overview.current.render();
			Overview.current.panel.reveal(vscode.ViewColumn.Active);
			return;
		}
		const panel = vscode.window.createWebviewPanel('egresslens.overview', 'EgressLens', vscode.ViewColumn.Active,
			{ enableScripts: true, retainContextWhenHidden: false,
				localResourceRoots: Overview.extensionUri ? ['vendor'].map(d => vscode.Uri.joinPath(Overview.extensionUri!, 'media', d)) : [] });
		Overview.current = new Overview(panel, model, root, project, service);
	}

	private constructor(private readonly panel: vscode.WebviewPanel, private readonly model: Model, private readonly root: string,
		private readonly project: string, service?: string) {
		this.service = service;
		const sub = model.onDidChange(() => {
			if (!this.pending) {
				this.pending = true;
				setTimeout(() => { this.pending = false; this.render(); }, 300);
			}
		});
		panel.onDidDispose(() => { sub.dispose(); Overview.current = undefined; });
		panel.webview.onDidReceiveMessage((m: { cmd: string; file?: string; line?: number; name?: string }) => {
			if (m.cmd === 'open' && m.file) {
				const line = Math.max((m.line ?? 1) - 1, 0);
				vscode.window.showTextDocument(vscode.Uri.file(path.join(this.root, m.file)),
					{ selection: new vscode.Range(line, 0, line, 0), viewColumn: vscode.ViewColumn.Beside });
			} else if (m.cmd === 'service') {
				this.service = m.name;
				this.render();
			} else if (m.cmd === 'home') {
				this.service = undefined;
				this.render();
			} else if (m.cmd === 'install') {
				vscode.commands.executeCommand('egresslens.installDependencies');
			} else if (m.cmd === 'fetch') {
				vscode.commands.executeCommand('egresslens.fetchPackages');
			} else if (m.cmd === 'pickEnv') {
				vscode.commands.executeCommand('python.setInterpreter');
			} else if (m.cmd === 'notes') {
				vscode.commands.executeCommand('egresslens.copyNotes');
			} else if (m.cmd === 'brief') {
				vscode.commands.executeCommand('egresslens.exportBrief');
			} else if (m.cmd === 'scan') {
				vscode.commands.executeCommand('egresslens.scan');
			} else if (m.cmd === 'link' && m.name && /^https?:\/\//.test(m.name)) {
				vscode.env.openExternal(vscode.Uri.parse(m.name));
			}
		});
		this.render();
	}

	private render(): void {
		const groups = this.model.services();
		const g = this.service ? groups.find(x => x.name === this.service) : undefined;
		this.panel.title = g ? `EgressLens: ${g.name}` : `EgressLens: ${this.project}`;
		const nonce = [...Array(24)].map(() => Math.floor(Math.random() * 36).toString(36)).join('');
		const web = this.panel.webview;
		const body = g ? this.servicePage(g) : this.home(groups);
		// the map library is bundled with the extension (media/vendor), never fetched
		const lib = Overview.extensionUri && !g ? web.asWebviewUri(vscode.Uri.joinPath(Overview.extensionUri, 'media', 'vendor', 'cytoscape.min.js')) : undefined;
		web.html = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${web.cspSource} data:; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}' ${web.cspSource};">
<meta name="viewport" content="width=device-width, initial-scale=1"><style nonce="${nonce}">${CSS}</style></head>
<body>${body}${lib ? `<script nonce="${nonce}" src="${lib.toString()}"></script>` : ''}<script nonce="${nonce}">${SCRIPT}</script></body></html>`;
	}

	// ------------------------------------------------------------------ home
	/** The project's files by language: from the finished scan, or while scanning from the files reported so far. */
	private languages(): LanguageShare[] {
		if (this.model.stats?.languages?.length) {
			return this.model.stats.languages;
		}
		const n = new Map<string, number>();
		for (const f of this.model.allFiles()) {
			const lang = f.lang === 'tsx' ? 'typescript' : f.lang;
			n.set(lang, (n.get(lang) ?? 0) + 1);
		}
		return [...n.entries()].map(([name, files]) => ({ name, files })).sort((a, b) => b.files - a.files || a.name.localeCompare(b.name));
	}

	private home(groups: ServiceGroup[]): string {
		const m = this.model;
		const named = groups.filter(x => x.named);
		const env = m.envVars();
		const keys = env.filter(mustSet);
		const out: string[] = [];
		const langs = this.languages();
		out.push(`<div class="hero">${banner(this.project, langs, named.length)}</div>`);
		out.push(`<header><h1>What <span class="proj">${esc(this.project)}</span> talks to</h1>`);
		const line = languageLine(langs);
		if (line.length) {
			out.push(`<p class="langs">${line.map(l => `<span class="lang"><span class="dot ${languageColor(l.name)}"></span>${esc(l.text)}</span>`).join('')}</p>`);
		}
		if (m.scanning && !groups.length) {
			out.push('<p class="lede">Scanning…</p></header>');
			return out.join('');
		}
		const runtime = groups.filter(x => !x.named);
		out.push(`<p class="lede">${groups.length ? `${plural(named.length, 'named destination')}` : 'No outbound network calls found'}`
			+ `${runtime.length ? `, plus ${runtime.length} whose address comes from configuration or is decided at runtime` : ''}.`
			+ ` ${keys.length ? `${plural(keys.length, 'key or address', 'keys and addresses')} must be set to run everything.` : ''}</p>`);
		out.push('<div class="actions">'
			+ '<button data-cmd="notes">Copy onboarding notes</button>'
			+ '<button class="secondary" data-cmd="brief">Export stack brief</button>'
			+ '<button class="secondary" data-cmd="scan">Rescan</button>'
			+ '</div>');
		if (m.stats) {
			out.push(`<p class="meta">${plural(m.stats.files, 'file')} scanned in ${m.stats.ms} ms${m.scanning ? ' · scanning…' : ''}</p>`);
		}
		out.push(this.pythonLine());
		out.push('</header>');
		const depsInstalled = areDepsInstalled(this.root, m.manifests, m.pythonSite);
		const checklist = this.gettingStarted(env, depsInstalled);
		if (checklist) {
			out.push(checklist);
		}
		if (groups.length) {
			out.push('<section><h2>Map</h2><p class="hint">Your code on the left, what it talks to on the right. Boxes group things that '
				+ 'belong together. Scroll to zoom, drag to move; click a box to zoom onto it, click anything to see what it\'s connected to.</p>');
			out.push(this.map(groups));
			out.push(this.legend(groups));
			out.push('</section>');
		}
		const ov = overlaps(m);
		if (ov.length) {
			out.push(`<section><h2>Possible overlaps</h2>${this.overlapList(ov)}</section>`);
		}
		out.push('<div class="cols">');
		out.push('<section><h2>Talks to</h2>');
		out.push(this.serviceList(groups));
		out.push('</section>');
		out.push('<section><h2>Keys you need</h2>');
		out.push(this.keys(env));
		out.push('<h2>Where to start reading</h2>');
		out.push(this.startHere());
		out.push('</section></div>');
		out.push(this.legendText());
		return out.join('');
	}

	private overlapList(ov: Overlap[]): string {
		return '<p class="hint">Things that seem to do the same job, and the evidence. Worth a look before adding another.</p><ul class="overlaps">'
			+ ov.map(o => `<li><span class="chip">${esc(o.kind)}</span> ${o.members.map(n => `<a href="#" data-service="${esc(n)}">${esc(n)}</a>`).join(' + ')}`
				+ `<div class="sub">${esc(o.reason)}</div></li>`).join('') + '</ul>';
	}

	/** Which Python environment packages were read from, so "not checked" can be understood (and fixed if it's the wrong one). */
	private pythonLine(): string {
		const m = this.model;
		if (!m.usesPython() || (m.scanning && !m.stats)) {
			return '';
		}
		const change = m.python.canSelect ? ` · <a href="#" data-cmd="pickEnv">${m.pythonSite.length ? 'Change' : 'Select'}</a>` : '';
		if (!m.pythonSite.length) {
			return `<p class="meta envline">Python environment: none found${change}</p>`;
		}
		// the core lists the folder it was given first, then the ones it found inside the project
		const folders = m.pythonSite.map((site, i) => {
			const how = i === 0 && m.python.source === 'python extension' ? `${m.python.label ? `${esc(m.python.label)}, ` : ''}selected in VS Code`
				: i === 0 && m.python.source === 'setting' ? 'from the egresslens.pythonSitePackages setting'
					: path.relative(this.root, site).startsWith('..') || path.isAbsolute(path.relative(this.root, site)) ? 'from VIRTUAL_ENV' : 'found in the project';
			return `<code title="${esc(site)}">${esc(environmentFolder(site, this.root))}</code> (${how})`;
		});
		return `<p class="meta envline">Python packages read from ${folders.join(' and ')}${change}</p>`;
	}

	/** Files ranked by how many services they touch, then by calls: the integration points a newcomer should read first. */
	private readingOrder(): { path: string; line: number; calls: number; services: string[] }[] {
		return this.model.allFiles().map(f => {
			const all = this.model.callsIn(f.path);
			const calls = all.filter(c => c.kind === 'call');
			return { path: f.path, line: calls[0]?.line ?? 1, calls: calls.length, services: [...new Set(all.map(c => c.service))] };
		}).filter(x => x.calls)
			.sort((a, b) => b.services.length - a.services.length || b.calls - a.calls || a.path.localeCompare(b.path));
	}

	private gettingStarted(env: EnvVar[], depsInstalled: boolean): string {
		const m = this.model;
		const items: string[] = [];

		// step 1: packages whose source couldn't be read, so the findings are incomplete until they are
		const u = m.unchecked;
		if (u.length) {
			const names = u.slice(0, 12).map(x => `<code>${esc(x.name)}</code>`).join(' ') + (u.length > 12 ? `, and ${u.length - 12} more` : '');
			// Python packages missing from the environment that was read: often the wrong environment, which the picker fixes
			const python = u.some(x => x.ecosystem === 'pypi');
			const pick = python && m.python.canSelect ? '<button class="secondary" data-cmd="pickEnv">Select Python environment</button>' : '';
			const noEnv = python && !m.pythonSite.length ? ' No Python environment was found for this project.' : '';
			items.push(depsInstalled
				? `<li class="warn"><strong>Check the remaining packages</strong>: ${plural(u.length, 'package wasn\'t', 'packages weren\'t')} found among `
					+ `the installed dependencies, so EgressLens can't tell if they talk to the network: ${names}`
					+ `<div class="actions"><button data-cmd="fetch">Download source to check</button>${pick}</div>`
					+ '<p class="hint">They may be missing from the environment, compiled, or installed somewhere else. Downloading fetches only the packages '
					+ `EgressLens needs to inspect; nothing is installed or run.${pick ? ' If the environment above isn\'t this project\'s, select the right one.' : ''}</p></li>`
				: `<li class="warn"><strong>Install dependencies</strong>: ${plural(u.length, 'package is', 'packages are')} imported, but their source isn't `
					+ `on disk, so EgressLens can't tell if they talk to the network: ${names}.${noEnv}`
					+ `<div class="actions"><button data-cmd="install">Install dependencies</button>${pick}`
					+ '<button class="secondary" data-cmd="fetch">Download source to check</button></div>'
					+ '<p class="hint">Installing types the usual command into a terminal for you to run. Downloading only reads the packages; '
					+ `nothing is installed or run.${pick ? ' If the project already has an environment somewhere else, select it instead.' : ''}</p></li>`);
		}

		// step 2: required env vars
		const keys = env.filter(mustSet);
		if (keys.length) {
			const preview = keys.slice(0, 3).map(k => `<code>${esc(k.name)}</code>`).join(', ');
			const more = keys.length > 3 ? `, and ${keys.length - 3} more` : '';
			items.push(`<li><strong>Set ${plural(keys.length, 'required key', 'required keys')}</strong> before running: ${preview}${more}</li>`);
		}

		// step 3: best file to start reading
		const top = this.readingOrder()[0];
		if (top) {
			items.push(`<li><strong>Start reading</strong> at`
				+ ` <a href="#" data-file="${esc(top.path)}" data-line="${top.line}">${esc(top.path)}</a>`
				+ `: it touches ${plural(top.services.length, 'service')}. More under "Where to start reading" below.</li>`);
		}

		if (!items.length) {
			return '';
		}
		return `<section class="checklist-section"><h2>Getting started</h2><ol class="checklist">${items.join('')}</ol></section>`;
	}

	/**
	 * The map as a graph: parts of the project on the left, what they talk to on the right, grouped into clusters.
	 * Positions are computed here, deterministically, so the same project always draws the same map.
	 */
	private map(groups: ServiceGroup[]): string {
		const els: El[] = [];
		const named = groups.filter(g => g.named && g.sites.length);
		const weight = new Map(named.map(g => [g.name, g.calls + g.sites.length]));
		const max = Math.max(1, ...weight.values());
		const size = (w: number) => Math.round(16 + 26 * Math.sqrt(w / max));
		const id = (kind: string, name: string) => `${kind}:${name}`;

		// the project's side: its busiest parts, the rest folded into one
		const links = areaLinks(this.model);
		const areas = [...links.entries()].map(([a, m]) => ({ a, n: [...m.values()].reduce((t, e) => t + e.calls + e.setup, 0) }))
			.sort((x, y) => y.n - x.n || x.a.localeCompare(y.a));
		const AREAS = 14;
		const shownAreas = areas.slice(0, AREAS).map(x => x.a);
		const areaId = (a: string) => id('area', shownAreas.includes(a) ? a : '(other parts)');
		els.push({ data: { id: 'code', label: `${this.project}: your code`, kind: 'code' } });
		const areaList = areas.length > AREAS ? [...shownAreas, '(other parts)'] : shownAreas;
		areaList.forEach((a, i) => els.push({
			data: { id: id('area', a), label: a === '(other parts)' ? `${areas.length - AREAS} other parts` : a, kind: 'area', parent: 'code' },
			position: { x: 0, y: i * 54 },
		}));

		// the outside: clusters (boxes) first, then single services, then the unnamed addresses folded into one each
		const cl = clusters(this.model);
		const inCluster = new Map<string, string>();
		cl.forEach(c => c.members.forEach(m => inCluster.set(m, c.id)));
		const items: { id?: string; label?: string; why?: string; members: string[] }[] = [
			...cl.map(c => ({ id: id('cluster', c.id), label: c.name, why: c.why, members: c.members })),
			...named.filter(g => !inCluster.has(g.name)).map(g => ({ members: [g.name] })),
		];
		const runtime = groups.filter(g => g.category === RUNTIME);
		const config = groups.filter(g => g.category === CONFIG);
		const CELL_W = 170, CELL_H = 74, X0 = 420;
		const cols = [{ x: X0, y: 0 }, { x: X0 + 3 * CELL_W + 60, y: 0 }];
		for (const it of items) {
			const per = Math.min(3, Math.ceil(Math.sqrt(it.members.length)));
			const rows = Math.ceil(it.members.length / per);
			const col = cols[0].y <= cols[1].y ? cols[0] : cols[1];
			const top = col.y + (it.id ? 34 : 0);
			if (it.id) {
				els.push({ data: { id: it.id, label: it.label!, why: it.why!, kind: 'cluster' } });
			}
			it.members.forEach((m, i) => {
				const g = named.find(x => x.name === m)!;
				els.push({
					data: { id: id('svc', m), label: m.length > 30 ? m.slice(0, 29) + '…' : m, name: m, kind: 'service', category: g.category,
						size: size(weight.get(m) ?? 1), calls: g.calls, files: g.files.length, ...(it.id ? { parent: it.id } : {}) },
					position: { x: col.x + (i % per) * CELL_W, y: top + Math.floor(i / per) * CELL_H },
				});
			});
			col.y = top + rows * CELL_H + (it.id ? 40 : 6);
		}
		const folded: [ServiceGroup[], string, string][] = [[config, 'cfg', 'addresses from configuration'], [runtime, 'rt', 'addresses decided at runtime']];
		for (const [list, key, label] of folded) {
			if (!list.length) {
				continue;
			}
			const col = cols[0].y <= cols[1].y ? cols[0] : cols[1];
			const n = list.reduce((t, g) => t + g.calls + g.sites.length, 0);
			els.push({
				data: { id: id('fold', key), label: `${list.length} ${label}`, kind: 'folded', category: list[0].category, size: size(Math.min(n, max)),
					calls: list.reduce((t, g) => t + g.calls, 0), files: new Set(list.flatMap(g => g.files)).size },
				position: { x: col.x, y: col.y + 10 },
			});
			col.y += CELL_H + 10;
			list.forEach(g => weight.set(g.name, 0));
		}
		const target = (svc: string) => {
			const g = groups.find(x => x.name === svc);
			return g?.category === RUNTIME ? id('fold', 'rt') : g?.category === CONFIG ? id('fold', 'cfg') : id('svc', svc);
		};

		// edges: part of the project -> what it talks to, thicker for more calls; dashed when it only sets up a client
		const edges = new Map<string, { calls: number; setup: number }>();
		for (const [a, m] of links) {
			for (const [svc, e] of m) {
				const k = `${areaId(a)}>${target(svc)}`;
				const cur = edges.get(k) ?? { calls: 0, setup: 0 };
				edges.set(k, { calls: cur.calls + e.calls, setup: cur.setup + e.setup });
			}
		}
		const emax = Math.max(1, ...[...edges.values()].map(e => e.calls + e.setup));
		for (const [k, e] of [...edges.entries()].sort(([a], [b]) => a.localeCompare(b))) {
			const [source, tgt] = k.split('>');
			els.push({ data: { id: `e:${k}`, source, target: tgt, w: 1 + 5 * Math.sqrt((e.calls + e.setup) / emax), setup: !e.calls, calls: e.calls } });
		}
		const json = JSON.stringify(els).replace(/</g, '\\u003c');
		return `<div class="mapbar"><button class="secondary" data-map="fit" title="Show everything">Fit</button>`
			+ `<button class="secondary" data-map="in" title="Zoom in" aria-label="Zoom in">+</button>`
			+ `<button class="secondary" data-map="out" title="Zoom out" aria-label="Zoom out">−</button>`
			+ `<span id="mapinfo" class="hint" aria-live="polite">Click something to see what it's connected to.</span></div>`
			+ `<div id="cy" role="img" aria-label="Map of what this project talks to: ${named.length} named destinations in ${cl.length} groups. `
			+ `The same information is in the list below."></div>`
			+ `<script type="application/json" id="graph">${json}</script>`
			+ '<noscript><p class="hint">The map needs scripts; the list below has the same information.</p></noscript>';
	}

	private legend(groups: ServiceGroup[]): string {
		const present = CATEGORY_ORDER.filter(c => groups.some(x => x.category === c));
		return '<ul class="legend">' + present.map(c =>
			`<li><span class="dot ${COLORS[c]}"></span>${esc(CATEGORY_TITLES[c] ?? c)}</li>`).join('')
			+ '<li><span class="box"></span>things that belong together (same site, same topic, built on each other)</li>'
			+ '<li><span class="line"></span>calls it</li><li><span class="line dashed"></span>only sets up a client</li></ul>';
	}

	private serviceList(groups: ServiceGroup[]): string {
		if (!groups.length) {
			return '<p class="hint">Nothing yet.</p>';
		}
		const rows = groups.map(x => `<tr><td><a href="#" data-service="${esc(x.name)}"><span class="dot ${COLORS[x.category] ?? COLORS[RUNTIME]}"></span>${esc(x.name)}</a>`
			+ `<div class="sub">${esc(x.about)}</div>${this.usedFor(x)}</td>`
			+ `<td class="num">${x.calls ? plural(x.calls, 'call') : 'setup'}</td><td class="num">${plural(x.files.length, 'file')}</td></tr>`);
		return `<table class="list">${rows.join('')}</table>`;
	}

	private usedFor(g: ServiceGroup): string {
		const ops = usage(g).operations.slice(0, 3).map(o => o.name);
		return ops.length ? `<div class="sub ops">${ops.map(o => `<code>${esc(o)}</code>`).join(' ')}</div>` : '';
	}

	private keys(env: EnvVar[]): string {
		// secrets and addresses with no default: what a newcomer has to go and get. Keys for what the code talks to first.
		const required = env.filter(mustSet).sort((a, b) => Number(!!b.service) - Number(!!a.service)
			|| Number(b.kind === 'secret') - Number(a.kind === 'secret') || a.name.localeCompare(b.name));
		const optional = env.length - required.length;
		const rest = optional ? `<p class="hint">${plural(optional, 'other setting')} (switches, tuning, or with a default) are optional to get started: `
			+ 'see the "Needed to run locally" view.</p>' : '';
		if (!env.length) {
			return '<p class="hint">The code reads no environment variables.</p>';
		}
		if (!required.length) {
			return '<p class="hint">No keys or addresses must be set: every one the code reads has a default.</p>' + rest;
		}
		const doc = this.model.documented ? '' : '<p class="hint">This project has no .env.example to copy from.</p>';
		const rows = required.slice(0, 30).map(v => {
			const r = v.reads[0];
			return `<tr><td><code>${esc(v.name)}</code> <span class="chip">${ENV_KIND_LABEL[v.kind]}</span>${v.documented === false ? ' <span class="tag">not in .env.example</span>' : ''}`
				+ `<div class="sub">${v.service ? `for <a href="#" data-service="${esc(v.service)}">${esc(v.service)}</a>` : 'read'} in `
				+ `<a href="#" data-file="${esc(r.file)}" data-line="${r.item.line}">${esc(r.file)}:${r.item.line}</a></div></td></tr>`;
		});
		return `${doc}<table class="list">${rows.join('')}</table>`
			+ (required.length > 30 ? `<p class="hint">and ${required.length - 30} more in the "Needed to run locally" view.</p>` : '') + rest;
	}

	private startHere(): string {
		const files = this.readingOrder().slice(0, 8);
		if (!files.length) {
			return '<p class="hint">No network calls yet.</p>';
		}
		return '<p class="hint">The files that touch the most services: the integration points of this codebase.</p><table class="list">'
			+ files.map(x => `<tr><td><a href="#" data-file="${esc(x.path)}" data-line="${x.line}">${esc(x.path)}</a>`
				+ `<div class="sub">${x.services.slice(0, 5).map(esc).join(', ')}</div></td><td class="num">${plural(x.calls, 'call')}</td></tr>`).join('')
			+ '</table>';
	}

	private legendText(): string {
		return '<section><h2>How to read this</h2><dl class="legend-text">'
			+ CATEGORY_ORDER.map(c => `<dt><span class="dot ${COLORS[c]}"></span>${esc(c)}</dt><dd>${esc(CATEGORY_TEXT[c])}</dd>`).join('')
			+ '<dt>→ call</dt><dd>This line talks to it.</dd><dt>⚙ client setup</dt><dd>This line creates the client; the calls happen elsewhere.</dd>'
			+ '</dl><p class="hint">EgressLens reads code, it never runs it. A package counts as talking to the network when its own source, '
			+ 'followed down through its dependencies, reaches the language\'s built-in network functions.</p></section>';
	}

	// ------------------------------------------------------------------ one service
	private servicePage(g: ServiceGroup): string {
		const pkg = g.packages.map(p => this.model.package(p)).find(Boolean);
		const env = this.model.envVars().filter(v => v.service === g.name);
		const out: string[] = [];
		out.push('<nav><a href="#" data-cmd="home">← Overview</a></nav>');
		out.push(`<header><h1><span class="dot big ${COLORS[g.category] ?? COLORS[RUNTIME]}"></span>${esc(g.name)}</h1>`);
		out.push(`<p class="lede">${esc(g.about)}</p>`);
		const facts: string[] = [`<span class="chip">${esc(g.category)}</span>`];
		if (pkg?.version) {
			facts.push(`<span class="chip">${esc(pkg.ecosystem)} ${esc(pkg.version)}</span>`);
		}
		const home = g.homepage || pkg?.homepage;
		if (home) {
			facts.push(`<a href="#" data-link="${esc(home)}">${esc(home)}</a>`);
		}
		out.push(`<p class="facts">${facts.join(' ')}</p></header>`);
		out.push('<div class="cols"><section>');
		out.push(`<h2>In this project</h2><p>${g.calls ? plural(g.calls, 'call') : 'No direct calls'}${g.sites.length > g.calls ? `, ${plural(g.sites.length - g.calls, 'client setup')}` : ''}`
			+ ` in ${plural(g.files.length, 'file')}.</p>`);
		const u = usage(g);
		if (u.operations.length) {
			out.push('<h2>What it\'s used for</h2><table class="list ops">' + u.operations.slice(0, 15).map(o =>
				`<tr><td><code>${esc(o.name)}</code></td><td class="num">${plural(o.calls, 'call')}</td><td class="num">${plural(o.files, 'file')}</td></tr>`).join('')
				+ '</table>' + (u.operations.length > 15 ? `<p class="hint">and ${u.operations.length - 15} more.</p>` : ''));
		}
		if (u.clients.length) {
			out.push(`<p class="hint">Created as ${u.clients.map(c => `<code>${esc(c.name)}</code>${c.calls > 1 ? ` ×${c.calls}` : ''}`).join(', ')}.</p>`);
		}
		out.push(`<h2>How deep it goes</h2><p><span class="chip reach-${u.reach.replace(' ', '-')}">${esc(u.reach)}</span> ${esc(u.reachText)}</p>`);
		if (u.areas.length > 1) {
			out.push(`<p class="hint">Parts of the project: ${u.areas.slice(0, 8).map(a => `${esc(a.name)} (${a.calls})`).join(', ')}.</p>`);
		}
		out.push('<h2>Call sites</h2>');
		const byFile = new Map<string, typeof g.sites>();
		for (const s of g.sites) {
			byFile.set(s.file, [...(byFile.get(s.file) ?? []), s]);
		}
		out.push('<div class="sites">');
		for (const [file, sites] of byFile) {
			out.push(`<h3>${esc(file)}</h3><ul>`);
			for (const s of sites) {
				const c = s.item;
				out.push(`<li><a href="#" data-file="${esc(file)}" data-line="${c.line}">${c.kind === 'call' ? '→' : '⚙'} line ${c.line}</a>`
					+ ` <code>${esc(c.symbol.split(/[./]/).slice(-3).join('.'))}</code>`
					+ ` <span class="sub">${c.function === '<module>' ? 'module level' : `in ${esc(c.function)}`}</span></li>`);
			}
			out.push('</ul>');
		}
		out.push('</div></section><section>');
		const mine = overlaps(this.model).filter(o => o.members.includes(g.name));
		if (mine.length) {
			out.push(`<h2>Overlaps</h2><ul class="overlaps">${mine.map(o => `<li><span class="chip">${esc(o.kind)}</span> `
				+ o.members.filter(n => n !== g.name).map(n => `<a href="#" data-service="${esc(n)}">${esc(n)}</a>`).join(', ')
				+ `<div class="sub">${esc(o.reason)}</div></li>`).join('')}</ul>`);
		}
		const hosts = g.hosts.length ? g.hosts : pkg?.hosts ?? [];
		if (hosts.length) {
			out.push(`<h2>Connects to</h2><p>${hosts.map(h => `<code>${esc(h)}</code>`).join(' ')}</p><p class="hint">Addresses found in the package's network code.</p>`);
		}
		if (pkg?.via.length) {
			out.push(`<h2>How it reaches the network</h2><p>Through ${pkg.via.map(v => `<code>${esc(v)}</code>`).join(', ')}.</p>`);
		}
		const via = [...new Set(g.sites.map(s => s.item.via))];
		out.push(`<h2>How EgressLens knows</h2><ul>${via.map(v => `<li>${esc(VIA_TEXT[v] ?? v)}</li>`).join('')}</ul>`);
		out.push('<h2>Settings</h2>');
		if (env.length) {
			out.push('<table class="list">' + env.map(v => `<tr><td><code>${esc(v.name)}</code> ${v.required ? '<span class="tag">no default</span>' : ''}`
				+ `<div class="sub">${esc(v.reason ?? '')}</div></td></tr>`).join('') + '</table>');
		} else if (g.category === CONFIG) {
			out.push(`<p>The address is <code>${esc(g.name)}</code>: set it in your environment or settings.</p>`);
		} else {
			out.push('<p class="hint">No environment variables linked to it.</p>');
		}
		out.push('</section></div>');
		return out.join('');
	}
}

const CSS = `
body { font-family: var(--vscode-font-family); color: var(--vscode-foreground); background: var(--vscode-editor-background);
  padding: 8px 28px 40px; max-width: 1200px; margin: 0 auto; line-height: 1.5; }
.hero { position: relative; height: 150px; margin: 12px 0 -30px; border-radius: 8px; overflow: hidden;
  background: linear-gradient(110deg, var(--vscode-textCodeBlock-background, rgba(128,128,128,.12)), var(--vscode-editor-background)); }
.hero svg { width: 100%; height: 100%; display: block; }
.hero .edge { fill: none; stroke: var(--vscode-foreground); stroke-opacity: .14; stroke-width: 1.2; }
.hero .tile { opacity: .75; } .hero .node { opacity: .85; }
.hero .body { opacity: .9; } .hero .spot { opacity: .9; }
.hero .eye { fill: var(--vscode-editor-background, #1e1e1e); }
.hero .tongue { fill: none; stroke: var(--vscode-charts-red, #f14c4c); stroke-width: 1.6; stroke-linecap: round; }
.hero .lane { stroke: var(--vscode-foreground); stroke-opacity: .18; stroke-width: 2; }
.hero .streak { stroke: var(--vscode-foreground); stroke-width: 1.5; stroke-linecap: round; }
.hero .chev { fill: none; stroke-width: 2.2; stroke-linecap: round; stroke-linejoin: round; stroke: var(--vscode-charts-green, #89d185); opacity: .7; }
.hero .node.faint { opacity: .35; }
.hero .mark { position: absolute; right: 0; top: 0; bottom: 0; padding: 22px 32px 0 72px; text-align: right; pointer-events: none;
  /* the header's gradient ends in the editor colour on the right: fading into it lets a narrow panel's drawing slide under the name */
  background: linear-gradient(to right, transparent, var(--vscode-editor-background) 60px); }
.hero .mark .name { display: block; font-family: var(--vscode-font-family); font-size: 60px; font-weight: 800; font-style: italic;
  letter-spacing: -.02em; line-height: 1.05; padding: 0 6px 4px 0; color: var(--vscode-foreground);
  background-clip: text; -webkit-background-clip: text; -webkit-text-fill-color: transparent; }
.hero .mark .ext { display: block; margin-top: 2px; font-family: var(--vscode-editor-font-family, monospace); font-size: 12px;
  letter-spacing: .25em; text-transform: uppercase; color: var(--vscode-descriptionForeground); }
.g-python { background-image: linear-gradient(100deg, var(--vscode-charts-blue, #3794ff) 15%, var(--vscode-charts-yellow, #cca700) 90%); }
.g-go { background-image: linear-gradient(100deg, var(--vscode-charts-green, #89d185) 10%, var(--vscode-charts-blue, #3794ff) 95%); }
.g-typescript { background-image: linear-gradient(100deg, var(--vscode-charts-purple, #b180d7) 10%, var(--vscode-charts-blue, #3794ff) 95%); }
.g-javascript { background-image: linear-gradient(100deg, var(--vscode-charts-yellow, #cca700) 10%, var(--vscode-charts-orange, #d18616) 95%); }
@media (max-width: 700px) { .hero .mark .name { font-size: 40px; } .hero .mark { padding: 16px 18px 0 56px; } }
.k-blue { fill: var(--vscode-charts-blue, #3794ff); background: var(--vscode-charts-blue, #3794ff); }
.k-yellow { fill: var(--vscode-charts-yellow, #cca700); background: var(--vscode-charts-yellow, #cca700); }
.k-green { fill: var(--vscode-charts-green, #89d185); background: var(--vscode-charts-green, #89d185); }
.k-purple { fill: var(--vscode-charts-purple, #b180d7); background: var(--vscode-charts-purple, #b180d7); }
.k-orange { fill: var(--vscode-charts-orange, #d18616); background: var(--vscode-charts-orange, #d18616); }
.k-grey { fill: var(--vscode-descriptionForeground, #999); background: var(--vscode-descriptionForeground, #999); }
.langs { display: flex; flex-wrap: wrap; gap: 4px 16px; margin: 0 0 6px; font-size: .92em; color: var(--vscode-descriptionForeground); }
.langs .dot { margin-right: 6px; }
.hero::after { content: ''; position: absolute; inset: 0; background: linear-gradient(to bottom, transparent 45%, var(--vscode-editor-background)); }
header { position: relative; }
h1 { font-size: 1.7em; font-weight: 600; margin: 18px 0 4px; display: flex; align-items: center; gap: 10px; }
h1 .proj { color: var(--vscode-textLink-foreground); }
h2 { font-size: 1.05em; font-weight: 600; margin: 22px 0 6px; text-transform: none; }
h3 { font-size: .95em; font-weight: 600; margin: 14px 0 4px; font-family: var(--vscode-editor-font-family); }
.lede { font-size: 1.08em; margin: 4px 0 10px; max-width: 70ch; }
.meta, .hint, .sub { color: var(--vscode-descriptionForeground); }
.hint { font-size: .92em; margin: 4px 0; }
.sub { font-size: .88em; }
a { color: var(--vscode-textLink-foreground); text-decoration: none; cursor: pointer; }
a:hover { text-decoration: underline; }
code { font-family: var(--vscode-editor-font-family); font-size: .92em; background: var(--vscode-textCodeBlock-background); padding: 1px 4px; border-radius: 3px; }
button { font: inherit; color: var(--vscode-button-foreground); background: var(--vscode-button-background); border: none;
  padding: 5px 12px; border-radius: 2px; cursor: pointer; margin-right: 6px; }
button:hover { background: var(--vscode-button-hoverBackground); }
button.secondary { color: var(--vscode-button-secondaryForeground); background: var(--vscode-button-secondaryBackground); }
button.secondary:hover { background: var(--vscode-button-secondaryHoverBackground); }
.actions { margin: 10px 0; }
section { margin-bottom: 10px; }
.warn { border-left: 3px solid var(--vscode-editorWarning-foreground); padding: 2px 14px 8px; background: var(--vscode-textBlockQuote-background); }
.cols { display: grid; grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr); gap: 36px; }
@media (max-width: 820px) { .cols { grid-template-columns: 1fr; } }
table.list { border-collapse: collapse; width: 100%; }
table.list td { padding: 6px 4px; border-bottom: 1px solid var(--vscode-widget-border, rgba(128,128,128,.2)); vertical-align: top; }
td.num { text-align: right; white-space: nowrap; color: var(--vscode-descriptionForeground); font-variant-numeric: tabular-nums; }
.dot { display: inline-block; width: 9px; height: 9px; border-radius: 50%; margin-right: 7px; vertical-align: middle; }
.dot.c-pkg { background: var(--vscode-charts-blue); } .dot.c-http { background: var(--vscode-charts-green); }
.dot.c-int { background: var(--vscode-charts-purple); } .dot.c-cfg { background: var(--vscode-charts-orange); }
.dot.c-rt { background: var(--vscode-descriptionForeground); }
.dot.big { width: 14px; height: 14px; margin: 0; }
.tag, .chip { font-size: .8em; padding: 1px 6px; border-radius: 9px; background: var(--vscode-badge-background); color: var(--vscode-badge-foreground); }
.facts { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
ul.legend { list-style: none; padding: 0; display: flex; flex-wrap: wrap; gap: 6px 18px; font-size: .9em; color: var(--vscode-descriptionForeground); }
ul.legend .line { display: inline-block; width: 22px; border-top: 1.5px solid var(--vscode-foreground); opacity: .5; margin-right: 6px; vertical-align: middle; }
ul.legend .line.dashed { border-top-style: dashed; }
ul.legend .box { display: inline-block; width: 18px; height: 12px; border: 1px dashed var(--vscode-descriptionForeground); border-radius: 3px; margin-right: 6px; vertical-align: middle; }
#cy { width: 100%; height: 640px; border: 1px solid var(--vscode-widget-border, rgba(128,128,128,.25)); border-radius: 4px; }
.mapbar { display: flex; align-items: center; gap: 4px; margin: 8px 0; flex-wrap: wrap; }
.mapbar button { margin-right: 0; min-width: 32px; }
#mapinfo { margin-left: 10px; }
dl.legend-text { display: grid; grid-template-columns: max-content 1fr; gap: 4px 16px; margin: 0; }
dl.legend-text dt { font-weight: 600; } dl.legend-text dd { margin: 0; color: var(--vscode-descriptionForeground); }
.sites ul { list-style: none; padding-left: 4px; margin: 0; }
.sites li { padding: 2px 0; }
.sub.ops { margin-top: 2px; }
table.list.ops td:first-child { overflow-wrap: anywhere; } table.list.ops { table-layout: auto; }
table.list td code { overflow-wrap: anywhere; }
ul.overlaps + h2 { margin-top: 26px; } .sub.ops code { font-size: .85em; }
ul.overlaps { list-style: none; padding: 0; margin: 0; }
ul.overlaps li { padding: 6px 0; border-bottom: 1px solid var(--vscode-widget-border, rgba(128,128,128,.2)); }
.chip.reach-one-place { background: var(--vscode-testing-iconPassed, #388a34); color: #fff; }
.chip.reach-spread { background: var(--vscode-editorWarning-foreground); color: #000; }
nav { margin-top: 12px; }
.checklist-section { margin-bottom: 18px; }
ol.checklist { padding-left: 24px; margin: 6px 0 0; }
ol.checklist li { padding: 7px 0; border-bottom: 1px solid var(--vscode-widget-border, rgba(128,128,128,.2)); }
ol.checklist li:last-child { border-bottom: none; }
ol.checklist li.warn { padding: 7px 12px; margin: 4px 0; border-bottom: none; }
ol.checklist .actions { margin: 6px 0 2px; }
.envline code { font-size: .95em; }
`;

const SCRIPT = `
const vscode = acquireVsCodeApi();
document.addEventListener('click', e => {
  const t = e.target.closest('[data-service],[data-file],[data-cmd],[data-link]');
  if (!t) return;
  e.preventDefault();
  if (t.dataset.service) vscode.postMessage({ cmd: 'service', name: t.dataset.service });
  else if (t.dataset.file) vscode.postMessage({ cmd: 'open', file: t.dataset.file, line: Number(t.dataset.line || 1) });
  else if (t.dataset.link) vscode.postMessage({ cmd: 'link', name: t.dataset.link });
  else vscode.postMessage({ cmd: t.dataset.cmd });
});
document.addEventListener('keydown', e => {
  if ((e.key === 'Enter' || e.key === ' ') && e.target.dataset && e.target.dataset.service) {
    e.preventDefault();
    vscode.postMessage({ cmd: 'service', name: e.target.dataset.service });
  }
});

// the map: drawn by the bundled Cytoscape.js with the positions the extension computed (no random layout)
(function () {
  const box = document.getElementById('cy');
  const data = document.getElementById('graph');
  if (!box || !data || typeof cytoscape !== 'function') { if (box) box.style.display = 'none'; return; }
  const css = n => getComputedStyle(document.body).getPropertyValue(n).trim();
  const fg = css('--vscode-foreground') || '#ccc';
  const muted = css('--vscode-descriptionForeground') || '#999';
  const bg = css('--vscode-editor-background') || '#1e1e1e';
  const link = css('--vscode-textLink-foreground') || '#4daafc';
  const colors = {
    'package': css('--vscode-charts-blue') || '#3794ff', 'HTTP API': css('--vscode-charts-green') || '#89d185',
    'internal service': css('--vscode-charts-purple') || '#b180d7', 'address from config': css('--vscode-charts-orange') || '#d18616',
    'address decided at runtime': muted,
  };
  const font = css('--vscode-font-family') || 'sans-serif';
  const cy = cytoscape({
    container: box, elements: JSON.parse(data.textContent), layout: { name: 'preset', fit: true, padding: 30 },
    minZoom: 0.15, maxZoom: 3, boxSelectionEnabled: false, autoungrabify: true,
    style: [
      { selector: 'node', style: { 'font-family': font, 'font-size': 13, 'min-zoomed-font-size': 7, color: fg, label: 'data(label)', 'text-wrap': 'ellipsis', 'text-max-width': 150 } },
      { selector: 'node[kind="service"], node[kind="folded"]', style: {
        width: 'data(size)', height: 'data(size)', 'background-color': n => colors[n.data('category')] || muted,
        'text-valign': 'bottom', 'text-margin-y': 4, 'border-width': 2, 'border-color': bg } },
      { selector: 'node[kind="folded"]', style: { shape: 'round-rectangle', 'background-opacity': 0.55 } },
      { selector: 'node[kind="area"]', style: { shape: 'round-rectangle', width: 190, height: 30, 'background-color': css('--vscode-textCodeBlock-background') || '#2b2b2b',
        'border-width': 1, 'border-color': css('--vscode-widget-border') || '#444', 'text-valign': 'center', 'text-max-width': 176,
        'font-family': css('--vscode-editor-font-family') || 'monospace' } },
      { selector: 'node[kind="code"], node[kind="cluster"]', style: { shape: 'round-rectangle', 'background-opacity': 0.06, 'background-color': fg,
        'border-width': 1, 'border-style': 'dashed', 'border-color': muted, 'text-valign': 'top', 'text-halign': 'center', 'text-margin-y': -6,
        'font-weight': 'bold', 'font-size': 12, padding: 16 } },
      { selector: 'node[kind="code"]', style: { 'border-style': 'solid', 'background-opacity': 0.03 } },
      { selector: 'edge', style: { width: 'data(w)', 'line-color': fg, opacity: 0.22, 'curve-style': 'bezier', 'target-arrow-shape': 'none' } },
      { selector: 'edge[?setup]', style: { 'line-style': 'dashed' } },
      { selector: '.faded', style: { opacity: 0.12 } },
      { selector: 'edge.on', style: { opacity: 0.85, 'line-color': link } },
      { selector: 'node.on', style: { 'border-color': link, 'border-width': 3 } },
    ],
  });
  const info = document.getElementById('mapinfo');
  const say = (html) => { info.innerHTML = html; };
  const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const reset = () => { cy.elements().removeClass('faded on'); say("Click something to see what it's connected to."); };
  const focus = (n) => {
    const near = n.isParent() ? n.children().closedNeighborhood().union(n) : n.closedNeighborhood();
    cy.elements().addClass('faded').removeClass('on');
    near.removeClass('faded'); near.ancestors().removeClass('faded'); near.edges().addClass('on'); n.addClass('on');
    if (n.isParent()) n.children().removeClass('faded');
    return near;
  };
  cy.on('tap', e => { if (e.target === cy) { reset(); cy.animate({ fit: { padding: 30 } }, { duration: 250 }); } });
  cy.on('tap', 'node', e => {
    const n = e.target, d = n.data();
    if (d.kind === 'cluster' || d.kind === 'code') {
      focus(n);
      cy.animate({ fit: { eles: n.union(n.children()), padding: 50 } }, { duration: 300 });
      say(d.kind === 'cluster' ? '<strong>' + esc(d.label) + '</strong>: ' + esc(d.why) + '. ' + n.children().length + ' inside.' : 'The parts of your code that make network calls.');
      return;
    }
    const near = focus(n);
    if (d.kind === 'area') {
      const used = near.nodes().filter(x => x.id() !== n.id() && x.data('kind') !== 'code').map(x => x.data('label'));
      say('<strong>' + esc(d.label) + '</strong> talks to ' + (used.length ? esc(used.join(', ')) : 'nothing directly') + '.');
    } else {
      const by = near.nodes().filter(x => x.data('kind') === 'area').map(x => x.data('label'));
      const page = d.kind === 'service' ? ' <a href="#" data-service="' + esc(d.name) + '">Open its page</a>' : '';
      say('<strong>' + esc(d.label) + '</strong>: ' + d.calls + ' call' + (d.calls === 1 ? '' : 's') + ' in ' + d.files + ' file' + (d.files === 1 ? '' : 's')
        + (by.length ? ', from ' + esc(by.join(', ')) : '') + '.' + page);
    }
  });
  cy.on('dbltap', 'node[kind="service"]', e => vscode.postMessage({ cmd: 'service', name: e.target.data('name') }));
  cy.on('mouseover', 'node', () => { box.style.cursor = 'pointer'; });
  cy.on('mouseout', 'node', () => { box.style.cursor = ''; });
  document.querySelectorAll('[data-map]').forEach(b => b.addEventListener('click', () => {
    const z = cy.zoom(), c = { x: box.clientWidth / 2, y: box.clientHeight / 2 };
    if (b.dataset.map === 'fit') { reset(); cy.animate({ fit: { padding: 30 } }, { duration: 250 }); }
    else cy.animate({ zoom: { level: b.dataset.map === 'in' ? z * 1.4 : z / 1.4, renderedPosition: c } }, { duration: 150 });
  }));
})();
`;
