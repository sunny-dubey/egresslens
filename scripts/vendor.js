// Copies the browser libraries the overview uses into media/vendor, so they ship inside the extension.
// The webview never loads anything from the network.
const fs = require('fs');
const path = require('path');
const root = path.join(__dirname, '..');
const out = path.join(root, 'media', 'vendor');
fs.mkdirSync(out, { recursive: true });
for (const [from, to] of [['node_modules/cytoscape/dist/cytoscape.min.js', 'cytoscape.min.js']]) {
	fs.copyFileSync(path.join(root, from), path.join(out, to));
}
