// The overview page: everything a newcomer asks first, on one screen, and a page per service.
import * as path from 'path';
import * as vscode from 'vscode';
import { Advisor, fingerprint } from './advisor';
import { Advice, Overlap, overlaps, stack, usage } from './insight';
import { CATEGORY_ORDER, CATEGORY_TEXT, CONFIG, EnvVar, HTTP, INTERNAL, Model, PACKAGE, RUNTIME, ServiceGroup } from './model';
import { CATEGORY_TITLES, VIA_TEXT } from './views';

const COLORS: Record<string, string> = {
	[PACKAGE]: 'var(--vscode-charts-blue)', [HTTP]: 'var(--vscode-charts-green)', [INTERNAL]: 'var(--vscode-charts-purple)',
	[CONFIG]: 'var(--vscode-charts-orange)', [RUNTIME]: 'var(--vscode-descriptionForeground)',
};

const esc = (s: string) => s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', '\'': '&#39;' }[c]!));
/** a language model's text: escaped, with `code` spans kept */
const md = (s: string) => esc(s).replace(/`([^`]+)`/g, '<code>$1</code>');
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`;

export class Overview {
	private static current: Overview | undefined;
	/** set once at activation; the advisor's answers are shown when there are any */
	static advisor: Advisor | undefined;
	private service: string | undefined;
	private pending = false;

	static show(model: Model, root: string, project: string, service?: string): void {
		if (Overview.current) {
			Overview.current.service = service;
			Overview.current.render();
			Overview.current.panel.reveal(vscode.ViewColumn.Active);
			return;
		}
		const panel = vscode.window.createWebviewPanel('egresslens.overview', 'EgressLens', vscode.ViewColumn.Active,
			{ enableScripts: true, retainContextWhenHidden: false, localResourceRoots: [] });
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
			} else if (m.cmd === 'notes') {
				vscode.commands.executeCommand('egresslens.copyNotes');
			} else if (m.cmd === 'brief') {
				vscode.commands.executeCommand('egresslens.exportBrief');
			} else if (m.cmd === 'advise') {
				void vscode.commands.executeCommand('egresslens.askAdvisor').then(() => this.render());
			} else if (m.cmd === 'advisorSetup') {
				vscode.commands.executeCommand('egresslens.configureAdvisor');
			} else if (m.cmd === 'scan') {
				vscode.commands.executeCommand('egresslens.scan');
			} else if (m.cmd === 'link' && m.name && /^https?:\/\//.test(m.name)) {
				vscode.env.openExternal(vscode.Uri.parse(m.name));
			}
		});
		this.render();
	}

	/** re-render if open: after the advisor answers */
	static refresh(): void {
		Overview.current?.render();
	}

	private advice(): { advice?: Advice; stale: boolean } {
		const advice = Overview.advisor?.advice();
		return { advice, stale: !!advice && advice.stack !== fingerprint(stack(this.model, 'project')) };
	}

	private render(): void {
		const groups = this.model.services();
		const g = this.service ? groups.find(x => x.name === this.service) : undefined;
		this.panel.title = g ? `EgressLens: ${g.name}` : `EgressLens: ${this.project}`;
		const body = g ? this.servicePage(g) : this.home(groups);
		const nonce = [...Array(24)].map(() => Math.floor(Math.random() * 36).toString(36)).join('');
		this.panel.webview.html = `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<meta name="viewport" content="width=device-width, initial-scale=1"><style nonce="${nonce}">${CSS}</style></head>
<body>${body}<script nonce="${nonce}">${SCRIPT}</script></body></html>`;
	}

	// ------------------------------------------------------------------ home
	private home(groups: ServiceGroup[]): string {
		const m = this.model;
		const named = groups.filter(x => x.named);
		const env = m.envVars();
		const keys = env.filter(v => v.required);
		const out: string[] = [];
		out.push(`<header><h1>What <span class="proj">${esc(this.project)}</span> talks to</h1>`);
		if (m.scanning && !groups.length) {
			out.push('<p class="lede">Scanning…</p></header>');
			return out.join('');
		}
		const runtime = groups.filter(x => !x.named);
		out.push(`<p class="lede">${groups.length ? `${plural(named.length, 'named destination')}` : 'No outbound network calls found'}`
			+ `${runtime.length ? `, plus ${runtime.length} whose address comes from configuration or is decided at runtime` : ''}.`
			+ ` ${keys.length ? `${plural(keys.length, 'setting')} must be set to run everything.` : ''}</p>`);
		out.push('<div class="actions">'
			+ '<button data-cmd="notes">Copy onboarding notes</button>'
			+ '<button class="secondary" data-cmd="brief">Export stack brief</button>'
			+ '<button class="secondary" data-cmd="advise">Ask for alternatives</button>'
			+ '<button class="secondary" data-cmd="scan">Rescan</button>'
			+ '</div>');
		if (m.stats) {
			out.push(`<p class="meta">${plural(m.stats.files, 'file')} scanned in ${m.stats.ms} ms${m.scanning ? ' · scanning…' : ''}</p>`);
		}
		out.push('</header>');
		if (m.unchecked.length) {
			out.push(this.uncheckedBox());
		}
		if (groups.length) {
			out.push('<section><h2>Map</h2><p class="hint">Your project in the middle; everything it talks to around it. '
				+ 'Bigger means more calls. Click one for its page.</p>');
			out.push(this.map(groups));
			out.push(this.legend(groups));
			out.push('</section>');
		}
		const ov = overlaps(m);
		const { advice, stale } = this.advice();
		if (ov.length || advice) {
			out.push('<div class="cols">');
			out.push(`<section><h2>Possible overlaps</h2>${ov.length ? this.overlapList(ov) : '<p class="hint">None found in the code.</p>'}</section>`);
			out.push(`<section>${advice ? this.adviceBox(advice, stale) : this.advisorHint()}</section>`);
			out.push('</div>');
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

	private adviceBox(a: Advice, stale: boolean): string {
		return `<h2>Advisor</h2><div class="advice"><p>${md(a.summary)}</p>`
			+ (a.notes.length ? `<ul>${a.notes.map(n => `<li>${md(n)}</li>`).join('')}</ul>` : '')
			+ `<p class="hint">From ${esc(a.model)} on ${esc(a.at.slice(0, 10))}: suggestions from a language model, not from the code. `
			+ `${stale ? '<strong>The services have changed since.</strong> ' : ''}Alternatives are on each service's page.</p>`
			+ `<div class="actions"><button class="secondary" data-cmd="advise">Ask again</button><button class="secondary" data-cmd="advisorSetup">Change model</button></div></div>`;
	}

	private advisorHint(): string {
		return '<h2>Alternatives</h2><p class="hint">EgressLens can ask a language model for each service\'s role, alternatives and trade-offs, '
			+ 'using the facts above. You choose the model; with a local one (Ollama), nothing leaves this machine. '
			+ 'Only names, versions, descriptions and the API calls used are sent: never code, paths or keys.</p>'
			+ '<div class="actions"><button class="secondary" data-cmd="advise">Ask for alternatives</button></div>';
	}

	private uncheckedBox(): string {
		const u = this.model.unchecked;
		const names = u.slice(0, 12).map(x => `<code>${esc(x.name)}</code>`).join(' ');
		return `<section class="warn"><h2>${plural(u.length, 'package')} not checked</h2>
<p>They are imported, but their source isn't on disk, so EgressLens can't tell if they talk to the network: ${names}${u.length > 12 ? ' …' : ''}</p>
<div class="actions"><button data-cmd="install">Install dependencies</button>
<button class="secondary" data-cmd="fetch">Download source to check</button></div>
<p class="hint">Installing types the usual command into a terminal for you to run. Downloading only reads the packages; nothing is installed or run.</p></section>`;
	}

	private map(groups: ServiceGroup[]): string {
		const shown = groups.slice(0, 24);
		const W = 900, H = 470, cx = W / 2, cy = H / 2;
		const max = Math.max(...shown.map(x => x.calls + x.sites.length), 1);
		const parts: string[] = [];
		// named destinations on the inner ring, the rest outside; rings split when crowded
		const inner = shown.filter(x => x.named);
		const outer = shown.filter(x => !x.named);
		const place = (list: ServiceGroup[], rx: number, ry: number, offset: number) => list.map((x, i) => {
			const a = offset + (2 * Math.PI * i) / Math.max(list.length, 1) - Math.PI / 2;
			return { g: x, x: cx + rx * Math.cos(a), y: cy + ry * Math.sin(a) };
		});
		const nodes = [
			...place(inner, outer.length ? 230 : 290, outer.length ? 140 : 185, 0),
			...place(outer, 300, 205, Math.PI / Math.max(outer.length, 1)),
		];
		for (const n of nodes) {
			parts.push(`<line x1="${cx}" y1="${cy}" x2="${n.x.toFixed(1)}" y2="${n.y.toFixed(1)}" class="edge${n.g.calls ? '' : ' setup'}"/>`);
		}
		parts.push(`<g class="hub"><circle cx="${cx}" cy="${cy}" r="34"/><text x="${cx}" y="${cy + 4}" text-anchor="middle">${esc(this.project.slice(0, 14))}</text></g>`);
		for (const n of nodes) {
			const r = 7 + 15 * Math.sqrt((n.g.calls + n.g.sites.length) / max);
			const label = n.g.name.length > 26 ? n.g.name.slice(0, 25) + '…' : n.g.name;
			// labels point away from the centre: beside a node on the sides, above or below it at the top and bottom
			const dx = (n.x - cx) / (W / 2), dy = n.y - cy;
			const side = Math.abs(dx) > 0.35;
			const tx = side ? n.x + Math.sign(dx) * (r + 5) : n.x;
			const ty = side ? n.y + 4 : dy >= 0 ? n.y + r + 13 : n.y - r - 5;
			const anchor = side ? (dx > 0 ? 'start' : 'end') : 'middle';
			parts.push(`<g class="node" tabindex="0" role="button" data-service="${esc(n.g.name)}">`
				+ `<title>${esc(n.g.name)}: ${esc(n.g.category)}, ${plural(n.g.calls, 'call')} in ${plural(n.g.files.length, 'file')}</title>`
				+ `<circle cx="${n.x.toFixed(1)}" cy="${n.y.toFixed(1)}" r="${r.toFixed(1)}" style="fill:${COLORS[n.g.category] ?? COLORS[RUNTIME]}"/>`
				+ `<text x="${tx.toFixed(1)}" y="${ty.toFixed(1)}" text-anchor="${anchor}">${esc(label)}</text></g>`);
		}
		const more = groups.length - shown.length;
		return `<svg class="map" viewBox="0 0 ${W} ${H}" role="img" aria-label="Map of what this project talks to">${parts.join('')}</svg>`
			+ (more > 0 ? `<p class="hint">and ${more} more in the list below.</p>` : '');
	}

	private legend(groups: ServiceGroup[]): string {
		const present = CATEGORY_ORDER.filter(c => groups.some(x => x.category === c));
		return '<ul class="legend">' + present.map(c =>
			`<li><span class="dot" style="background:${COLORS[c]}"></span>${esc(CATEGORY_TITLES[c] ?? c)}</li>`).join('')
			+ '<li><span class="line"></span>calls it</li><li><span class="line dashed"></span>only sets up a client</li></ul>';
	}

	private serviceList(groups: ServiceGroup[]): string {
		if (!groups.length) {
			return '<p class="hint">Nothing yet.</p>';
		}
		const rows = groups.map(x => `<tr><td><a href="#" data-service="${esc(x.name)}"><span class="dot" style="background:${COLORS[x.category] ?? COLORS[RUNTIME]}"></span>${esc(x.name)}</a>`
			+ `<div class="sub">${esc(x.about)}</div>${this.usedFor(x)}</td>`
			+ `<td class="num">${x.calls ? plural(x.calls, 'call') : 'setup'}</td><td class="num">${plural(x.files.length, 'file')}</td></tr>`);
		return `<table class="list">${rows.join('')}</table>`;
	}

	private usedFor(g: ServiceGroup): string {
		const ops = usage(g).operations.slice(0, 3).map(o => o.name);
		return ops.length ? `<div class="sub ops">${ops.map(o => `<code>${esc(o)}</code>`).join(' ')}</div>` : '';
	}

	private keys(env: EnvVar[]): string {
		// keys for what the code talks to first: those are the ones a newcomer has to go and get
		const required = env.filter(v => v.required).sort((a, b) => Number(!!b.service) - Number(!!a.service) || a.name.localeCompare(b.name));
		if (!env.length) {
			return '<p class="hint">The code reads no environment variables.</p>';
		}
		if (!required.length) {
			return '<p class="hint">Every environment variable the code reads has a default: you can run it without setting any.</p>';
		}
		const doc = this.model.documented ? '' : '<p class="hint">This project has no .env.example to copy from.</p>';
		const rows = required.slice(0, 30).map(v => {
			const r = v.reads[0];
			return `<tr><td><code>${esc(v.name)}</code>${v.documented === false ? ' <span class="tag">not in .env.example</span>' : ''}`
				+ `<div class="sub">${v.service ? `for <a href="#" data-service="${esc(v.service)}">${esc(v.service)}</a>` : 'read'} in `
				+ `<a href="#" data-file="${esc(r.file)}" data-line="${r.item.line}">${esc(r.file)}:${r.item.line}</a></div></td></tr>`;
		});
		return `${doc}<table class="list">${rows.join('')}</table>`
			+ (required.length > 30 ? `<p class="hint">and ${required.length - 30} more in the "Needed to run locally" view.</p>` : '');
	}

	private startHere(): string {
		const files = this.model.allFiles().map(f => ({ f, calls: f.calls.filter(c => c.kind === 'call'), services: new Set(f.calls.map(c => c.service)) }))
			.filter(x => x.calls.length).sort((a, b) => b.services.size - a.services.size || b.calls.length - a.calls.length).slice(0, 8);
		if (!files.length) {
			return '<p class="hint">No network calls yet.</p>';
		}
		return '<p class="hint">The files that touch the most services: the integration points of this codebase.</p><table class="list">'
			+ files.map(x => `<tr><td><a href="#" data-file="${esc(x.f.path)}" data-line="${x.calls[0].line}">${esc(x.f.path)}</a>`
				+ `<div class="sub">${[...x.services].slice(0, 5).map(esc).join(', ')}</div></td><td class="num">${plural(x.calls.length, 'call')}</td></tr>`).join('')
			+ '</table>';
	}

	private legendText(): string {
		return '<section><h2>How to read this</h2><dl class="legend-text">'
			+ CATEGORY_ORDER.map(c => `<dt><span class="dot" style="background:${COLORS[c]}"></span>${esc(c)}</dt><dd>${esc(CATEGORY_TEXT[c])}</dd>`).join('')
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
		out.push(`<header><h1><span class="dot big" style="background:${COLORS[g.category] ?? COLORS[RUNTIME]}"></span>${esc(g.name)}</h1>`);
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
		const { advice, stale } = this.advice();
		const mineAdvice = advice?.services.find(x => x.name === g.name);
		if (mineAdvice) {
			out.push(`<h2>Alternatives</h2><div class="advice"><p><strong>Role here:</strong> ${md(mineAdvice.role)}</p>`);
			if (mineAdvice.alternatives.length) {
				out.push('<table class="list">' + mineAdvice.alternatives.map(a => `<tr><td><strong>${esc(a.name)}</strong><div>${md(a.why)}</div>`
					+ (a.tradeoff ? `<div class="sub">Trade-off: ${md(a.tradeoff)}</div>` : '') + '</td></tr>').join('') + '</table>');
			} else {
				out.push('<p class="hint">No alternatives suggested.</p>');
			}
			out.push(`<p class="hint">From ${esc(advice!.model)}: a language model's suggestions, not facts from the code.${stale ? ' The services have changed since it was asked.' : ''}</p></div>`);
		} else if (g.named) {
			out.push(`<h2>Alternatives</h2>${this.advisorHint().replace('<h2>Alternatives</h2>', '')}`);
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
.dot.big { width: 14px; height: 14px; margin: 0; }
.tag, .chip { font-size: .8em; padding: 1px 6px; border-radius: 9px; background: var(--vscode-badge-background); color: var(--vscode-badge-foreground); }
.facts { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
svg.map { width: 100%; max-height: 520px; display: block; overflow: visible; }
svg.map .edge { stroke: var(--vscode-foreground); stroke-opacity: .22; stroke-width: 1.2; }
svg.map .edge.setup { stroke-dasharray: 4 4; }
svg.map .hub circle { fill: var(--vscode-button-background); }
svg.map .hub text { fill: var(--vscode-button-foreground); font-size: 12px; font-weight: 600; }
svg.map .node { cursor: pointer; }
svg.map .node circle { stroke: var(--vscode-editor-background); stroke-width: 2; }
svg.map .node text { fill: var(--vscode-foreground); font-size: 11.5px; }
svg.map .node:hover circle, svg.map .node:focus circle { stroke: var(--vscode-focusBorder); stroke-width: 3; }
svg.map .node:focus { outline: none; }
ul.legend { list-style: none; padding: 0; display: flex; flex-wrap: wrap; gap: 6px 18px; font-size: .9em; color: var(--vscode-descriptionForeground); }
ul.legend .line { display: inline-block; width: 22px; border-top: 1.5px solid var(--vscode-foreground); opacity: .5; margin-right: 6px; vertical-align: middle; }
ul.legend .line.dashed { border-top-style: dashed; }
dl.legend-text { display: grid; grid-template-columns: max-content 1fr; gap: 4px 16px; margin: 0; }
dl.legend-text dt { font-weight: 600; } dl.legend-text dd { margin: 0; color: var(--vscode-descriptionForeground); }
.sites ul { list-style: none; padding-left: 4px; margin: 0; }
.sites li { padding: 2px 0; }
.sub.ops { margin-top: 2px; }
table.list.ops td:first-child { overflow-wrap: anywhere; } table.list.ops { table-layout: auto; }
table.list td code { overflow-wrap: anywhere; }
.advice + h2, ul.overlaps + h2 { margin-top: 26px; } .sub.ops code { font-size: .85em; }
ul.overlaps { list-style: none; padding: 0; margin: 0; }
ul.overlaps li { padding: 6px 0; border-bottom: 1px solid var(--vscode-widget-border, rgba(128,128,128,.2)); }
.advice { border-left: 3px solid var(--vscode-textLink-foreground); padding: 2px 14px 6px; background: var(--vscode-textBlockQuote-background); }
.advice ul { padding-left: 18px; margin: 6px 0; }
.chip.reach-one-place { background: var(--vscode-testing-iconPassed, #388a34); color: #fff; }
.chip.reach-spread { background: var(--vscode-editorWarning-foreground); color: #000; }
nav { margin-top: 12px; }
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
`;
