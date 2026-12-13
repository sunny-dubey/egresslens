// Launches VS Code with EgressLens on the fixture project and runs test/suite.js inside it.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { runTests } = require('@vscode/test-electron');

(async () => {
	const fixtures = path.resolve(__dirname, '..', 'core', 'tests', 'fixtures');
	// a fresh summary cache, so the run checks the analysis and not an earlier result
	const cache = fs.mkdtempSync(path.join(os.tmpdir(), 'egresslens-it-'));
	try {
		await runTests({
			extensionDevelopmentPath: path.resolve(__dirname, '..'),
			extensionTestsPath: path.resolve(__dirname, 'suite.js'),
			launchArgs: [path.join(fixtures, 'mixed'), '--disable-extensions'],
			extensionTestsEnv: { GOMODCACHE: path.join(fixtures, 'gomodcache'), EGRESSLENS_CACHE: cache, VIRTUAL_ENV: '' },
		});
	} catch (err) {
		console.error('integration tests failed', err);
		process.exit(1);
	} finally {
		fs.rmSync(cache, { recursive: true, force: true });
	}
})();
