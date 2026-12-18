// The Python environment VS Code already chose for this folder, from the Python extension if it's installed.
// Nothing is run: the site-packages folder is found by looking at the environment's folders on disk.
import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';

/** The parts of the Python extension's API (ms-python.python) used here. */
interface PythonApi {
	ready?: Promise<void>;
	environments: {
		getActiveEnvironmentPath(resource?: vscode.Uri): { id: string; path: string };
		resolveEnvironment(env: { id: string; path: string } | string): Promise<ResolvedEnv | undefined>;
		onDidChangeActiveEnvironmentPath: vscode.Event<unknown>;
	};
}

interface ResolvedEnv {
	executable: { sysPrefix: string };
	environment?: { type?: string; name?: string };
	version?: { major: number; minor: number; micro: number };
}

/** The environment the Python extension has selected (by the user, or automatically when the folder opened). */
export interface ActiveEnv {
	/** the environment's folder (sys.prefix) */
	prefix: string;
	/** its site-packages folder, if one was found */
	site?: string;
	/** "Python 3.12.1", plus the environment's kind and name when the extension knows them */
	label: string;
}

const PYTHON_EXTENSION = 'ms-python.python';

export function hasPythonExtension(): boolean {
	return !!vscode.extensions.getExtension(PYTHON_EXTENSION);
}

async function api(): Promise<PythonApi | undefined> {
	const ext = vscode.extensions.getExtension<PythonApi>(PYTHON_EXTENSION);
	if (!ext) {
		return undefined;
	}
	try {
		const exports = ext.isActive ? ext.exports : await ext.activate();
		await exports?.ready;
		return exports?.environments ? exports : undefined;
	} catch {
		return undefined;
	}
}

/** The active environment for this folder, or undefined when there's no Python extension or it has none selected. */
export async function activeEnvironment(folder: vscode.Uri): Promise<ActiveEnv | undefined> {
	const py = await api();
	if (!py) {
		return undefined;
	}
	try {
		const env = await py.environments.resolveEnvironment(py.environments.getActiveEnvironmentPath(folder));
		const prefix = env?.executable.sysPrefix;
		if (!env || !prefix) {
			return undefined;
		}
		const v = env.version;
		const version = v ? `Python ${v.major}.${v.minor}.${v.micro}` : 'Python';
		const kind = [env.environment?.type, env.environment?.name].filter(Boolean).join(' ');
		return { prefix, site: sitePackages(prefix, v ? `${v.major}.${v.minor}` : undefined), label: kind ? `${version}, ${kind}` : version };
	} catch {
		return undefined;
	}
}

/** Calls back when the user (or the Python extension) switches this workspace's environment. */
export async function onEnvironmentChange(listener: () => void): Promise<vscode.Disposable | undefined> {
	const py = await api();
	return py?.environments.onDidChangeActiveEnvironmentPath(() => listener());
}

/**
 * Where an environment keeps its packages: <prefix>\Lib\site-packages on Windows, <prefix>/lib/pythonX.Y/site-packages
 * elsewhere. The interpreter's own version wins; otherwise the highest version folder, so the choice never depends on
 * directory listing order.
 */
export function sitePackages(prefix: string, version?: string): string | undefined {
	const win = path.join(prefix, 'Lib', 'site-packages');
	if (process.platform === 'win32' && fs.existsSync(win)) {
		return win;
	}
	const lib = path.join(prefix, 'lib');
	if (version) {
		const exact = path.join(lib, `python${version}`, 'site-packages');
		if (fs.existsSync(exact)) {
			return exact;
		}
	}
	let dirs: string[] = [];
	try {
		dirs = fs.readdirSync(lib).filter(d => /^python\d+\.\d+t?$/.test(d));
	} catch {
		return fs.existsSync(win) ? win : undefined;
	}
	const num = (d: string) => d.slice(6).replace(/t$/, '').split('.').map(Number);
	dirs.sort((a, b) => num(b)[0] - num(a)[0] || num(b)[1] - num(a)[1] || a.localeCompare(b));
	return dirs.map(d => path.join(lib, d, 'site-packages')).find(p => fs.existsSync(p));
}

/**
 * The environment folder a site-packages folder belongs to, as a newcomer would recognise it: relative to the project
 * (".venv"), or with the home folder shortened ("~/Library/Caches/pypoetry/virtualenvs/app-x1y2").
 */
export function environmentFolder(site: string, root: string): string {
	const parts = site.split(/[\\/]/);
	const i = parts.findIndex(p => /^lib(64)?$/i.test(p));
	const prefix = i > 0 && parts[parts.length - 1] === 'site-packages' ? parts.slice(0, i).join(path.sep) : site;
	const rel = path.relative(root, prefix);
	if (rel && !rel.startsWith('..') && !path.isAbsolute(rel)) {
		return rel;
	}
	const home = process.env.HOME || process.env.USERPROFILE;
	return home && (prefix === home || prefix.startsWith(home + path.sep)) ? '~' + prefix.slice(home.length) : prefix;
}
