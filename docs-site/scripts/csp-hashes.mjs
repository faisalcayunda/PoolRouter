// Prints the CSP script-src hash sources ('sha256-...') for every executable inline <script>
// in a Docusaurus build, one line, space separated. Used by the docs-site Containerfile so the
// CSP can stay free of 'unsafe-inline' for scripts. Usage: node scripts/csp-hashes.mjs <build dir>
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT = /<script(\s[^>]*)?>([\s\S]*?)<\/script>/g;
const EXECUTABLE_TYPE = /^(|text\/javascript|application\/javascript|module)$/i;

/** Hash sources of the inline, executable scripts in one HTML document (deduplicated, sorted). */
export function inlineScriptHashes(html) {
  const out = new Set();
  for (const [, attrs = '', body] of html.matchAll(SCRIPT)) {
    if (/\ssrc\s*=/i.test(attrs) || body === '') continue;
    const type = /\stype\s*=\s*["']?([^"'\s>]*)/i.exec(attrs)?.[1] ?? '';
    if (!EXECUTABLE_TYPE.test(type)) continue;
    out.add(`'sha256-${createHash('sha256').update(body, 'utf8').digest('base64')}'`);
  }
  return [...out].sort();
}

function* htmlFiles(dir) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) yield* htmlFiles(p);
    else if (e.name.endsWith('.html')) yield p;
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = process.argv[2];
  if (!dir) throw new Error('usage: node scripts/csp-hashes.mjs <build dir>');
  const all = new Set();
  for (const f of htmlFiles(dir)) for (const h of inlineScriptHashes(readFileSync(f, 'utf8'))) all.add(h);
  if (all.size === 0) throw new Error(`no inline scripts found in ${dir}: build output unexpected`);
  console.log([...all].sort().join(' '));
}
