// Sidebar trees and inline labels, worded for someone who has never seen this codebase.
import * as path from 'path';
import * as vscode from 'vscode';
import { CallSite, EnvVar, Located, Model, ServiceGroup, UNKNOWN, UNLISTED } from './model';

const CATEGORY_ICONS: Record<string, string> = {
	'payments': 'credit-card', 'AI / LLM': 'sparkle', 'vector database': 'database', 'database': 'database',
	'cache / queue': 'layers', 'search': 'search', 'storage': 'archive', 'cloud': 'cloud', 'email': 'mail',
	'messaging': 'comment-discussion', 'auth': 'key', 'monitoring': 'pulse', 'analytics': 'graph',
	'marketing': 'megaphone', 'developer platform': 'github', 'commerce': 'tag', 'productivity': 'notebook',
	'web data': 'globe', 'social': 'person', 'HTTP API': 'globe', 'internal service': 'server', 'network client': 'question',
	[UNLISTED]: 'package',
};

const VIA_TEXT: Record<string, string> = {
	'package': 'recognised from the library it uses',
	'client argument': 'recognised from the client it creates',
	'URL argument': 'recognised from the URL it calls',
	'request object': 'recognised from the URL of the request it sends',
	'URL in function': 'probably: a URL for it appears in the same function',
	'URL literal': 'a URL for this service appears here; the call itself goes through other code',
	'unknown destination': 'the address is built at runtime (config, arguments), so the service is unknown',
	'dependency scan': 'this package is not in the catalog; EgressLens read its installed source and found it makes network calls',
};

function openAt(root: string, file: string, line: number, col = 0): vscode.Command {
	return {
		command: 'vscode.open', title: 'Open',
		arguments: [vscode.Uri.file(path.join(root, file)), { selection: new vscode.Range(line - 1, col, line - 1, col) }],
	};
}

// ------------------------------------------------------------------ external services
type SNode =
	| { type: 'category'; name: string; groups: ServiceGroup[] }
	| { type: 'service'; group: ServiceGroup }
	| { type: 'file'; group: ServiceGroup; file: string; sites: Located<CallSite>[] }
	| { type: 'site'; site: Located<CallSite> };

export class ServicesTree implements vscode.TreeDataProvider<SNode> {
	private readonly changed = new vscode.EventEmitter<void>();
	readonly onDidChangeTreeData = this.changed.event;
	showSetup = true;
	byCategory = false;
	view?: vscode.TreeView<SNode>;

	constructor(private readonly model: Model, private readonly root: string) {
		model.onDidChange(() => this.refresh());
	}

	refresh(): void {
		this.changed.fire();
		if (!this.view) {
			return;
		}
		const groups = this.model.services(this.showSetup);
		const known = groups.filter(g => g.known);
		const unknown = groups.find(g => g.name === UNKNOWN);
		if (this.model.scanning && groups.length === 0) {
			this.view.message = 'Scanning for network calls…';
		} else if (groups.length === 0) {
			this.view.message = 'No outbound network calls found in this project.';
		} else {
			const hosts = groups.filter(g => !g.known && g.name !== UNKNOWN).length;
			const parts = [`This project talks to ${known.length} external service${known.length === 1 ? '' : 's'}`];
			if (hosts) {
				parts.push(`${hosts} other HTTP host${hosts === 1 ? '' : 's'}`);
			}
			let msg = parts.join(' and ') + '.';
			if (unknown) {
				msg += ` ${unknown.sites.length} more call${unknown.sites.length === 1 ? '' : 's'} go to addresses decided at runtime.`;
			}
			const unchecked = this.model.unchecked;
			if (unchecked.length) {
				const names = unchecked.slice(0, 3).map(u => u.name).join(', ');
				msg += ` ${unchecked.length} package${unchecked.length === 1 ? '' : 's'} couldn't be checked because ${unchecked.length === 1 ? "it isn't" : "they aren't"} installed (${names}${unchecked.length > 3 ? ', …' : ''}).`;
			}
			this.view.message = (this.model.scanning ? 'Scanning… ' : '') + msg;
		}
		this.view.description = this.model.stats ? `${this.model.stats.files} files · ${this.model.stats.ms} ms` : undefined;
	}

	getChildren(n?: SNode): SNode[] {
		if (!n) {
			const groups = this.model.services(this.showSetup);
			if (this.byCategory) {
				const cats = new Map<string, ServiceGroup[]>();
				for (const g of groups) {
					cats.set(g.category, [...(cats.get(g.category) ?? []), g]);
				}
				return [...cats.entries()].map(([name, gs]) => ({ type: 'category', name, groups: gs }));
			}
			return groups.map(group => ({ type: 'service', group }));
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
		return [];
	}

	getTreeItem(n: SNode): vscode.TreeItem {
		if (n.type === 'category') {
			const item = new vscode.TreeItem(n.name, vscode.TreeItemCollapsibleState.Expanded);
			item.description = n.groups.map(g => g.name).join(', ');
			item.iconPath = new vscode.ThemeIcon(CATEGORY_ICONS[n.name] ?? 'plug');
			return item;
		}
		if (n.type === 'service') {
			const g = n.group;
			const files = `${g.files.length} file${g.files.length === 1 ? '' : 's'}`;
			const item = new vscode.TreeItem(g.name, vscode.TreeItemCollapsibleState.Collapsed);
			// "0 calls" reads like an error: say what was actually found
			item.description = g.calls > 0
				? `${this.byCategory ? '' : g.category + ' · '}${g.calls} call${g.calls === 1 ? '' : 's'} in ${files}`
				: `${this.byCategory ? '' : g.category + ' · '}set up or mentioned in ${files}`;
			item.iconPath = new vscode.ThemeIcon(CATEGORY_ICONS[g.category] ?? 'plug');
			item.tooltip = new vscode.MarkdownString(`**${g.name}**: ${g.about}\n\n${g.files.length} file(s), ${g.sites.length} place(s) in the code.`);
			return item;
		}
		if (n.type === 'file') {
			const item = new vscode.TreeItem(path.basename(n.file), vscode.TreeItemCollapsibleState.Collapsed);
			item.description = `${path.dirname(n.file)} · ${n.sites.length}`;
			item.resourceUri = vscode.Uri.file(path.join(this.root, n.file));
			item.iconPath = vscode.ThemeIcon.File;
			return item;
		}
		const { file, item: c } = n.site;
		const short = c.symbol.startsWith('<url') ? c.symbol.slice(5, -1) : c.symbol.split(/[./]/).slice(-2).join('.');
		const item = new vscode.TreeItem(short);
		const where = c.function === '<module>' ? 'module level' : `in ${c.function}`;
		item.description = `line ${c.line} · ${where}`;
		item.iconPath = new vscode.ThemeIcon(c.kind === 'call' ? 'arrow-right' : c.kind === 'client setup' ? 'gear' : 'link');
		item.tooltip = new vscode.MarkdownString(
			`**${c.kind === 'call' ? 'Calls' : c.kind === 'client setup' ? 'Sets up a client for' : 'Refers to'} ${c.service}**\n\n` +
			`\`${c.symbol}\` at ${file}:${c.line}\n\n_${VIA_TEXT[c.via] ?? c.via}_`);
		item.command = openAt(this.root, file, c.line, c.col);
		return item;
	}
}

// ------------------------------------------------------------------ needed to run locally
type ENode =
	| { type: 'group'; name: string; icon: string; tip: string; vars: EnvVar[]; collapsed: boolean }
	| { type: 'var'; v: EnvVar }
	| { type: 'read'; r: Located<{ line: number; function: string; via: string; default: boolean }> };

const OTHER_REQUIRED = 'Other settings without a default';
const OTHER_OPTIONAL = 'Other settings with a default';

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
			const keys = vars.filter(v => v.service).length;
			const required = vars.filter(v => v.required).length;
			const undocumented = vars.filter(v => v.documented === false && v.required).length;
			let msg = `${keys} key${keys === 1 ? '' : 's'} for external services; ${required} of ${vars.length} variables have no default in the code.`;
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
			const otherReq: EnvVar[] = [];
			const otherOpt: EnvVar[] = [];
			for (const v of vars) {
				if (v.service) {
					byService.set(v.service, [...(byService.get(v.service) ?? []), v]);
				} else if (v.required) {
					otherReq.push(v);
				} else {
					otherOpt.push(v);
				}
			}
			const nodes: ENode[] = [...byService.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([name, vs]) => ({
				type: 'group', name, icon: 'key', vars: vs, collapsed: false,
				tip: `Keys and settings for ${name}: named after it, or passed straight into its client.`,
			}));
			if (otherReq.length) {
				nodes.push({ type: 'group', name: OTHER_REQUIRED, icon: 'warning', vars: otherReq, collapsed: otherReq.length > 15,
					tip: 'Read without a fallback: the code expects these to be set.' });
			}
			if (otherOpt.length) {
				nodes.push({ type: 'group', name: OTHER_OPTIONAL, icon: 'settings-gear', vars: otherOpt, collapsed: true,
					tip: 'The code supplies a default, so you can skip these to get started.' });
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
			const bits = [v.required ? 'no default' : 'has default'];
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
			tip.appendMarkdown(`\n\nRead in ${v.reads.length} place${v.reads.length === 1 ? '' : 's'}.`);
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
		return f.calls.map(c => {
			const range = new vscode.Range(c.line - 1, 0, c.line - 1, 0);
			const verb = c.kind === 'call' ? '→' : c.kind === 'client setup' ? '⚙ client for' : '🔗';
			const title = c.service === UNKNOWN ? '→ network call (address decided at runtime)' : `${verb} ${c.service} · ${c.category}`;
			return new vscode.CodeLens(range, { title, command: 'egresslens.explain', arguments: [c] });
		});
	}
}
