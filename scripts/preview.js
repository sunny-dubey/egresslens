// Dev tool: renders the overview webview to standalone HTML (Dark Modern colours), so UI changes can be
// checked in a browser without launching VS Code. Usage:
//   node scripts/preview.js <repo> <out-dir> [python-site-packages] [service-name]
// Writes <out-dir>/overview.html, or <out-dir>/service.html when a service is named.
const Module = require('module');
const fs = require('fs');
const { execFileSync } = require('child_process');
const [, , root, outDir, site, service] = process.argv;
let html = '';
class Emitter { constructor() { this.l = []; this.event = f => { this.l.push(f); return { dispose() {} }; }; } fire(v) { this.l.forEach(f => f(v)); } }
const stub = {
	EventEmitter: Emitter, ViewColumn: { Active: 1, Beside: 2 },
	Uri: { joinPath: (b, ...p) => ({ fsPath: require('path').join(b.fsPath, ...p) }), file: p => ({ fsPath: p }) },
	window: { createWebviewPanel: () => ({ webview: { set html(h) { html = h; }, get html() { return html; }, onDidReceiveMessage() {},
		cspSource: '', asWebviewUri: u => ({ toString: () => 'file://' + u.fsPath }) }, onDidDispose() {}, reveal() {}, title: '' }) },
	ThemeIcon: class {}, ThemeColor: class {}, TreeItem: class {}, MarkdownString: class {}, TreeItemCollapsibleState: {},
};
const orig = Module._load;
Module._load = function (req, ...rest) { return req === 'vscode' ? stub : orig.call(this, req, ...rest); };
const { Model } = require(process.cwd() + '/out/model.js');
const { Overview } = require(process.cwd() + '/out/overview.js');
const m = new Model();
const args = ['scan', root]; if (site) args.push('--python-site', site);
const out = execFileSync(process.cwd() + '/bin/egresslens', args, { maxBuffer: 1 << 28 }).toString();
for (const line of out.split('\n').filter(Boolean)) {
	const d = JSON.parse(line);
	if (d.type === 'file') m.set(d); else if (d.type === 'deps') m.setDeps(d); else if (d.type === 'done') m.stats = d;
}
m.documented = new Set(['STRIPE_SECRET_KEY', 'OPENAI_API_KEY', 'LOG_LEVEL']);
Overview.extensionUri = { fsPath: process.cwd() };
Overview.show(m, root, require('path').basename(root), service || undefined);
// the CSS uses VS Code theme variables: give the page Dark Modern's values
const theme = `<style>:root{--vscode-font-family:-apple-system,BlinkMacSystemFont,sans-serif;--vscode-editor-font-family:Menlo,monospace;--vscode-foreground:#cccccc;--vscode-editor-background:#1f1f1f;--vscode-descriptionForeground:#9d9d9d;--vscode-textLink-foreground:#4daafc;--vscode-textCodeBlock-background:#2b2b2b;--vscode-button-foreground:#fff;--vscode-button-background:#0078d4;--vscode-button-hoverBackground:#026ec1;--vscode-button-secondaryForeground:#ccc;--vscode-button-secondaryBackground:#313131;--vscode-editorWarning-foreground:#cca700;--vscode-textBlockQuote-background:#2b2b2b;--vscode-widget-border:#313131;--vscode-badge-background:#616161;--vscode-badge-foreground:#f8f8f8;--vscode-charts-blue:#3794ff;--vscode-charts-green:#89d185;--vscode-charts-purple:#b180d7;--vscode-charts-orange:#d18616;--vscode-focusBorder:#0078d4}</style>`;
// keep the page's CSP, as VS Code enforces it: the theme goes inside the nonce'd <style>, so anything the CSP blocks shows here too
const page = html.replace(/<style nonce="([^"]+)">/, (m) => m + theme.replace(/<\/?style>/g, ''))
	.replace(/acquireVsCodeApi\(\)/, '({postMessage(){}})');
fs.writeFileSync(outDir + '/' + (service ? 'service' : 'overview') + '.html', page);
console.log('wrote', outDir, html.length);
