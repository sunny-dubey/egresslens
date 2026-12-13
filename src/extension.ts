// EgressLens: what does this codebase talk to over the network, where, and what do I need to run it?
import * as path from 'path';
import * as vscode from 'vscode';
import { CallSite, Model } from './model';
import { onboardingNotes } from './notes';
import { findBinary, Scanner } from './scanner';
import { EnvTree, Lenses, ServicesTree } from './views';

const SCANNED = /\.(py|js|jsx|mjs|cjs|ts|tsx|mts|cts|go)$/;

/** Returned for integration tests; not a public API. */
export interface TestApi { model: Model; scanner: Scanner; services: ServicesTree; env: EnvTree; notes: () => string }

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
	status.command = 'workbench.view.extension.egresslens';
	model.onDidChange(() => {
		const known = model.services().filter(g => g.known).length;
		status.text = model.scanning ? '$(sync~spin) EgressLens' : `$(globe) ${known} service${known === 1 ? '' : 's'}`;
		status.tooltip = 'External services this project talks to (EgressLens)';
		status.show();
	});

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
		vscode.commands.registerCommand('egresslens.explain', (c: CallSite) => {
			vscode.window.showInformationMessage(`${c.service}: ${c.about}`, { detail: `${c.symbol} (${c.via})`, modal: false });
		}),
		// keep results fresh as the newcomer edits: rescan only the saved file
		vscode.workspace.onDidSaveTextDocument(doc => {
			const rel = path.relative(root, doc.uri.fsPath);
			if (!rel.startsWith('..') && SCANNED.test(rel)) {
				scanner.scanFiles([rel.split(path.sep).join('/')]);
			}
		}),
		vscode.workspace.onDidChangeConfiguration(e => {
			if (e.affectsConfiguration('egresslens.includeTests')) {
				scanner.scanAll();
			}
		}),
	);
	const first = scanner.scanAll();
	const api: TestApi = { model, scanner, services, env, notes: () => onboardingNotes(model, folder.name) };
	void first;
	return api;
}

export function deactivate(): void { /* disposables handle cleanup */ }
