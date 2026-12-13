// Launches VS Code with EgressLens on the fixture project and runs test/suite.js inside it.
const path = require('path');
const { runTests } = require('@vscode/test-electron');

(async () => {
	try {
		await runTests({
			extensionDevelopmentPath: path.resolve(__dirname, '..'),
			extensionTestsPath: path.resolve(__dirname, 'suite.js'),
			launchArgs: [path.resolve(__dirname, '..', 'core', 'tests', 'fixtures', 'mixed'), '--disable-extensions'],
		});
	} catch (err) {
		console.error('integration tests failed', err);
		process.exit(1);
	}
})();
