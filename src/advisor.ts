// The advisor: asks a language model about the project's stack: each service's role, alternatives, trade-offs.
// Opt-in, and only to an endpoint the user chose (any OpenAI-compatible API; a local Ollama keeps everything on the machine).
// What's sent is the stack summary below: names, versions, descriptions, the API calls used and counts. Never code, paths or keys.
import * as crypto from 'crypto';
import * as vscode from 'vscode';
import { Advice, stack, Stack } from './insight';
import { CONFIG, Model, RUNTIME } from './model';

const KEY = 'egresslens.advisor.key';
const ADVICE = 'egresslens.advice';
const CONSENT = 'egresslens.advisor.consented';
const OLLAMA = 'http://localhost:11434/v1';

export function fingerprint(s: Stack): string {
	const names = s.services.filter(x => x.kind !== CONFIG && x.kind !== RUNTIME).map(x => `${x.name}@${x.version ?? ''}`).sort();
	return crypto.createHash('sha1').update(names.join(',')).digest('hex').slice(0, 12);
}

/** What leaves the machine: the stack without file paths, folder names, keys or the project's name. */
export function payload(model: Model) {
	const s = stack(model, 'project');
	return {
		services: s.services.filter(x => x.kind !== CONFIG && x.kind !== RUNTIME).map(x => ({
			name: x.name, kind: x.kind, ecosystem: x.ecosystem, version: x.version, description: x.about, hosts: x.hosts.slice(0, 3),
			reached_through: x.through, calls: x.calls, files: x.files, reach: x.reach, operations_used: x.operations.slice(0, 6),
		})),
		possible_overlaps: s.overlaps.map(o => ({ members: o.members, kind: o.kind, evidence: o.reason })),
	};
}

const ABOUT = `You review the external services and network packages a codebase depends on, to help its developers decide what to keep, replace or merge.
The facts come from static analysis: what each service or package is, which of its API calls the code uses and how often, how many files use it, and overlaps the analysis noticed.
Base everything on these facts; don't invent usage. Reply with JSON only.`;

/** For a batch of services: each one's role and alternatives. */
export const SERVICES_PROMPT = `${ABOUT}
For each service given:
Keep every sentence short.
- "role": one sentence on what this project uses it for, judged from the operations it calls.
- "alternatives": up to 3 real, well-known alternatives that could do that job, open-source or self-hostable ones first when they exist. For each: "name", "why" (one sentence), "tradeoff" (one sentence). Use an empty list for general HTTP clients or when nothing sensible exists.
A service of kind "HTTP API" is the company or product behind that web address: suggest other services that do the same job, not HTTP libraries.
Shape: {"services": [{"name": "...", "role": "...", "alternatives": [{"name": "...", "why": "...", "tradeoff": "..."}]}]}`;

/** For the whole stack, briefly: the big picture. */
export const SUMMARY_PROMPT = `${ABOUT}
Given every service (name, kind, description, calls) and the overlaps found:
- "summary": 2-3 sentences on the stack as a whole.
- "notes": up to 5 concrete observations a developer could act on (overlapping providers, a heavy dependency used for one call, a widely spread SDK worth wrapping, ...).
Shape: {"summary": "...", "notes": ["..."]}`;

/** Batches small enough for a local model's context window. */
export function requests(data: ReturnType<typeof payload>, size = 4): { system: string; user: object }[] {
	const out: { system: string; user: object }[] = [{
		system: SUMMARY_PROMPT,
		user: {
			services: data.services.map(s => ({ name: s.name, kind: s.kind, description: s.description, calls: s.calls, files: s.files })),
			possible_overlaps: data.possible_overlaps,
		},
	}];
	for (let i = 0; i < data.services.length; i += size) {
		const batch = data.services.slice(i, i + size);
		const names = new Set(batch.map(s => s.name));
		out.push({
			system: SERVICES_PROMPT,
			user: { services: batch, possible_overlaps: data.possible_overlaps.filter(o => o.members.some(m => names.has(m))) },
		});
	}
	return out;
}

export class Advisor {
	constructor(private readonly context: vscode.ExtensionContext, private readonly log: vscode.OutputChannel) { }

	private get config() {
		const c = vscode.workspace.getConfiguration('egresslens.advisor');
		return { endpoint: (c.get<string>('endpoint') ?? '').replace(/\/+$/, ''), model: c.get<string>('model') ?? '' };
	}

	get configured(): boolean {
		const c = this.config;
		return !!c.endpoint && !!c.model;
	}

	advice(): Advice | undefined {
		return this.context.workspaceState.get<Advice>(ADVICE);
	}

	/** Pick an endpoint and model. A local Ollama is offered first because nothing leaves the machine. */
	async configure(): Promise<boolean> {
		const pick = await vscode.window.showQuickPick([
			{ label: '$(device-desktop) Local model with Ollama', description: OLLAMA, detail: 'Runs on this machine: nothing is sent anywhere.', id: 'ollama' },
			{ label: '$(globe) Another OpenAI-compatible endpoint', detail: 'A hosted API or your own server. The stack summary is sent to it.', id: 'custom' },
		], { title: 'EgressLens advisor: where should it ask?' });
		if (!pick) {
			return false;
		}
		let endpoint = OLLAMA;
		if (pick.id === 'custom') {
			const e = await vscode.window.showInputBox({
				title: 'Endpoint (OpenAI-compatible, up to /v1)', placeHolder: 'https://api.example.com/v1',
				value: this.config.endpoint || '', validateInput: v => /^https?:\/\/\S+$/.test(v.trim()) ? undefined : 'An http(s) URL',
			});
			if (!e) {
				return false;
			}
			endpoint = e.trim().replace(/\/+$/, '');
			const key = await vscode.window.showInputBox({ title: 'API key (stored in VS Code\'s secret storage; leave empty if none)', password: true });
			if (key === undefined) {
				return false;
			}
			if (key) {
				await this.context.secrets.store(KEY, key);
			} else {
				await this.context.secrets.delete(KEY);
			}
		} else {
			await this.context.secrets.delete(KEY);
		}
		// offer the models the endpoint has, when it lists them
		let models: string[] = [];
		try {
			const r = await this.request(`${endpoint}/models`, undefined, 5000);
			models = ((r as { data?: { id: string }[] }).data ?? []).map(m => m.id).sort();
		} catch {
			if (pick.id === 'ollama') {
				vscode.window.showWarningMessage(`EgressLens: couldn't reach Ollama at ${OLLAMA}. Start it (ollama serve) and pull a model, then try again.`);
				return false;
			}
		}
		const model = models.length
			? (await vscode.window.showQuickPick(models, { title: 'Model' }))
			: await vscode.window.showInputBox({ title: 'Model name', value: this.config.model });
		if (!model) {
			return false;
		}
		const c = vscode.workspace.getConfiguration('egresslens.advisor');
		await c.update('endpoint', endpoint, vscode.ConfigurationTarget.Global);
		await c.update('model', model, vscode.ConfigurationTarget.Global);
		return true;
	}

	private async request(url: string, body: object | undefined, timeoutMs: number): Promise<unknown> {
		const key = await this.context.secrets.get(KEY);
		const ctl = new AbortController();
		const t = setTimeout(() => ctl.abort(), timeoutMs);
		try {
			const r = await fetch(url, {
				method: body ? 'POST' : 'GET', signal: ctl.signal,
				headers: { 'content-type': 'application/json', ...(key ? { authorization: `Bearer ${key}` } : {}) },
				body: body ? JSON.stringify(body) : undefined,
			});
			if (!r.ok) {
				throw new Error(`${r.status} ${r.statusText}: ${(await r.text()).slice(0, 300)}`);
			}
			return await r.json();
		} finally {
			clearTimeout(t);
		}
	}

	/** Ask about the current stack. Shows exactly what will be sent the first time for each endpoint. */
	async ask(model: Model): Promise<Advice | undefined> {
		if (!this.configured && !(await this.configure())) {
			return undefined;
		}
		const { endpoint, model: llm } = this.config;
		const data = payload(model);
		const local = /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:|\/)/.test(endpoint);
		const consented = this.context.globalState.get<string[]>(CONSENT, []);
		while (!consented.includes(endpoint)) {
			const choice = await vscode.window.showInformationMessage(
				`EgressLens will send a summary of this project's services to ${endpoint}${local ? ' (on this machine)' : ''}: names, versions, descriptions, `
				+ 'which of their API calls the code uses and how often. No code, file paths or keys.',
				{ modal: true }, 'Send', 'Show what will be sent');
			if (choice === 'Show what will be sent') {
				const doc = await vscode.workspace.openTextDocument({ content: JSON.stringify(data, null, 2), language: 'json' });
				await vscode.window.showTextDocument(doc, { preview: true });
				continue;
			}
			if (choice !== 'Send') {
				return undefined;
			}
			await this.context.globalState.update(CONSENT, [...consented, endpoint]);
			break;
		}
		const batches = requests(data);
		const advice = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: `EgressLens: asking ${llm}`, cancellable: true },
			async (progress, token) => {
				const merged: Pick<Advice, 'summary' | 'services' | 'notes'> = { summary: '', services: [], notes: [] };
				for (const [i, b] of batches.entries()) {
					if (token.isCancellationRequested) {
						return undefined;
					}
					progress.report({ message: `${i + 1} of ${batches.length}`, increment: 100 / batches.length });
					const r = await this.request(`${endpoint}/chat/completions`, {
						model: llm, temperature: 0.2, max_tokens: 4096,
						messages: [{ role: 'system', content: b.system }, { role: 'user', content: JSON.stringify(b.user) }],
					}, 180_000) as { choices?: { message?: { content?: string } }[] };
					const part = parseAdvice(r.choices?.[0]?.message?.content ?? '');
					merged.summary ||= part.summary;
					merged.notes.push(...part.notes);
					merged.services.push(...part.services);
				}
				return merged;
			}).then(a => a, (e: Error) => {
				this.log.appendLine(`advisor: ${e.message}`);
				vscode.window.showErrorMessage(`EgressLens advisor: ${e.name === 'AbortError' ? 'no answer in 3 minutes' : e.message}`);
				return undefined;
			});
		if (!advice) {
			return undefined;
		}
		const full: Advice = { ...advice, model: llm, endpoint, at: new Date().toISOString(), stack: fingerprint(stack(model, 'project')) };
		await this.context.workspaceState.update(ADVICE, full);
		return full;
	}

	async forget(): Promise<void> {
		await this.context.workspaceState.update(ADVICE, undefined);
	}
}

/** "[requests]", "`httpx`", "[]" -> "requests", "httpx", "" */
function cleanName(n: string): string {
	return n.replace(/^[\s[`'"*]+|[\s\]`'"*]+$/g, '').trim();
}

/**
 * JSON cut off mid-way (the model ran out of room): keep everything up to the last complete object or array,
 * then close what's still open. Returns undefined when nothing complete is there.
 */
export function salvage(text: string): unknown {
	const stack: string[] = [];
	let inString = false, escaped = false, lastGood = -1, closersAtGood = '';
	for (let i = 0; i < text.length; i++) {
		const c = text[i];
		if (inString) {
			if (escaped) { escaped = false; } else if (c === '\\') { escaped = true; } else if (c === '"') { inString = false; }
			continue;
		}
		if (c === '"') {
			inString = true;
		} else if (c === '{' || c === '[') {
			stack.push(c === '{' ? '}' : ']');
		} else if (c === '}' || c === ']') {
			stack.pop();
			lastGood = i;
			closersAtGood = [...stack].reverse().join('');
			if (!stack.length) {
				break;
			}
		}
	}
	if (lastGood < 0) {
		return undefined;
	}
	try {
		return JSON.parse(text.slice(0, lastGood + 1) + closersAtGood);
	} catch {
		return undefined;
	}
}

/** The model's JSON, tolerating code fences or text around it, and an answer that was cut off. */
export function parseAdvice(text: string): Pick<Advice, 'summary' | 'services' | 'notes'> {
	const start = text.indexOf('{');
	const end = text.lastIndexOf('}');
	if (start < 0) {
		throw new Error('the model did not answer with JSON');
	}
	let raw: Record<string, unknown>;
	try {
		raw = JSON.parse(text.slice(start, end + 1)) as Record<string, unknown>;
	} catch {
		const s = salvage(text.slice(start));
		if (!s || typeof s !== 'object') {
			throw new Error('the model\'s answer was not valid JSON');
		}
		raw = s as Record<string, unknown>;
	}
	const str = (v: unknown) => typeof v === 'string' ? v : '';
	const services = Array.isArray(raw.services) ? raw.services : [];
	return {
		summary: str(raw.summary),
		notes: (Array.isArray(raw.notes) ? raw.notes : []).map(str).filter(Boolean).slice(0, 8),
		services: services.map((s: Record<string, unknown>) => ({
			name: str(s?.name), role: str(s?.role),
			alternatives: (Array.isArray(s?.alternatives) ? s.alternatives : []).slice(0, 3)
				.map((a: Record<string, unknown>) => ({ name: cleanName(str(a?.name)), why: str(a?.why), tradeoff: str(a?.tradeoff) || undefined }))
				.filter((a: { name: string }) => a.name && !/^(none|n\/a|null|-)$/i.test(a.name)),
		})).filter((s: { name: string }) => s.name),
	};
}
