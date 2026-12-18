// Runs the Rust core and streams its JSON-lines output into the model.
import { spawn } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import * as readline from 'readline';
import * as vscode from 'vscode';
import { DepsMessage, FileResult, Model } from './model';

const EXE = process.platform === 'win32' ? 'egresslens.exe' : 'egresslens';

/** The core binary: a configured path, the one bundled in the extension, or a local dev build. */
export function findBinary(context: vscode.ExtensionContext): string | undefined {
	// machine-scoped, and ignored in Restricted Mode: a repository's own settings never choose the program that runs
	const configured = vscode.workspace.isTrusted ? vscode.workspace.getConfiguration('egresslens').get<string>('binaryPath') : undefined;
	const candidates = [
		configured,
		context.asAbsolutePath(path.join('bin', EXE)),
		context.asAbsolutePath(path.join('core', 'target', 'release', EXE)),
	].filter((p): p is string => !!p);
	return candidates.find(p => fs.existsSync(p));
}

export class Scanner {
	private running: ReturnType<typeof spawn> | undefined;

	constructor(
		private readonly binary: string,
		private readonly root: string,
		private readonly cacheFile: string,
		private readonly model: Model,
		private readonly log: vscode.OutputChannel,
		private readonly fetchAllowed: () => boolean,
		/** site-packages of the environment the Python extension selected, if any */
		private readonly selectedSite: () => string | undefined = () => undefined,
	) {}

	/** The site-packages folder handed to the core: the user's own setting, else the selected environment's. */
	pythonSite(): { site: string; source: 'setting' | 'python extension' } | undefined {
		// a folder to read is the user's choice: ignored in Restricted Mode, like the setting itself
		if (!vscode.workspace.isTrusted) {
			return undefined;
		}
		const configured = vscode.workspace.getConfiguration('egresslens').get<string>('pythonSitePackages');
		if (configured) {
			return { site: configured, source: 'setting' };
		}
		const selected = this.selectedSite();
		return selected ? { site: selected, source: 'python extension' } : undefined;
	}

	/** Whole project. Results stream in, so the views fill up while a big repo is still scanning. */
	scanAll(): Promise<void> {
		this.running?.kill();
		this.model.clear();
		this.model.scanning = true;
		this.model.notify();
		return this.run([], () => { /* new results only add */ });
	}

	/** Just these files (after a save): drop their old results first, since only files with findings are reported. */
	scanFiles(rels: string[]): Promise<void> {
		for (const r of rels) {
			this.model.remove(r);
		}
		return this.run(rels.flatMap(r => ['--only', r]), () => undefined);
	}

	private run(extra: string[], _onStart: () => void): Promise<void> {
		const args = ['scan', this.root, '--cache', this.cacheFile, ...extra];
		const config = vscode.workspace.getConfiguration('egresslens');
		if (config.get<boolean>('includeTests')) {
			args.push('--tests');
		}
		const py = this.pythonSite();
		if (py) {
			args.push('--python-site', py.site);
		}
		// downloading package source to check it is opt-in (the user's own consent), and never in an untrusted workspace
		if (this.fetchAllowed()) {
			args.push('--fetch');
		}
		const started = Date.now();
		return new Promise(resolve => {
			const proc = spawn(this.binary, args, { stdio: ['ignore', 'pipe', 'pipe'] });
			if (extra.length === 0) {
				this.running = proc;
			}
			// a whole-project scan that a newer one replaced: its leftover output and its exit belong to no one
			const replaced = () => extra.length === 0 && this.running !== proc;
			let pending = false;
			const refresh = () => {
				if (!pending) {
					pending = true;
					setTimeout(() => { pending = false; this.model.notify(); }, 150);
				}
			};
			readline.createInterface({ input: proc.stdout! }).on('line', line => {
				if (replaced()) {
					return;
				}
				let msg: (FileResult & { type: string }) | { type: 'done'; files: number; parsed: number; ms: number; languages?: { name: string; files: number }[] };
				try {
					msg = JSON.parse(line);
				} catch {
					return;
				}
				if (msg.type === 'file') {
					this.model.set(msg as FileResult);
					refresh();
				} else if (msg.type === 'deps') {
					if (extra.length === 0) {
						this.model.setDeps(msg as unknown as DepsMessage);
					}
					refresh();
				} else if (msg.type === 'done' && extra.length === 0) {
					const d = msg as { files: number; parsed: number; ms: number; languages?: { name: string; files: number }[] };
					this.model.stats = { files: d.files, parsed: d.parsed, ms: d.ms, languages: d.languages };
					this.log.appendLine(`scanned ${d.files} files (${d.parsed} parsed) in ${d.ms} ms`);
				}
			});
			proc.stderr!.on('data', b => this.log.append(b.toString()));
			proc.on('error', err => {
				this.log.appendLine(`could not run ${this.binary}: ${err.message}`);
				vscode.window.showErrorMessage(`EgressLens couldn't start its scanner: ${err.message}`);
			});
			proc.on('close', () => {
				if (replaced()) {
					this.log.appendLine(`scan stopped after ${Date.now() - started} ms: a newer scan replaced it`);
					resolve();
					return;
				}
				if (extra.length === 0) {
					this.model.scanning = false;
					this.model.downloading = false;
					this.running = undefined;
				}
				this.log.appendLine(`scan finished in ${Date.now() - started} ms`);
				this.model.notify();
				resolve();
			});
		});
	}

	dispose(): void {
		this.running?.kill();
	}
}
