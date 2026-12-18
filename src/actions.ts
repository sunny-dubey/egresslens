// What to do about packages EgressLens couldn't check: install them, or let EgressLens read their source.
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { Model } from './model';

/**
 * True if this project's ecosystems have somewhere installed packages live: node_modules for JS, a Python environment
 * (the site-packages folders the core read, inside the project or the one selected in VS Code). Go uses a shared cache.
 */
export function areDepsInstalled(root: string, manifests: string[], pythonSites: string[]): boolean {
	const has = (f: string) => manifests.includes(f) || fs.existsSync(path.join(root, f));
	if (has('package.json') && !fs.existsSync(path.join(root, 'node_modules'))) {
		return false;
	}
	if ((has('requirements.txt') || has('Pipfile') || has('uv.lock') || has('poetry.lock') || has('pyproject.toml')) && !pythonSites.length) {
		return false;
	}
	return true;
}

/**
 * The usual install command for each dependency file at the project root. Typed into a terminal, never run:
 * installing runs the project's own scripts, so the newcomer reads it and presses Enter themselves.
 */
export function installCommands(root: string, manifests: string[]): { label: string; command: string }[] {
	const has = (f: string) => manifests.includes(f) || fs.existsSync(path.join(root, f));
	const win = process.platform === 'win32';
	const out: { label: string; command: string }[] = [];
	if (has('package.json')) {
		const cmd = has('pnpm-lock.yaml') ? 'pnpm install' : has('yarn.lock') ? 'yarn install' : has('bun.lockb') || has('bun.lock') ? 'bun install'
			: has('package-lock.json') ? 'npm ci' : 'npm install';
		out.push({ label: `JavaScript: ${cmd}`, command: cmd });
	}
	if (has('uv.lock')) {
		out.push({ label: 'Python: uv sync', command: 'uv sync' });
	} else if (has('poetry.lock')) {
		out.push({ label: 'Python: poetry install', command: 'poetry install' });
	} else if (has('Pipfile')) {
		out.push({ label: 'Python: pipenv install', command: 'pipenv install' });
	} else if (has('requirements.txt') || has('pyproject.toml')) {
		const pip = win ? '.venv\\Scripts\\pip' : '.venv/bin/pip';
		const what = has('requirements.txt') ? '-r requirements.txt' : '-e .';
		out.push({ label: `Python: virtual environment + pip install ${what}`, command: `python3 -m venv .venv && ${pip} install ${what}` });
	}
	if (has('go.mod')) {
		out.push({ label: 'Go: go mod download', command: 'go mod download' });
	}
	return out;
}

export async function installDependencies(root: string, model: Model): Promise<void> {
	const options = installCommands(root, model.manifests);
	if (!options.length) {
		vscode.window.showInformationMessage('EgressLens: no package.json, requirements.txt, pyproject.toml or go.mod at the project root. '
			+ 'Install the dependencies the way the README says, then rescan.');
		return;
	}
	const pick = options.length === 1 ? options[0] : await vscode.window.showQuickPick(options, {
		placeHolder: 'Install which dependencies? The command is typed into a terminal for you to check and run.',
	});
	if (!pick) {
		return;
	}
	const term = vscode.window.createTerminal({ name: 'EgressLens: install', cwd: root });
	rescanWhenDone(term);
	term.show();
	term.sendText(pick.command, false);
	vscode.window.showInformationMessage(
		`EgressLens typed "${pick.command}" into the terminal. Press Enter there to run it. `
		+ 'When it finishes, EgressLens rescans; if it doesn\'t, click Rescan.', 'Rescan')
		.then(a => a && vscode.commands.executeCommand('egresslens.scan'));
}

/**
 * Rescan once the first command run in this terminal ends: right away if it succeeded, after asking if it failed.
 * This needs VS Code's shell integration to report the command's end; where the shell doesn't support it, nothing
 * happens and the Rescan button in the message is the way.
 */
function rescanWhenDone(term: vscode.Terminal): void {
	const subs: vscode.Disposable[] = [];
	const done = () => subs.forEach(s => s.dispose());
	subs.push(
		vscode.window.onDidEndTerminalShellExecution(e => {
			if (e.terminal !== term) {
				return;
			}
			done();
			if (e.exitCode === 0) {
				vscode.commands.executeCommand('egresslens.scan');
			} else {
				const how = e.exitCode === undefined ? 'ended' : `failed (exit code ${e.exitCode})`;
				vscode.window.showWarningMessage(`EgressLens: the install command ${how}. Check the terminal, then rescan.`, 'Rescan')
					.then(a => a && vscode.commands.executeCommand('egresslens.scan'));
			}
		}),
		vscode.window.onDidCloseTerminal(t => t === term && done()),
	);
}

const FETCH_CONSENT = 'egresslens.fetchConsent';

/**
 * Whether to download package source for this scan. Only in a trusted workspace, and only with the user's own
 * consent: given in the prompt below (kept in VS Code's workspace state, outside the repository) or in their own
 * user settings. A repository that commits "egresslens.fetchPackages": true doesn't count.
 */
export function fetchAllowed(context: vscode.ExtensionContext): boolean {
	if (!vscode.workspace.isTrusted) {
		return false;
	}
	const setting = vscode.workspace.getConfiguration('egresslens').inspect<boolean>('fetchPackages');
	if (setting?.globalValue === true) {
		return true;
	}
	return vscode.workspace.getConfiguration('egresslens').get<boolean>('fetchPackages') === true
		&& context.workspaceState.get<boolean>(FETCH_CONSENT) === true;
}

/** Turn on reading downloaded package source (from npm, PyPI, the Go proxy), for this workspace, and rescan. */
export async function enableFetch(context: vscode.ExtensionContext): Promise<void> {
	if (!vscode.workspace.isTrusted) {
		vscode.window.showWarningMessage('EgressLens only downloads packages in a trusted workspace.');
		return;
	}
	const ok = await vscode.window.showInformationMessage(
		'Download the source of packages that are not installed, to check them? EgressLens fetches them from the public '
		+ 'registry (npm, PyPI, the Go module proxy) into its own cache. Nothing is installed or run.',
		{ modal: true }, 'Download and check');
	if (!ok) {
		return;
	}
	await context.workspaceState.update(FETCH_CONSENT, true);
	await vscode.workspace.getConfiguration('egresslens').update('fetchPackages', true, vscode.ConfigurationTarget.Workspace);
	await vscode.commands.executeCommand('egresslens.scan');
}
