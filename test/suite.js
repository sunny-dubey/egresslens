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

	// 1b. packages the catalog doesn't know, found by scanning their installed source
	for (const s of ['acmepay', 'mathy', '@acme/weather-sdk']) {
		assert.ok(labels.includes(s), `dependency scan should surface ${s}`);
	}
	const mathy = api.services.getChildren().find(n => n.group && n.group.name === 'mathy');
	const mathySites = api.services.getChildren(api.services.getChildren(mathy)[0]);
	assert.strictEqual(mathySites.length, 1, 'only mathy.fetch_table is a network call, not mathy.add');
	const acme = api.services.getTreeItem(api.services.getChildren().find(n => n.group && n.group.name === 'acmepay'));
	console.log('acmepay:', acme.description, '|', acme.tooltip.value.split('\n')[0]);
	assert.match(acme.tooltip.value, /makes network calls via requests/);

	// 2. drilling into a service lands on the exact line
	const stripe = api.services.getChildren().find(n => n.group && n.group.name === 'Stripe');
	const files = api.services.getChildren(stripe);
	const sites = api.services.getChildren(files[0]).map(n => api.services.getTreeItem(n));
	assert.ok(sites[0].command && sites[0].command.command === 'vscode.open', 'call sites open the file');

	// 3. Needed to run locally: keys under their service, required vs default, documented in .env.example
	const groups = api.env.getChildren();
	const byName = Object.fromEntries(groups.map(n => [n.name, n.vars]));
	console.log('env:', JSON.stringify(Object.fromEntries(groups.map(n => [n.name, n.vars.map(v =>
		`${v.name}${v.required ? '' : ' (default)'}${v.documented === false ? ' (undocumented)' : ''}`)]))));
	const names = g => (byName[g] || []).map(v => v.name);
	assert.ok(names('Stripe').includes('STRIPE_SECRET_KEY'), 'STRIPE_SECRET_KEY under Stripe (named after it)');
	assert.ok(names('AWS S3').includes('VITE_REGION'), 'VITE_REGION under AWS S3 (passed to its client)');
	assert.ok(names('AWS S3').includes('BUCKET'), 'BUCKET under AWS S3 (passed to its client)');
	assert.ok(names('Other settings with a default').includes('LOG_LEVEL'), 'LOG_LEVEL is optional');
	assert.ok(names('acmepay').includes('ACMEPAY_KEY'), 'ACMEPAY_KEY under acmepay (passed to its client)');
	const all = groups.flatMap(n => n.vars);
	const v = name => all.find(x => x.name === name);
	assert.strictEqual(v('STRIPE_SECRET_KEY').documented, true);
	assert.strictEqual(v('RESEND_API_KEY').documented, false);
	assert.strictEqual(v('RESEND_API_KEY').required, true);
	assert.strictEqual(v('LOG_LEVEL').required, false);
	console.log('env message:', api.env.view.message);

	// a service that is only mentioned is described as such, not as "0 calls"
	const slack = api.services.getChildren().find(n => n.group && n.group.name === 'Slack');
	const slackDesc = api.services.getTreeItem(slack).description;
	console.log('slack:', slackDesc);
	assert.match(slackDesc, /set up or mentioned in 1 file/);

	// category grouping
	api.services.byCategory = true;
	const cats = api.services.getChildren().map(n => n.name);
	console.log('categories:', cats.join(' | '));
	assert.ok(cats.includes('payments') && cats.includes('AI / LLM'));
	api.services.byCategory = false;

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
