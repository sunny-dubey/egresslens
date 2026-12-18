// The overview's header drawing: "your code -> what it talks to", coloured by the project's languages.
// Drawn here as SVG, not a photo or a language logo: nothing to licence, it follows the theme's colours, and the same
// project always gets the same picture (positions come from a hash of its name, never from Math.random).

export interface LanguageShare { name: string; files: number }

export const LANGUAGE_TITLES: Record<string, string> = { python: 'Python', go: 'Go', typescript: 'TypeScript', javascript: 'JavaScript' };

const EXTENSION: Record<string, string> = { python: '.py', go: '.go', typescript: '.ts', javascript: '.js' };

/** two theme chart colours per language: the first for its files, the second for what they talk to */
const PALETTE: Record<string, [string, string]> = {
	// TypeScript isn't blue: a Python backend with a TypeScript frontend is common, and the two must look different
	python: ['blue', 'yellow'], go: ['green', 'blue'], typescript: ['purple', 'blue'], javascript: ['yellow', 'orange'],
};
const NEUTRAL: [string, string] = ['grey', 'grey'];

/** the colour class of a language's dot in the languages line */
export function languageColor(name: string): string {
	return `k-${(PALETTE[name] ?? NEUTRAL)[0]}`;
}

/** FNV-1a: a stable number from the project's name */
function hash(s: string): number {
	let h = 0x811c9dc5;
	for (let i = 0; i < s.length; i++) {
		h ^= s.charCodeAt(i);
		h = Math.imul(h, 0x01000193);
	}
	return h >>> 0;
}

/** mulberry32: a small seeded generator, so the drawing is the same on every render */
function seeded(seed: number): () => number {
	let a = seed;
	return () => {
		a = (a + 0x6d2b79f5) | 0;
		let t = Math.imul(a ^ (a >>> 15), 1 | a);
		t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

const r1 = (n: number) => Math.round(n * 10) / 10;

interface Tile { x: number; y: number; lang: string }
const color = (lang: string, i: 0 | 1) => `k-${(PALETTE[lang] ?? NEUTRAL)[i]}`;

/** Any language: destinations scattered in loose columns, each joined to one or two tiles by a curve. */
function network(rand: () => number, tiles: Tile[], owner: string[], destinations: number, H: number): string[] {
	const n = Math.max(6, Math.min(18, destinations || 10));
	const nodes = Array.from({ length: n }, (_, i) => ({
		x: 470 + (i % 5) * 90 + rand() * 50, y: 18 + rand() * (H - 50), r: 4 + rand() * 7,
		from: [Math.floor(rand() * tiles.length), ...(rand() < 0.4 ? [Math.floor(rand() * tiles.length)] : [])],
		lang: owner[Math.floor(rand() * tiles.length)],
	}));
	const out: string[] = [];
	for (const d of nodes) {
		for (const f of d.from) {
			const t = tiles[f];
			const sx = t.x + 22, sy = t.y + 8, mx = (sx + d.x) / 2;
			out.push(`<path class="edge" d="M${r1(sx)} ${r1(sy)} C${r1(mx)} ${r1(sy)} ${r1(mx)} ${r1(d.y)} ${r1(d.x)} ${r1(d.y)}"/>`);
		}
	}
	out.push('<!--tiles-->');
	out.push(...nodes.map(d => `<circle class="node ${color(d.lang, 1)}" cx="${r1(d.x)}" cy="${r1(d.y)}" r="${r1(d.r)}"/>`));
	return out;
}

/**
 * Python: an original snake (not the Python logo) winding from the code out to its destinations. A tapering body in the
 * first colour with markings in the second, a head with an eye and a forked tongue. Destinations sit above and below it.
 */
function snake(rand: () => number, tiles: Tile[], owner: string[], destinations: number, H: number): string[] {
	const x0 = 300, x1 = 790, cy = H / 2 - 2, amp = 26 + rand() * 6, wave = 210 + rand() * 40, phase = rand() * Math.PI * 2;
	// calmer near the tail and the head, so it reads as a snake rather than a sine wave
	const env = (t: number) => Math.min(1, 0.35 + t * 2.2, 0.3 + (1 - t) * 6);
	const yAt = (x: number) => cy + amp * env((x - x0) / (x1 - x0)) * Math.sin((x - x0) / wave * Math.PI * 2 + phase);
	const half = (t: number) => t < 0.18 ? 1 + 6 * (t / 0.18) : t > 0.93 ? 7 - 2 * ((t - 0.93) / 0.07) : 7;
	const N = 90, left: string[] = [], right: string[] = [], mid: { x: number; y: number; a: number }[] = [];
	for (let i = 0; i <= N; i++) {
		const t = i / N, x = x0 + (x1 - x0) * t, y = yAt(x), dy = (yAt(x + 0.5) - yAt(x - 0.5));
		const len = Math.hypot(1, dy), nx = -dy / len, ny = 1 / len, w = half(t);
		left.push(`${r1(x + nx * w)} ${r1(y + ny * w)}`);
		right.push(`${r1(x - nx * w)} ${r1(y - ny * w)}`);
		mid.push({ x, y, a: Math.atan2(dy, 1) * 180 / Math.PI });
	}
	const out: string[] = ['<!--tiles-->'];
	out.push(`<path class="body ${color('python', 0)}" d="M${left.join(' L')} L${right.reverse().join(' L')} Z"/>`);
	// markings: ovals along the back, skipping the thin tail
	for (let i = 16; i < N - 4; i += 5) {
		const m = mid[i];
		out.push(`<ellipse class="spot ${color('python', 1)}" cx="${r1(m.x)}" cy="${r1(m.y)}" rx="4.5" ry="2.6" transform="rotate(${r1(m.a)} ${r1(m.x)} ${r1(m.y)})"/>`);
	}
	const end = mid[N], a = end.a, rad = a * Math.PI / 180, ux = Math.cos(rad), uy = Math.sin(rad);
	const hx = end.x + ux * 8, hy = end.y + uy * 8;
	out.push(`<ellipse class="${color('python', 0)}" cx="${r1(hx)}" cy="${r1(hy)}" rx="15" ry="10" transform="rotate(${r1(a)} ${r1(hx)} ${r1(hy)})"/>`);
	out.push(`<circle class="eye" cx="${r1(hx + ux * 5 + uy * 4)}" cy="${r1(hy + uy * 5 - ux * 4)}" r="2.2"/>`);
	const tx = hx + ux * 15, ty = hy + uy * 15, fx = tx + ux * 10, fy = ty + uy * 10;
	out.push(`<path class="tongue" d="M${r1(tx)} ${r1(ty)} L${r1(fx)} ${r1(fy)} M${r1(fx)} ${r1(fy)} l${r1(ux * 6 - uy * 4)} ${r1(uy * 6 + ux * 4)}`
		+ ` M${r1(fx)} ${r1(fy)} l${r1(ux * 6 + uy * 4)} ${r1(uy * 6 - ux * 4)}"/>`);
	// destinations above and below the snake, and a few past its head
	const n = Math.max(5, Math.min(12, destinations || 8));
	for (let i = 0; i < n; i++) {
		const beyond = i % 4 === 3;
		const x = beyond ? 830 + rand() * 50 : 400 + rand() * 400;
		const y = beyond ? 30 + rand() * (H - 70) : (i % 2 ? 14 + rand() * 18 : H - 36 + rand() * 16);
		out.push(`<circle class="node ${color(owner[Math.floor(rand() * owner.length)] ?? 'python', 1)}" cx="${r1(x)}" cy="${r1(y)}" r="${r1(3 + rand() * 5)}"/>`);
	}
	return out;
}

/**
 * Go: each row of files streams out along its own straight lane at once, chevrons showing the direction, an arrowhead
 * hitting a destination: concurrency and speed.
 */
function lanes(rand: () => number, tiles: Tile[]): string[] {
	const rows = [...new Set(tiles.map(t => t.y))];
	const out: string[] = [];
	const heads: string[] = [];
	rows.forEach((ty, r) => {
		const rowTiles = tiles.filter(t => t.y === ty);
		const last = rowTiles[rowTiles.length - 1];
		const y = ty + 8, sx = last.x + 30, ex = 560 + rand() * 230;
		out.push(`<path class="lane" d="M${sx} ${y} L${r1(ex)} ${y}"/>`);
		// speed streaks just after the files, fading out
		for (let k = 0; k < 3; k++) {
			out.push(`<path class="streak" d="M${sx + 8 + k * 16} ${y - 7} l10 0 M${sx + 14 + k * 16} ${y + 7} l10 0" opacity="${r1(0.5 - k * 0.15)}"/>`);
		}
		for (let x = sx + 70 + (r % 2) * 20; x < ex - 40; x += 46) {
			out.push(`<path class="chev ${color('go', 0)}" d="M${r1(x)} ${y - 6} l7 6 l-7 6"/>`);
		}
		heads.push(`<path class="${color('go', 0)}" d="M${r1(ex)} ${y - 8} L${r1(ex + 16)} ${y} L${r1(ex)} ${y + 8} Z"/>`);
		heads.push(`<circle class="node ${color('go', 1)}" cx="${r1(ex + 32)}" cy="${y}" r="${r1(5 + rand() * 4)}"/>`);
	});
	out.push('<!--tiles-->', ...heads);
	return out;
}

/**
 * The drawing for a project: file tiles on the left in its languages' colours (in proportion to their share of the files),
 * destinations on the right, joined by curves; the main language's file extension as a faint watermark.
 * destinations: how many named destinations the scan found, so a busier project draws a busier picture.
 */
export function banner(project: string, languages: LanguageShare[], destinations: number): string {
	const rand = seeded(hash(project));
	const total = languages.reduce((t, l) => t + l.files, 0);
	const W = 1200, H = 160;

	// left: a grid of file tiles, given to languages by their share (largest first), so the mix is visible at a glance
	const COLS = 6, ROWS = 4, TILES = COLS * ROWS;
	const owner: string[] = [];
	let acc = 0;
	for (const l of languages) {
		acc += l.files;
		const upTo = total ? Math.round(acc / total * TILES) : 0;
		while (owner.length < upTo) {
			owner.push(l.name);
		}
	}
	while (owner.length < TILES) {
		owner.push(languages[0]?.name ?? '');
	}
	const tiles = owner.map((lang, i) => ({
		x: 70 + (i % COLS) * 34 + (Math.floor(i / COLS) % 2) * 17, y: 22 + Math.floor(i / COLS) * 30, lang,
	}));

	const tile = (t: { x: number; y: number; lang: string }) =>
		`<rect class="tile k-${(PALETTE[t.lang] ?? NEUTRAL)[0]}" x="${t.x}" y="${t.y}" width="22" height="16" rx="3"/>`;
	const out: string[] = [];
	const primary = languages[0]?.name;
	if (primary === 'python') {
		out.push(...snake(rand, tiles, owner, destinations, H));
	} else if (primary === 'go') {
		out.push(...lanes(rand, tiles));
	} else {
		out.push(...network(rand, tiles, owner, destinations, H));
	}
	// tiles last but one: the snake's tail and the lanes start underneath them
	out.splice(out.findIndex(x => x.startsWith('<!--tiles-->')), 1, ...tiles.map(tile));
	// anchored left, so the file tiles stay whole and a narrow panel crops only the far right; the language's name is
	// page text pinned to the right edge (never cropped), in a gradient of its two colours, with its file extension under it
	const lang = languages[0]?.name ?? '';
	const name = LANGUAGE_TITLES[lang];
	return `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMinYMid slice" aria-hidden="true" focusable="false">${out.join('')}</svg>`
		+ (name ? `<div class="mark" aria-hidden="true"><span class="name g-${lang}">${name}</span><span class="ext">${EXTENSION[lang]} files</span></div>` : '');
}

/** "Python 82% · Go 12% · TypeScript 6%", or "Python" alone; languages under 1% of the files are left out */
export function languageLine(languages: LanguageShare[]): { name: string; text: string }[] {
	const total = languages.reduce((t, l) => t + l.files, 0);
	if (!total) {
		return [];
	}
	if (languages.length === 1) {
		return [{ name: languages[0].name, text: LANGUAGE_TITLES[languages[0].name] ?? languages[0].name }];
	}
	return languages.filter(l => l.files / total >= 0.01)
		.map(l => ({ name: l.name, text: `${LANGUAGE_TITLES[l.name] ?? l.name} ${Math.round(l.files / total * 100)}%` }));
}
