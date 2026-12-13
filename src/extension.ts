// EgressLens: what does this codebase talk to over the network, where, and what do I need to run it?
import * as path from 'path';
import * as vscode from 'vscode';
import { enableFetch, installDependencies } from './actions';
import { Advisor } from './advisor';
import { brief } from './insight';
import { Model, ServiceGroup } from './model';
import { onboardingNotes } from './notes';
import { Overview } from './overview';
import { findBinary, Scanner } from './scanner';
import { EnvTree, Lenses, ServicesTree } from './views';

const SCANNED = /\.(py|js|jsx|mjs|cjs|ts|tsx|mts|cts|go)$/;

/** Returned for integration tests; not a public API. */
export interface TestApi { model: Model; scanner: Scanner; services: ServicesTree; env: EnvTree; notes: () => string; brief: () => string }

export async function activate(context: vscode.ExtensionContext): Promise<TestApi | undefined> {
	const folder = vscode.workspace.workspaceFolders?.[0];
	if (!folder) {
		return undefined;
	}
	const root = folder.uri.fsPath;
	const log = vscode.window.createOutputChannel('EgressLens');
	const binary = findBinary(context);
	if (!binary) {
		vscode.window.showErrorMessage('EgressLens: the scanner binary is missing from this installation.');
		return undefined;
	}
	const storage = context.storageUri ?? context.globalStorageUri;
	await vscode.workspace.fs.createDirectory(storage);
	const model = new Model();
	const scanner = new Scanner(binary, root, path.join(storage.fsPath, 'scan-cache.json'), model, log);

	const services = new ServicesTree(model, root);
	services.view = vscode.window.createTreeView('egresslens.services', { treeDataProvider: services, showCollapseAll: true });
	const env = new EnvTree(model, root);
	env.view = vscode.window.createTreeView('egresslens.env', { treeDataProvider: env, showCollapseAll: true });

	const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
	status.command = 'egresslens.overview';
	model.onDidChange(() => {
		const named = model.services().filter(g => g.named).length;
		status.text = model.scanning ? '$(sync~spin) EgressLens' : `$(globe) ${named} destination${named === 1 ? '' : 's'}`;
		status.tooltip = 'What this project talks to over the network: open the EgressLens overview';
		status.show();
	});
	const advisor = new Advisor(context, log);
	Overview.advisor = advisor;
	const overview = (service?: string) => Overview.show(model, root, folder.name, service);
	const setFilter = (q: string) => {
		model.filter = q;
		void vscode.commands.executeCommand('setContext', 'egresslens.filtered', !!q);
		services.refresh();
	};

	// which variables the project documents: only example/template files, never a real .env with secrets
	const loadDocumented = async () => {
		const files = await vscode.workspace.findFiles(
			'{**/.env.example,**/.env.sample,**/.env.template,**/.env.dist,**/example.env,**/sample.env,**/env.example,**/.env.local.example}',
			'**/node_modules/**', 20);
		if (!files.length) {
			model.documented = undefined;
			return;
		}
		const names = new Set<string>();
		for (const f of files) {
			const text = new TextDecoder().decode(await vscode.workspace.fs.readFile(f));
			for (const m of text.matchAll(/^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=/gm)) {
				names.add(m[1]);
			}
		}
		model.documented = names;
		model.notify();
	};
	await loadDocumented();
	const exampleWatcher = vscode.workspace.createFileSystemWatcher('**/{.env.example,.env.sample,.env.template,.env.dist,example.env,sample.env,env.example}');
	exampleWatcher.onDidChange(loadDocumented);
	exampleWatcher.onDidCreate(loadDocumented);
	exampleWatcher.onDidDelete(loadDocumented);

	context.subscriptions.push(
		log, services.view, env.view, status, scanner, exampleWatcher,
		vscode.commands.registerCommand('egresslens.groupByCategory', () => {
			services.byCategory = !services.byCategory;
			services.refresh();
		}),
		vscode.languages.registerCodeLensProvider(
			[{ scheme: 'file', pattern: new vscode.RelativePattern(folder, '**/*.{py,js,jsx,mjs,cjs,ts,tsx,mts,cts,go}') }],
			new Lenses(model, root)),
		vscode.commands.registerCommand('egresslens.scan', () => scanner.scanAll()),
		vscode.commands.registerCommand('egresslens.toggleSetup', () => {
			services.showSetup = !services.showSetup;
			services.refresh();
			vscode.window.setStatusBarMessage(services.showSetup ? 'EgressLens: showing client setup lines' : 'EgressLens: showing calls only', 2500);
		}),
		vscode.commands.registerCommand('egresslens.copyNotes', async () => {
			const md = onboardingNotes(model, folder.name);
			await vscode.env.clipboard.writeText(md);
			const doc = await vscode.workspace.openTextDocument({ content: md, language: 'markdown' });
			await vscode.window.showTextDocument(doc, { preview: true });
			vscode.window.setStatusBarMessage('EgressLens: onboarding notes copied', 3000);
		}),
		vscode.commands.registerCommand('egresslens.overview', () => overview()),
		vscode.commands.registerCommand('egresslens.exportBrief', async () => {
			const doc = await vscode.workspace.openTextDocument({ content: brief(model, folder.name, advisor.advice()), language: 'markdown' });
			await vscode.window.showTextDocument(doc, { preview: false });
		}),
		vscode.commands.registerCommand('egresslens.askAdvisor', async () => {
			if (await advisor.ask(model)) {
				Overview.refresh();
				overview();
			}
		}),
		vscode.commands.registerCommand('egresslens.configureAdvisor', () => advisor.configure()),
		vscode.commands.registerCommand('egresslens.forgetAdvice', async () => {
			await advisor.forget();
			Overview.refresh();
		}),
		// from a CodeLens (a name) or the services view (a tree node)
		vscode.commands.registerCommand('egresslens.showService', (arg?: string | { group?: ServiceGroup }) => {
			const name = typeof arg === 'string' ? arg : arg?.group?.name;
			overview(name);
		}),
		vscode.commands.registerCommand('egresslens.filter', async () => {
			const q = await vscode.window.showInputBox({
				prompt: 'Show only services whose name, kind, package or file contains…',
				placeHolder: 'stripe, HTTP API, config, src/payments', value: model.filter,
			});
			if (q !== undefined) {
				setFilter(q);
			}
		}),
		vscode.commands.registerCommand('egresslens.clearFilter', () => setFilter('')),
		vscode.commands.registerCommand('egresslens.installDependencies', () => installDependencies(root, model)),
		vscode.commands.registerCommand('egresslens.fetchPackages', () => enableFetch()),
		// keep results fresh as the newcomer edits: rescan only the saved file
		vscode.workspace.onDidSaveTextDocument(doc => {
			const rel = path.relative(root, doc.uri.fsPath);
			if (!rel.startsWith('..') && SCANNED.test(rel)) {
				scanner.scanFiles([rel.split(path.sep).join('/')]);
			}
		}),
		vscode.workspace.onDidChangeConfiguration(e => {
			if (e.affectsConfiguration('egresslens.includeTests') || e.affectsConfiguration('egresslens.pythonSitePackages')) {
				scanner.scanAll();
			}
		}),
	);
	const first = scanner.scanAll();
	// the first time a project is opened, show what it talks to without being asked
	const welcomed = 'egresslens.welcomed';
	if (!context.workspaceState.get<boolean>(welcomed) && vscode.workspace.getConfiguration('egresslens').get<boolean>('openOverview', true)) {
		void first.then(() => {
			if (model.services().length || model.unchecked.length) {
				void context.workspaceState.update(welcomed, true);
				overview();
			}
		});
	}
	const api: TestApi = { model, scanner, services, env, notes: () => onboardingNotes(model, folder.name),
		brief: () => brief(model, folder.name, advisor.advice()) };
	return api;
}

export function deactivate(): void { /* disposables handle cleanup */ }
