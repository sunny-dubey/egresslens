// Copies the locally built core into bin/ so the extension can find it (dev builds and packaging).
const fs = require('fs');
const path = require('path');
const exe = process.platform === 'win32' ? 'egresslens.exe' : 'egresslens';
const src = path.join(__dirname, '..', 'core', 'target', 'release', exe);
const dst = path.join(__dirname, '..', 'bin', exe);
fs.mkdirSync(path.dirname(dst), { recursive: true });
fs.copyFileSync(src, dst);
fs.chmodSync(dst, 0o755);
console.log(`copied ${src} -> ${dst}`);
