// Runs inside VS Code: checks what a newcomer would see from EgressLens for the fixture project. Every package
// the fixture uses is a small fake installed next to it, so these answers come from reading package source.
const assert = require('assert');
const vscode = require('vscode');

async function waitFor(cond, ms = 30000) {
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

	// 1. What it talks to: packages by their own names, hosts from URLs, config names
	const top = () => api.services.getChildren().filter(n => n.group);
	const labels = top().map(n => api.services.getTreeItem(n).label);
	console.log('services:', labels.join(' | '));
	for (const s of ['stripe', 'openai', 'boto3', '@aws-sdk/client-s3', 'resend', 'acmepay', 'mathy', '@acme/weather-sdk',
		'api.razorpay.com', 'api.openai.com', 'api.twilio.com', 'aws/aws-sdk-go-v2/service/sqs', 'stripe/stripe-go', 'API_BASE',
		'lib/pq', 'acmerpc', 'config.Endpoint', 'settings.WEBHOOKS_BASE_URL', 'settings.LEDGER_API_BASE',
		'address decided at runtime in WebhookClient', 'address decided at runtime in billing.py']) {
		assert.ok(labels.includes(s), `missing ${s}`);
	}
	// httpx is only how the code reaches those addresses: a route, not a destination
	assert.ok(!labels.includes('httpx'), 'a transport is not a destination');
	assert.ok(labels.includes('address decided at runtime in Billing'), 'httpx calls without a known address');
	// named destinations, then addresses from configuration, then addresses decided at runtime
	const rank = { 'address from config': 1, 'address decided at runtime': 2 };
	const ranks = top().map(n => rank[n.group.category] ?? 0);
	assert.deepStrictEqual(ranks, [...ranks].sort(), 'named first, configuration next, runtime last');
	assert.ok(!labels.includes('database/sql'), 'database/sql is named after the driver the project registers');
	const pq = api.services.getTreeItem(top().find(n => n.group.name === 'lib/pq'));
	assert.match(pq.tooltip.value, /Postgres driver/, 'the driver\'s own package doc');
	console.log('message:', api.services.view.message);
	assert.match(api.services.view.message, /talks to \d+ named destinations/);

	// only the function that downloads is a network call, not mathy.add
	const mathy = top().find(n => n.group.name === 'mathy');
	assert.strictEqual(api.services.getChildren(api.services.getChildren(mathy)[0]).length, 1, 'only mathy.fetch_table');
	// a package's description comes from its metadata, or says what it reaches the network through
	const acme = api.services.getTreeItem(top().find(n => n.group.name === 'acmepay'));
	console.log('acmepay:', acme.description, '|', acme.tooltip.value.split('\n')[2]);
	assert.match(acme.tooltip.value, /network calls via requests/);
	const stripeItem = api.services.getTreeItem(top().find(n => n.group.name === 'stripe'));
	assert.match(stripeItem.tooltip.value, /Stripe API/, 'summary from the package metadata');
	assert.match(stripeItem.tooltip.value, /api\.stripe\.com/, 'hosts from the package source');

	// 2. drilling into a service lands on the exact line
	const stripe = top().find(n => n.group.name === 'stripe');
	const sites = api.services.getChildren(api.services.getChildren(stripe)[0]).map(n => api.services.getTreeItem(n));
	assert.ok(sites[0].command && sites[0].command.command === 'vscode.open', 'call sites open the file');

	// 3. Needed to run locally: keys under what they configure, required vs default, documented in .env.example
	const groups = api.env.getChildren();
	const byName = Object.fromEntries(groups.map(n => [n.name, n.vars]));
	console.log('env:', JSON.stringify(Object.fromEntries(groups.map(n => [n.name, n.vars.map(v =>
		`${v.name}${v.required ? '' : ' (default)'}${v.documented === false ? ' (undocumented)' : ''}`)]))));
	const names = g => (byName[g] || []).map(v => v.name);
	assert.ok(names('stripe').includes('STRIPE_SECRET_KEY'), 'STRIPE_SECRET_KEY under stripe');
	assert.ok(names('@aws-sdk/client-s3').includes('VITE_REGION'), 'VITE_REGION passed to the S3 client');
	assert.ok(names('boto3').includes('BUCKET'), 'BUCKET passed to the boto3 call');
	assert.ok(names('acmepay').includes('ACMEPAY_KEY'), 'ACMEPAY_KEY passed to acmepay');
	assert.ok(names('resend').includes('RESEND_API_KEY'), 'RESEND_API_KEY named after resend');
	assert.ok(names('Switches and tuning').includes('LOG_LEVEL'), 'LOG_LEVEL is a switch: optional');
	const all = groups.flatMap(n => n.vars);
	const v = name => all.find(x => x.name === name);
	assert.strictEqual(v('STRIPE_SECRET_KEY').documented, true);
	assert.strictEqual(v('RESEND_API_KEY').documented, false);
	assert.strictEqual(v('RESEND_API_KEY').required, true);
	assert.strictEqual(v('LOG_LEVEL').required, false);
	console.log('env message:', api.env.view.message);

	// 4. grouping by kind, and the filter
	api.services.byCategory = true;
	const cats = api.services.getChildren().map(n => n.name);
	console.log('kinds:', cats.join(' | '));
	assert.deepStrictEqual(cats.slice(0, 3), ['package', 'HTTP API', 'address from config']);
	api.services.byCategory = false;
	api.model.filter = 'stripe';
	const filtered = top().map(n => n.group.name);
	console.log('filter stripe:', filtered.join(' | '));
	assert.ok(filtered.length >= 2 && filtered.every(n => n.includes('stripe')));
	api.model.filter = '';

	// 5. inline labels on an open file
	const doc = await vscode.workspace.openTextDocument(vscode.Uri.joinPath(vscode.workspace.workspaceFolders[0].uri, 'py/billing.py'));
	const lenses = await vscode.commands.executeCommand('vscode.executeCodeLensProvider', doc.uri);
	const titles = lenses.map(l => l.command && l.command.title);
	console.log('codelens:', titles.join(' | '));
	assert.ok(titles.includes('→ stripe'));
	assert.ok(titles.includes('→ api.razorpay.com · HTTP API'));

	// 6. the overview and a service page open without errors
	await vscode.commands.executeCommand('egresslens.overview');
	await vscode.commands.executeCommand('egresslens.showService', 'stripe');

	// 7. onboarding notes
	const md = api.notes();
	assert.match(md, /\| \*\*stripe\*\* \(package\) \|/);
	assert.match(md, /## Addresses from configuration/);
	assert.match(md, /## Needed to run locally/);
	assert.match(md, /- `WebhookClient`: 2 call\(s\)/, 'runtime calls grouped by where the address is decided');

	// 8. decisions: usage profile, overlaps, the brief
	const brief = api.brief();
	console.log(brief.split('## Possible overlaps')[1]?.split('## Each')[0]?.trim());
	assert.match(brief, /\*\*openai \+ api\.openai\.com\*\* \(same destination\)/);
	// clusters: things that belong together, from evidence only, the same every time
	const cl = api.clusters();
	console.log('clusters:', cl.map(c => `${c.name} [${c.members.join(', ')}] (${c.why})`).join(' | '));
	assert.ok(cl.some(c => c.members.includes('openai') && c.members.includes('api.openai.com')), 'openai and its address group together');
	assert.deepStrictEqual(api.clusters(), cl, 'same clusters twice');
	assert.doesNotMatch(brief, /openai \+ httpx/, 'a package the code uses to call URLs is a transport, not an overlap');
	assert.match(brief, /\| \*\*stripe\*\*[^|]*\| package \|[^|]*\| PaymentIntent\.create/);
	assert.match(brief, /### aws\/aws-sdk-go-v2\/service\/sqs\n\nPackage sqs provides the API client for Amazon SQS/);
	assert.match(brief, /Used for: Client\.SendMessage ×2/, 'a call through a method\'s declared result type counts');
	await vscode.commands.executeCommand('egresslens.exportBrief');
	// deterministic: the same scan gives the same brief, every time
	assert.strictEqual(api.brief(), brief);
	const ids = vscode.extensions.all.find(e => e.packageJSON.name === 'egresslens').packageJSON.contributes;
	assert.ok(!JSON.stringify(ids).match(/advisor|llm|model/i), 'no language-model features');

	// a repository's own settings never choose the program that runs or turn on downloads
	const props = ext.packageJSON.contributes.configuration.properties;
	assert.strictEqual(props['egresslens.binaryPath'].scope, 'machine', 'binaryPath is never read from a workspace');
	assert.deepStrictEqual(ext.packageJSON.capabilities.untrustedWorkspaces.restrictedConfigurations.sort(),
		['egresslens.binaryPath', 'egresslens.fetchPackages', 'egresslens.pythonSitePackages']);
	const cfg = vscode.workspace.getConfiguration('egresslens');
	await cfg.update('fetchPackages', true, vscode.ConfigurationTarget.Workspace);
	assert.strictEqual(api.fetchAllowed(), false, 'a committed fetchPackages: true is not consent');
	await cfg.update('fetchPackages', undefined, vscode.ConfigurationTarget.Workspace);

	// a scan replaced by a newer one (the Python environment arriving, a setting changing) doesn't end the newer one
	const named = top().map(n => api.services.getTreeItem(n).label);
	const first = vscode.commands.executeCommand('egresslens.scan');
	let secondDone = false;
	const second = vscode.commands.executeCommand('egresslens.scan').then(() => { secondDone = true; });
	await first;
	if (!secondDone) {
		assert.ok(api.model.scanning, 'still scanning while the newer scan runs');
	}
	await second;
	assert.ok(!api.model.scanning && api.model.stats, 'finished with its summary');
	assert.deepStrictEqual(top().map(n => api.services.getTreeItem(n).label), named, 'the same results as one scan');

	console.log('ALL EGRESSLENS INTEGRATION CHECKS PASSED');
};
