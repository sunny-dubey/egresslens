// Runs inside VS Code: checks what a newcomer would see in the EgressLens sidebar for the fixture project.
const assert = require('assert');
const vscode = require('vscode');

async function waitFor(cond, ms = 20000) {
	const t = Date.now();
	while (!cond()) {
		if (Date.now() - t > ms) throw new Error('timed out');
		await new Promise(r => setTimeout(r, 100));
	}
}

exports.run = async function () {
	const ext = vscode.extensions.all.find(e => e.packageJSON.name === 'egresslens');
	const api = await ext.activate();
	await waitFor(() => !api.model.scanning && api.model.stats);

	// 1. the External services view
	const top = api.services.getChildren().map(n => api.services.getTreeItem(n));
	const labels = top.map(i => i.label);
	console.log('services:', labels.join(' | '));
	for (const s of ['Stripe', 'AWS S3', 'OpenAI', 'Razorpay', 'Twilio', 'Resend', 'AWS SQS', 'Slack']) {
		assert.ok(labels.includes(s), `missing service ${s}`);
	}
	assert.strictEqual(labels[labels.length - 1], 'HTTP / network (destination not in code)', 'unknown destinations come last');
	console.log('message:', api.services.view.message);
	assert.match(api.services.view.message, /talks to \d+ external services/);

	// 2. drilling into a service lands on the exact line
	const stripe = api.services.getChildren().find(n => n.group && n.group.name === 'Stripe');
	const files = api.services.getChildren(stripe);
	const sites = api.services.getChildren(files[0]).map(n => api.services.getTreeItem(n));
	assert.ok(sites[0].command && sites[0].command.command === 'vscode.open', 'call sites open the file');

	// 3. Needed to run locally: keys grouped under their service
	const groups = api.env.getChildren().map(n => [n.name, n.vars.map(v => v.name)]);
	console.log('env:', JSON.stringify(groups));
	const g = Object.fromEntries(groups);
	assert.ok(g['Stripe'] && g['Stripe'].includes('STRIPE_SECRET_KEY'), 'STRIPE_SECRET_KEY under Stripe');
	assert.ok(g['OpenAI'] && g['OpenAI'].includes('OPENAI_API_KEY'), 'OPENAI_API_KEY under OpenAI');

	// 4. inline labels on an open file
	const doc = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(vscode.workspace.workspaceFolders[0].uri, 'py/billing.py'));
	const lenses = await vscode.commands.executeCommand('vscode.executeCodeLensProvider', doc.uri);
	const titles = lenses.map(l => l.command && l.command.title);
	console.log('codelens:', titles.join(' | '));
	assert.ok(titles.some(t => t === '→ Stripe · payments'));

	// 5. onboarding notes
	const md = api.notes();
	assert.match(md, /\| \*\*Stripe\*\* \|/);
	assert.match(md, /## Needed to run locally/);
	console.log('ALL EGRESSLENS INTEGRATION CHECKS PASSED');
};
