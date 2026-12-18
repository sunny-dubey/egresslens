// The overview page: everything a newcomer asks first, on one screen, and a page per service.
import * as path from 'path';
import * as vscode from 'vscode';
import { areDepsInstalled } from './actions';
import { banner, LanguageShare, languageColor, languageLine } from './banner';
import { environmentFolder } from './pyenv';
import { areaOf, Cluster, clusters, Overlap, overlaps, shortSymbol, usage } from './insight';
import { CallSite, CATEGORY_ORDER, CATEGORY_TEXT, CONFIG, ENV_KIND_LABEL, EnvVar, mustSet, HTTP, INTERNAL, Located, Model, PACKAGE, RUNTIME, ServiceGroup } from './model';
import { VIA_TEXT } from './views';

// colour classes, not inline style attributes: the page's Content Security Policy blocks those
const COLORS: Record<string, string> = { [PACKAGE]: 'c-pkg', [HTTP]: 'c-http', [INTERNAL]: 'c-int', [CONFIG]: 'c-cfg', [RUNTIME]: 'c-rt' };

const esc = (s: string) => s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', '\'': '&#39;' }[c]!));
const plural = (n: number, w: string, many = `${w}s`) => `${n} ${n === 1 ? w : many}`;

/** Test code by the usual conventions of Python, Go and JS/TS: a test folder, or a test file's name. */
export function isTestPath(file: string): boolean {
	const parts = file.split('/');
	const name = parts[parts.length - 1];
	return parts.slice(0, -1).some(d => /^(tests?|testdata|testing|unittests?|__tests__|specs?|fixtures?|e2e|mocks?)$/i.test(d))
		|| /(_test\.(go|py)|^test_.*\.py|^conftest\.py|\.(test|spec)\.[cm]?[jt]sx?)$/.test(name);
}

/** what clicking a cell of the connections table lists: the lines behind its number */
interface CellInfo {
	row: string;
	col: string;
	/** the service's page, when the column is one service */
	service?: string;
	calls: number;
	setup: number;
	files: number;
	/** file, line, kind (c: call, s: client setup), service, symbol; at most CELL_SITES of them */
	sites: { f: string; l: number; k: 'c' | 's'; s: string; y: string }[];
}
const CELL_SITES = 40;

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
				localResourceRoots: [] });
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
		web.html = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src ${web.cspSource} data:; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1"><style nonce="${nonce}">${CSS}</style></head>
<body>${body}<script nonce="${nonce}">${SCRIPT}</script></body></html>`;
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
			+ '</div>');
		if (m.stats) {
			out.push(`<p class="meta">${plural(m.stats.files, 'file')} scanned in ${m.stats.ms} ms${m.scanning ? ' · scanning…' : ' · <a href="#" data-cmd="scan">Rescan</a>'}</p>`);
		}
		out.push(this.pythonLine());
		out.push('</header>');
		const depsInstalled = areDepsInstalled(this.root, m.manifests, m.pythonSite);
		const checklist = this.gettingStarted(env, depsInstalled);
		if (checklist) {
			out.push(checklist);
		}
		if (groups.length) {
			out.push(this.connections(groups));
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
		// a pyproject.toml for linters doesn't make a Go project's Python environment worth a line: only Python code or
		// Python packages left unchecked do
		const python = m.allFiles().some(f => f.lang === 'python') || m.unchecked.some(u => u.ecosystem === 'pypi');
		if (!python || (m.scanning && !m.stats)) {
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

	/**
	 * Files ranked by how many services they touch, then by calls: the integration points a newcomer should read first.
	 * Tests and fixtures come after the code they test, however busy: a fixture loader is not where to start.
	 */
	private readingOrder(): { path: string; line: number; calls: number; services: string[] }[] {
		return this.model.allFiles().map(f => {
			const all = this.model.callsIn(f.path);
			const calls = all.filter(c => c.kind === 'call');
			return { path: f.path, line: calls[0]?.line ?? 1, calls: calls.length, services: [...new Set(all.map(c => c.service))], test: isTestPath(f.path) };
		}).filter(x => x.calls)
			.sort((a, b) => Number(a.test) - Number(b.test) || b.services.length - a.services.length || b.calls - a.calls || a.path.localeCompare(b.path));
	}

	private gettingStarted(env: EnvVar[], depsInstalled: boolean): string {
		const m = this.model;
		const items: string[] = [];

		// step 1: packages whose source couldn't be read, so the findings are incomplete until they are
		const u = m.unchecked;
		if (u.length && m.downloading) {
			// the core is downloading these right now: no buttons, the results update when it's done
			const names = u.slice(0, 12).map(x => `<code>${esc(x.name)}</code>`).join(' ') + (u.length > 12 ? `, and ${u.length - 12} more` : '');
			items.push(`<li><strong>Checking ${plural(u.length, 'more package', 'more packages')}</strong>: downloading their source now, `
				+ `so the results below may grow: ${names}`
				+ '<p class="hint">Results so far come from the installed packages. Nothing is installed or run.</p></li>');
		} else if (u.length && m.fetchOn) {
			// downloading was on: offering it again would do nothing new, so say why these are still unchecked
			const names = u.slice(0, 12).map(x => `<code>${esc(x.name)}</code>`).join(' ') + (u.length > 12 ? `, and ${u.length - 12} more` : '');
			items.push(m.fetchLimited
				? `<li class="warn"><strong>Check the remaining packages</strong>: EgressLens downloads a limited number of packages per scan, `
					+ `the most-used first. ${plural(u.length, 'package wasn\'t', 'packages weren\'t')} checked yet: ${names}`
					+ '<div class="actions"><button data-cmd="scan">Rescan to continue</button></div>'
					+ '<p class="hint">Packages already downloaded are kept, so each scan checks more of them.</p></li>'
				: `<li><strong>${plural(u.length, 'package', 'packages')} couldn't be downloaded</strong>, so EgressLens can't tell if `
					+ `${u.length === 1 ? 'it talks' : 'they talk'} to the network: ${names}`
					+ '<p class="hint">They may be private, renamed, or not on the public registry (npm, PyPI, the Go module proxy). '
					+ 'Installing the project\'s dependencies lets EgressLens read them.</p></li>');
		} else if (u.length) {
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
	 * Which parts of the code talk to what, as a table: a row per part of the project (busiest first), a column per named
	 * destination (the busiest, grouped by cluster), addresses from configuration and decided at runtime folded into one
	 * column each. A cell counts the calls from that part; clicking it lists the lines. Everything is sorted, ties by name,
	 * so the same scan always gives the same table.
	 */
	private connections(groups: ServiceGroup[]): string {
		const MAX_ROWS = 25, MAX_COLS = 14;
		const weight = (g: ServiceGroup) => g.calls + g.sites.length;
		const named = groups.filter(g => g.named && g.sites.length).sort((a, b) => weight(b) - weight(a) || a.name.localeCompare(b.name));
		const top = named.slice(0, MAX_COLS);

		// columns: the busiest destinations, a cluster's members side by side (a cluster sits where its busiest member would)
		const inCluster = new Map<string, Cluster>();
		clusters(this.model).forEach(c => c.members.forEach(m => inCluster.set(m, c)));
		const units = new Map<string, { cluster?: Cluster; members: ServiceGroup[] }>();
		for (const g of top) {
			const c = inCluster.get(g.name);
			const key = c ? `c:${c.id}` : `s:${g.name}`;
			const u = units.get(key) ?? { cluster: c, members: [] };
			u.members.push(g);
			units.set(key, u);
		}
		interface Col { key: string; label: string; title: string; service?: string; category?: string; cluster?: Cluster }
		const cols: Col[] = [...units.values()].flatMap(u => u.members.map(g => ({
			key: g.name, label: g.name, title: `${g.name}: ${g.category}`, service: g.name, category: g.category, cluster: u.cluster,
		})));
		const folded: [string, string, ServiceGroup[]][] = [
			['(others)', `${named.length - top.length} more`, named.slice(MAX_COLS)],
			['(config)', 'from config', groups.filter(g => g.category === CONFIG)],
			['(runtime)', 'decided at runtime', groups.filter(g => g.category === RUNTIME)],
		];
		for (const [key, label, list] of folded) {
			if (list.length) {
				cols.push({ key, label, title: list.map(g => g.name).sort().slice(0, 20).join(', ') + (list.length > 20 ? ', …' : '') });
			}
		}
		const colOf = new Map<string, string>(cols.filter(c => c.service).map(c => [c.service!, c.key]));
		for (const [key, , list] of folded) {
			list.forEach(g => colOf.set(g.name, key));
		}

		// cells: every call site, by part of the project and column
		const cells = new Map<string, { calls: number; setup: number; sites: Located<CallSite>[] }>();
		const areaTotal = new Map<string, number>();
		for (const g of groups) {
			const col = colOf.get(g.name);
			if (!col) {
				continue;
			}
			for (const site of g.sites) {
				const area = areaOf(site.file);
				areaTotal.set(area, (areaTotal.get(area) ?? 0) + 1);
				const k = `${area}\n${col}`;
				const c = cells.get(k) ?? { calls: 0, setup: 0, sites: [] };
				c[site.item.kind === 'call' ? 'calls' : 'setup']++;
				c.sites.push(site);
				cells.set(k, c);
			}
		}
		const areas = [...areaTotal.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([a]) => a);
		if (!areas.length) {
			return '';
		}
		const shown = areas.slice(0, MAX_ROWS);
		const rest = areas.slice(MAX_ROWS);
		const rows: { label: string; areas: string[] }[] = [...shown.map(a => ({ label: a, areas: [a] })),
			...(rest.length ? [{ label: `${plural(rest.length, 'other part')}`, areas: rest }] : [])];
		const total = (r: { areas: string[] }) => r.areas.reduce((t, a) => t + (areaTotal.get(a) ?? 0), 0);

		const info: CellInfo[] = [];
		const head: string[] = [];
		if (cols.some(c => c.cluster)) {
			const grp: string[] = ['<tr class="grprow"><th></th>'];
			for (let i = 0; i < cols.length;) {
				let j = i;
				while (j + 1 < cols.length && cols[i].cluster && cols[j + 1].cluster === cols[i].cluster) {
					j++;
				}
				const c = cols[i].cluster;
				// the heading runs on over the columns after its group, so cut it short if it would reach the next group's
				// heading, with a gap between them: about 7.2px a character against 34px a column
				const next = cols.findIndex((x, k) => k > j && !!x.cluster);
				const tight = next >= 0 && (next - i) * 34 < (c?.name.length ?? 0) * 7.2 + 14;
				grp.push(c ? `<th class="grp${tight ? ' tight' : ''}" colspan="${j - i + 1}" title="${esc(`${c.name}: ${c.why}`)}"><div>${esc(c.name)}</div></th>` : '<th></th>');
				i = j + 1;
			}
			head.push(grp.join('') + '</tr>');
		}
		head.push('<tr><th class="corner" scope="col"><div class="rh"><span>Part of your code</span><span class="total">in all</span></div></th>' + cols.map(c => `<th class="col" scope="col">${c.service
			? `<a href="#" data-service="${esc(c.service)}" title="${esc(c.title)}"><span class="dot ${COLORS[c.category!] ?? COLORS[RUNTIME]}"></span>${esc(c.label)}</a>`
			: `<span title="${esc(c.title)}">${esc(c.label)}</span>`}</th>`).join('') + '</tr>');
		const body = rows.map(r => {
			const tds = cols.map(col => {
				const parts = r.areas.map(a => cells.get(`${a}\n${col.key}`)).filter((x): x is NonNullable<typeof x> => !!x);
				if (!parts.length) {
					return '<td></td>';
				}
				const calls = parts.reduce((t, p) => t + p.calls, 0), setup = parts.reduce((t, p) => t + p.setup, 0);
				const sites = parts.flatMap(p => p.sites).sort((a, b) => a.file.localeCompare(b.file) || a.item.line - b.item.line);
				info.push({ row: r.label, col: col.label, service: col.service, calls, setup, files: new Set(sites.map(x => x.file)).size,
					sites: sites.slice(0, CELL_SITES).map(x => ({ f: x.file, l: x.item.line, k: x.item.kind === 'call' ? 'c' : 's', s: x.item.service,
						y: shortSymbol(x.item.symbol) })) });
				const lv = calls >= 10 ? 3 : calls >= 3 ? 2 : calls ? 1 : 0;
				const label = `${r.label} to ${col.label}: ${calls ? plural(calls, 'call') : ''}${calls && setup ? ', ' : ''}${setup ? plural(setup, 'client setup') : ''}`;
				return `<td><button class="cell lv${lv}" data-cell="${info.length - 1}" aria-label="${esc(label)}" title="${esc(label)}">${calls || '⚙'}</button></td>`;
			});
			const n = total(r);
			return `<tr><th scope="row" title="${esc(`${r.areas.join(', ')}: ${plural(n, 'place')} in all`)}"><div class="rh"><span>${esc(r.label)}</span><span class="total">${n}</span></div></th>${tds.join('')}</tr>`;
		});
		const json = JSON.stringify(info).replace(/</g, '\\u003c');
		return '<section><h2>Which parts of the code talk to what</h2>'
			+ '<p class="hint">Each row is a part of your code, each column something it talks to. The number counts the calls from that part; '
			+ '⚙ means it only sets up a client there. Click a number to see the lines.</p>'
			+ `<div class="conn-wrap"><table class="conn"><thead>${head.join('')}</thead><tbody>${body.join('')}</tbody></table></div>`
			+ '<p class="conn-key"><span class="sw lv1"></span>1–2 calls <span class="sw lv2"></span>3–9 <span class="sw lv3"></span>10 or more'
			+ (rest.length ? ` · the busiest ${MAX_ROWS} parts are shown` : '') + (named.length > MAX_COLS ? ` · the busiest ${MAX_COLS} destinations have their own column` : '') + '</p>'
			+ '<div id="cellinfo" class="cellinfo" aria-live="polite"><span class="hint">Click a number to see the lines it stands for.</span></div>'
			+ `<script type="application/json" id="cells">${json}</script></section>`;
	}

	/**
	 * Named destinations first, each with what it is; addresses from configuration and decided at runtime folded into
	 * a group each, explained once, since on a large project there are hundreds of them and their names say it all.
	 */
	private serviceList(groups: ServiceGroup[]): string {
		if (!groups.length) {
			return '<p class="hint">Nothing yet.</p>';
		}
		const MAX = 40;
		const row = (x: ServiceGroup, about: boolean) => `<tr><td><a href="#" data-service="${esc(x.name)}"><span class="dot ${COLORS[x.category] ?? COLORS[RUNTIME]}"></span>${esc(x.name)}</a>`
			+ `${about ? `<div class="sub">${esc(x.about)}</div>` : ''}${this.usedFor(x)}</td>`
			+ `<td class="num">${x.calls ? plural(x.calls, 'call') : 'setup'}</td><td class="num">${plural(x.files.length, 'file')}</td></tr>`;
		const table = (list: ServiceGroup[], about: boolean) => {
			const rest = list.length - MAX;
			return `<table class="list">${list.slice(0, MAX).map(x => row(x, about)).join('')}</table>`
				+ (rest > 0 ? `<p class="hint">and ${rest} more in the "What it talks to" view.</p>` : '');
		};
		const out: string[] = [];
		const named = groups.filter(x => x.named);
		if (named.length) {
			out.push(table(named, true));
		}
		const folded: [string, string, string][] = [
			[CONFIG, 'address from configuration', 'The address is read from the setting each one is named after.'],
			[RUNTIME, 'address decided at runtime', 'Network calls whose address is built while the code runs, named after the file they are in.'],
		];
		for (const [category, what, hint] of folded) {
			const list = groups.filter(x => x.category === category);
			if (list.length) {
				out.push(`<details class="fold"><summary><span class="dot ${COLORS[category]}"></span>${plural(list.length, what, what.replace(/^address/, 'addresses'))}</summary>`
					+ `<p class="hint">${hint}</p>${table(list, false)}</details>`);
			}
		}
		return out.join('');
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
					+ ` <code>${esc(shortSymbol(c.symbol))}</code>`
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
.hero { position: relative; height: 110px; margin: 12px 0 -20px; border-radius: 8px; overflow: hidden;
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
.hero .mark { position: absolute; right: 0; top: 0; bottom: 0; padding: 14px 32px 0 72px; text-align: right; pointer-events: none;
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
.tag, .chip { white-space: nowrap; font-size: .8em; padding: 1px 6px; border-radius: 9px; background: var(--vscode-badge-background); color: var(--vscode-badge-foreground); }
.facts { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
.conn-wrap { overflow-x: auto; margin: 10px 0 4px; }
table.conn { border-collapse: collapse; font-size: .92em; }
table.conn th, table.conn td { padding: 0; }
table.conn tr.grprow th { height: 24px; }
table.conn th.grp { position: relative; max-width: 0; text-align: left; font-weight: 600; font-size: .85em; color: var(--vscode-descriptionForeground);
  border-bottom: 1px dashed var(--vscode-descriptionForeground); }
/* the heading may run on over the columns after its group; it's cut short only when another group's heading follows at once */
table.conn th.grp div { position: absolute; left: 2px; bottom: 3px; white-space: nowrap; }
table.conn th.grp.tight div { right: 2px; overflow: hidden; text-overflow: ellipsis; }
table.conn th.col { vertical-align: bottom; padding: 0 0 6px; font-weight: normal; }
table.conn th.col > * { display: block; margin: 0 auto; writing-mode: vertical-rl; transform: rotate(180deg); white-space: nowrap;
  max-height: 190px; overflow: hidden; text-overflow: ellipsis; }
table.conn th.col .dot { margin: 0 0 6px 0; }
table.conn th.corner { vertical-align: bottom; text-align: left; font-weight: 600; padding: 0 14px 6px 0; white-space: nowrap; }
table.conn tbody th { text-align: left; font-weight: normal; font-family: var(--vscode-editor-font-family); font-size: .95em; padding: 2px 14px 2px 0;
  white-space: nowrap; position: sticky; left: 0; background: var(--vscode-editor-background); }
table.conn td { width: 34px; min-width: 34px; height: 28px; text-align: center; border: 1px solid var(--vscode-widget-border, rgba(128,128,128,.2)); }
button.cell, button.cell:hover { display: block; width: 100%; height: 28px; margin: 0; padding: 0; border-radius: 0; background: transparent;
  color: var(--vscode-foreground); font-variant-numeric: tabular-nums; font-size: .92em; }
button.cell.lv0 { color: var(--vscode-descriptionForeground); }
.sw.lv1, button.cell.lv1, button.cell.lv1:hover { background: color-mix(in srgb, var(--vscode-charts-blue, #3794ff) 16%, transparent); }
.sw.lv2, button.cell.lv2, button.cell.lv2:hover { background: color-mix(in srgb, var(--vscode-charts-blue, #3794ff) 45%, transparent); }
.sw.lv3, button.cell.lv3, button.cell.lv3:hover { background: color-mix(in srgb, var(--vscode-charts-blue, #3794ff) 82%, transparent); }
button.cell.lv2, button.cell.lv3 { font-weight: 600; }
button.cell:hover { filter: brightness(1.25); }
button.cell:focus-visible, button.cell.on { outline: 2px solid var(--vscode-focusBorder, #0078d4); outline-offset: -2px; }
.conn-key { font-size: .85em; color: var(--vscode-descriptionForeground); margin: 4px 0; }
.conn-key .sw { display: inline-block; width: 14px; height: 10px; margin: 0 4px 0 10px; vertical-align: middle; border: 1px solid var(--vscode-widget-border, rgba(128,128,128,.3)); }
.conn-key .sw:first-child { margin-left: 0; }
.cellinfo { margin: 8px 0 4px; padding: 8px 12px; border-left: 3px solid var(--vscode-focusBorder, #0078d4); background: var(--vscode-textBlockQuote-background); }
.cellinfo ul { list-style: none; padding: 0; margin: 6px 0 0; columns: 2 320px; }
.cellinfo li { padding: 1px 0; break-inside: avoid; }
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
table.conn .rh { display: flex; justify-content: space-between; align-items: baseline; gap: 12px; }
table.conn th .total { color: var(--vscode-descriptionForeground); font-family: var(--vscode-font-family);
  font-weight: normal; font-size: .9em; font-variant-numeric: tabular-nums; }
details.fold { margin: 14px 0 0; }
details.fold summary { cursor: pointer; font-weight: 600; padding: 4px 0; }
details.fold summary:focus-visible { outline: 1px solid var(--vscode-focusBorder, #0078d4); }
`;

const SCRIPT = `
const vscode = acquireVsCodeApi();
const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const plural = (n, w) => n + ' ' + w + (n === 1 ? '' : 's');
// the connections table: a cell lists the lines behind its number
const cellData = JSON.parse((document.getElementById('cells') || {}).textContent || '[]');
function showCell(btn) {
  const c = cellData[Number(btn.dataset.cell)];
  const info = document.getElementById('cellinfo');
  if (!c || !info) return;
  document.querySelectorAll('button.cell.on').forEach(b => b.classList.remove('on'));
  btn.classList.add('on');
  const what = [c.calls ? plural(c.calls, 'call') : '', c.setup ? plural(c.setup, 'client setup') : ''].filter(Boolean).join(', ');
  const to = c.service ? '<a href="#" data-service="' + esc(c.service) + '">' + esc(c.col) + '</a>' : esc(c.col);
  info.innerHTML = '<strong>' + esc(c.row) + '</strong> → ' + to + ': ' + what + ' in ' + plural(c.files, 'file') + '<ul>'
    + c.sites.map(s => '<li><a href="#" data-file="' + esc(s.f) + '" data-line="' + s.l + '">' + (s.k === 'c' ? '→' : '⚙') + ' ' + esc(s.f) + ':' + s.l + '</a> '
      + '<code>' + esc(s.y) + '</code>' + (c.service ? '' : ' <span class="sub">' + esc(s.s) + '</span>') + '</li>').join('')
    + '</ul>' + (c.calls + c.setup > c.sites.length ? '<p class="hint">and ' + (c.calls + c.setup - c.sites.length) + ' more</p>' : '');
}
document.addEventListener('click', e => {
  const cell = e.target.closest('[data-cell]');
  if (cell) { e.preventDefault(); showCell(cell); return; }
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

`;
