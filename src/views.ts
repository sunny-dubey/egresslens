// Sidebar trees and inline labels, worded for someone who has never seen this codebase.
import * as path from 'path';
import * as vscode from 'vscode';
import { shortSymbol, shownSymbol } from './insight';
import { CATEGORY_ORDER, CATEGORY_TEXT, CallSite, CONFIG, ENV_KIND_LABEL, ENV_KIND_TITLES, EnvVar, HTTP, INTERNAL, Located, Model, mustSet, PACKAGE, RUNTIME, ServiceGroup } from './model';

export const CATEGORY_ICONS: Record<string, string> = {
	[PACKAGE]: 'package', [HTTP]: 'globe', [INTERNAL]: 'server', [CONFIG]: 'settings', [RUNTIME]: 'question',
};

export const CATEGORY_TITLES: Record<string, string> = {
	[PACKAGE]: 'Packages that talk to the network', [HTTP]: 'Web addresses in the code', [INTERNAL]: 'Internal services',
	[CONFIG]: 'Addresses from configuration', [RUNTIME]: 'Addresses decided at runtime',
};

export const VIA_TEXT: Record<string, string> = {
	'package': 'this package reaches the network: EgressLens followed its installed source down to the built-in network calls',
	'URL argument': 'the URL is right there in the call',
	'request object': 'the URL is in the request object this call sends',
	'URL in function': 'probably: the only URL in the same function',
	'configuration': 'the address comes from configuration passed into the call',
	'built-in network call': 'a built-in network function; the address is built at runtime',
	'database driver': 'a database/sql call (or a library built on it): the database is the driver the project registers by importing it',
};

function openAt(root: string, file: string, line: number, col = 0): vscode.Command {
	return {
		command: 'vscode.open', title: 'Open',
		arguments: [vscode.Uri.file(path.join(root, file)), { selection: new vscode.Range(line - 1, col, line - 1, col) }],
	};
}

const plural = (n: number, word: string, many = `${word}s`) => `${n} ${n === 1 ? word : many}`;

// ------------------------------------------------------------------ what it talks to
type SNode =
	| { type: 'category'; name: string; groups: ServiceGroup[] }
	| { type: 'service'; group: ServiceGroup }
	| { type: 'file'; group: ServiceGroup; file: string; sites: Located<CallSite>[] }
	| { type: 'site'; site: Located<CallSite> }
	| { type: 'unchecked' }
	| { type: 'uncheckedPkg'; name: string; calls: number };

export class ServicesTree implements vscode.TreeDataProvider<SNode> {
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChangeTreeData = this.changed.event;
	showSetup = true;
	byCategory = false;
	view?: vscode.TreeView<SNode>;

	constructor(private readonly model: Model, private readonly root: string) {
		model.onDidChange(() => this.refresh());
	}

	groups(): ServiceGroup[] {
		return this.model.services(this.showSetup, this.model.filter);
	}

	refresh(): void {
		this.changed.fire();
		if (!this.view) {
			return;
		}
		const all = this.model.services(this.showSetup);
		const named = all.filter(g => g.named);
		const other = all.length - named.length;
		if (this.model.scanning && all.length === 0) {
			this.view.message = 'Scanning for network calls…';
		} else if (all.length === 0) {
			this.view.message = this.model.unchecked.length
				? 'No network calls found yet: some packages are not installed, so they could not be checked (see below).'
				: 'No outbound network calls found in this project.';
		} else {
			let msg = `This project talks to ${plural(named.length, 'named destination')}`;
			if (other) {
				msg += `, plus ${other} whose address comes from configuration or is built at runtime`;
			}
			msg += '.';
			if (this.model.unchecked.length) {
				msg += ` ${plural(this.model.unchecked.length, 'package')} could not be checked.`;
			}
			if (this.model.filter) {
				msg = `Filter "${this.model.filter}": ${this.groups().length} of ${all.length} shown. ` + msg;
			}
			const progress = this.model.downloading ? 'Downloading package source to check the rest… ' : this.model.scanning ? 'Scanning… ' : '';
			this.view.message = progress + msg;
		}
		this.view.description = this.model.stats ? `${this.model.stats.files} files · ${this.model.stats.ms} ms` : undefined;
	}

	getChildren(n?: SNode): SNode[] {
		if (!n) {
			const groups = this.groups();
			const out: SNode[] = [];
			if (this.byCategory) {
				const cats = new Map<string, ServiceGroup[]>();
				for (const g of groups) {
					cats.set(g.category, [...(cats.get(g.category) ?? []), g]);
				}
				const order = (c: string) => (CATEGORY_ORDER.indexOf(c) + CATEGORY_ORDER.length + 1) % (CATEGORY_ORDER.length + 1);
				out.push(...[...cats.entries()].sort(([a], [b]) => order(a) - order(b))
					.map(([name, gs]): SNode => ({ type: 'category', name, groups: gs })));
			} else {
				out.push(...groups.map((group): SNode => ({ type: 'service', group })));
			}
			if (this.model.unchecked.length && !this.model.filter) {
				out.push({ type: 'unchecked' });
			}
			return out;
		}
		if (n.type === 'category') {
			return n.groups.map(group => ({ type: 'service', group }));
		}
		if (n.type === 'service') {
			const byFile = new Map<string, Located<CallSite>[]>();
			for (const s of n.group.sites) {
				byFile.set(s.file, [...(byFile.get(s.file) ?? []), s]);
			}
			return [...byFile.entries()].map(([file, sites]) => ({ type: 'file', group: n.group, file, sites }));
		}
		if (n.type === 'file') {
			return n.sites.map(site => ({ type: 'site', site }));
		}
		if (n.type === 'unchecked') {
			return this.model.unchecked.map(u => ({ type: 'uncheckedPkg', name: u.name, calls: u.calls }));
		}
		return [];
	}

	getTreeItem(n: SNode): vscode.TreeItem {
		if (n.type === 'category') {
			const item = new vscode.TreeItem(CATEGORY_TITLES[n.name] ?? n.name, vscode.TreeItemCollapsibleState.Expanded);
			item.description = `${n.groups.length}`;
			item.iconPath = new vscode.ThemeIcon(CATEGORY_ICONS[n.name] ?? 'plug');
			item.tooltip = CATEGORY_TEXT[n.name];
			return item;
		}
		if (n.type === 'service') {
			const g = n.group;
			const files = plural(g.files.length, 'file');
			const item = new vscode.TreeItem(g.name, vscode.TreeItemCollapsibleState.Collapsed);
			const kind = this.byCategory ? '' : `${g.category} · `;
			// "0 calls" reads like an error: say what was actually found
			item.description = g.calls > 0 ? `${kind}${plural(g.calls, 'call')} in ${files}` : `${kind}set up in ${files}`;
			item.iconPath = new vscode.ThemeIcon(CATEGORY_ICONS[g.category] ?? 'plug');
			const tip = new vscode.MarkdownString(`**${g.name}** · ${g.category}\n\n${g.about}\n\n`);
			if (g.hosts.length) {
				tip.appendMarkdown(`Connects to ${g.hosts.map(h => `\`${h}\``).join(', ')}\n\n`);
			}
			if (g.homepage) {
				tip.appendMarkdown(`[${g.homepage}](${g.homepage})\n\n`);
			}
			tip.appendMarkdown(`${files}, ${plural(g.sites.length, 'place')} in the code. Right-click for its page.`);
			item.tooltip = tip;
			item.contextValue = 'service';
			return item;
		}
		if (n.type === 'file') {
			const item = new vscode.TreeItem(path.basename(n.file), vscode.TreeItemCollapsibleState.Collapsed);
			item.description = `${path.dirname(n.file)} · ${n.sites.length}`;
			item.resourceUri = vscode.Uri.file(path.join(this.root, n.file));
			item.iconPath = vscode.ThemeIcon.File;
			return item;
		}
		if (n.type === 'unchecked') {
			const u = this.model.unchecked;
			const item = new vscode.TreeItem(`Not checked: ${plural(u.length, 'package')}`, vscode.TreeItemCollapsibleState.Collapsed);
			item.description = 'not installed';
			item.iconPath = new vscode.ThemeIcon('warning', new vscode.ThemeColor('list.warningForeground'));
			item.tooltip = new vscode.MarkdownString('These packages are imported but their source is not on disk, so EgressLens could not '
				+ 'tell whether they talk to the network.\n\nInstall the dependencies, or let EgressLens download the source to read it '
				+ '(nothing is installed or run). Right-click for both.');
			item.contextValue = 'unchecked';
			return item;
		}
		if (n.type === 'uncheckedPkg') {
			const item = new vscode.TreeItem(n.name);
			item.description = `used in ${plural(n.calls, 'place')}`;
			item.iconPath = new vscode.ThemeIcon('package');
			item.contextValue = 'unchecked';
			return item;
		}
		const { file, item: c } = n.site;
		const short = shortSymbol(c.symbol, 2);
		const item = new vscode.TreeItem(short);
		const where = c.function === '<module>' ? 'module level' : `in ${c.function}`;
		item.description = `line ${c.line} · ${where}`;
		item.iconPath = new vscode.ThemeIcon(c.kind === 'call' ? 'arrow-right' : 'gear');
		item.tooltip = new vscode.MarkdownString(
			`**${c.kind === 'call' ? 'Talks to' : 'Sets up a client for'} ${c.service}**\n\n` +
			`\`${shownSymbol(c.symbol)}\` at ${file}:${c.line}\n\n_${VIA_TEXT[c.via] ?? c.via}_`);
		item.command = openAt(this.root, file, c.line, c.col);
		return item;
	}
}

// ------------------------------------------------------------------ needed to run locally
type ENode =
	| { type: 'group'; name: string; icon: string; tip: string; vars: EnvVar[]; collapsed: boolean }
	| { type: 'var'; v: EnvVar }
	| { type: 'read'; r: Located<{ line: number; function: string; via: string; default: boolean }> };


export class EnvTree implements vscode.TreeDataProvider<ENode> {
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChangeTreeData = this.changed.event;
	view?: vscode.TreeView<ENode>;

	constructor(private readonly model: Model, private readonly root: string) {
		model.onDidChange(() => {
			this.changed.fire();
			if (!this.view) {
				return;
			}
			const vars = model.envVars();
			if (!vars.length) {
				this.view.message = undefined;
				return;
			}
			const must = vars.filter(mustSet);
			const undocumented = must.filter(v => v.documented === false).length;
			const flags = vars.filter(v => v.kind === 'flag').length;
			let msg = must.length
				? `${plural(must.length, 'key or address', 'keys and addresses')} must be set to run everything.`
				: 'No keys or addresses must be set: every one the code reads has a default.';
			if (flags) {
				msg += flags === 1 ? ' 1 switch or tuning setting is optional.' : ` ${flags} switches and tuning settings are optional.`;
			}
			if (model.documented && undocumented) {
				msg += ` ${undocumented} of those aren't in .env.example.`;
			} else if (!model.documented) {
				msg += ' This project has no .env.example to copy from.';
			}
			this.view.message = msg;
		});
	}

	getChildren(n?: ENode): ENode[] {
		if (!n) {
			const vars = this.model.envVars();
			const byService = new Map<string, EnvVar[]>();
			const byKind = new Map<string, EnvVar[]>();
			for (const v of vars) {
				if (v.service) {
					byService.set(v.service, [...(byService.get(v.service) ?? []), v]);
				} else {
					// what you must set first; switches, tuning and settings with defaults last
					const k = mustSet(v) ? v.kind : v.kind === 'flag' ? 'flag' : 'setting';
					byKind.set(k, [...(byKind.get(k) ?? []), v]);
				}
			}
			const nodes: ENode[] = [...byService.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([name, vs]) => ({
				type: 'group', name, icon: 'key', vars: vs, collapsed: false,
				tip: `Keys and settings for ${name}: named after it, or passed straight into its client.`,
			}));
			const KINDS: { kind: string; title: string; icon: string; tip: string; collapsed: (n: number) => boolean }[] = [
				{ kind: 'secret', title: 'Other secrets without a default', icon: 'warning', tip: 'Credentials the code reads with no fallback: get them from a maintainer.', collapsed: n => n > 15 },
				{ kind: 'address', title: 'Other addresses without a default', icon: 'globe', tip: 'Where things are: URLs, hosts, databases, buckets.', collapsed: n => n > 15 },
				{ kind: 'flag', title: ENV_KIND_TITLES.flag, icon: 'settings', tip: 'Feature switches, limits and log levels: optional to get started.', collapsed: () => true },
				{ kind: 'setting', title: 'Other settings', icon: 'settings-gear', tip: 'Settings with a default, or that are neither keys nor addresses.', collapsed: () => true },
			];
			for (const k of KINDS) {
				const vs = byKind.get(k.kind);
				if (vs?.length) {
					nodes.push({ type: 'group', name: k.title, icon: k.icon, vars: vs, collapsed: k.collapsed(vs.length), tip: k.tip });
				}
			}
			return nodes;
		}
		if (n.type === 'group') {
			return n.vars.map(v => ({ type: 'var', v }));
		}
		if (n.type === 'var') {
			return n.v.reads.map(r => ({ type: 'read', r }));
		}
		return [];
	}

	getTreeItem(n: ENode): vscode.TreeItem {
		if (n.type === 'group') {
			const item = new vscode.TreeItem(n.name, n.collapsed ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.Expanded);
			item.description = `${n.vars.length}`;
			item.iconPath = new vscode.ThemeIcon(n.icon);
			item.tooltip = n.tip;
			return item;
		}
		if (n.type === 'var') {
			const v = n.v;
			const item = new vscode.TreeItem(v.name, vscode.TreeItemCollapsibleState.Collapsed);
			const bits = [ENV_KIND_LABEL[v.kind], v.required ? 'no default' : 'has default'];
			if (v.documented === false) {
				bits.push('not in .env.example');
			}
			item.description = bits.join(' · ');
			item.iconPath = new vscode.ThemeIcon(v.required ? 'circle-filled' : 'circle-outline',
				v.required && v.documented === false ? new vscode.ThemeColor('list.warningForeground') : undefined);
			const tip = new vscode.MarkdownString(`**${v.name}**\n\n`);
			tip.appendMarkdown(v.required ? 'Read without a fallback: set it to run the code that uses it.\n\n'
				: 'The code has a default, so it is optional to get started.\n\n');
			if (v.reason) {
				tip.appendMarkdown(`Linked to **${v.service}**: ${v.reason}.\n\n`);
			}
			if (v.documented !== undefined) {
				tip.appendMarkdown(v.documented ? 'Listed in .env.example.' : 'Not listed in .env.example: ask a maintainer or read the code.');
			}
			tip.appendMarkdown(`\n\nRead in ${plural(v.reads.length, 'place')}.`);
			item.tooltip = tip;
			return item;
		}
		const { file, item: r } = n.r;
		const item = new vscode.TreeItem(`${path.basename(file)}:${r.line}`);
		item.description = `${r.function === '<module>' ? 'module level' : r.function}${r.default ? ' · has default' : ''}`;
		item.tooltip = `${file}:${r.line} via ${r.via}`;
		item.command = openAt(this.root, file, r.line);
		return item;
	}
}

// ------------------------------------------------------------------ inline labels
export class Lenses implements vscode.CodeLensProvider {
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChangeCodeLenses = this.changed.event;

	constructor(private readonly model: Model, private readonly root: string) {
		model.onDidChange(() => this.changed.fire());
	}

	provideCodeLenses(doc: vscode.TextDocument): vscode.CodeLens[] {
		if (!vscode.workspace.getConfiguration('egresslens').get<boolean>('codeLens')) {
			return [];
		}
		const rel = path.relative(this.root, doc.uri.fsPath).split(path.sep).join('/');
		const f = this.model.file(rel);
		if (!f) {
			return [];
		}
		return this.model.callsIn(f.path).map(c => {
			const range = new vscode.Range(c.line - 1, 0, c.line - 1, 0);
			const verb = c.kind === 'call' ? '→' : '⚙ client for';
			const title = c.category === RUNTIME ? '→ network call · address decided at runtime'
				: c.category === CONFIG ? `→ address from ${c.service}${c.package ? ` · via ${c.package}` : ''}`
					: `${verb} ${c.service}${c.category === PACKAGE ? '' : ` · ${c.category}`}`;
			return new vscode.CodeLens(range, { title, command: 'egresslens.showService', arguments: [c.service] });
		});
	}
}

