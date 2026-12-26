import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';

// Site-visible Indonesian copy sources. Generated pages and the English README are out of scope.
const root = new URL('../', import.meta.url);
const files = [
  ...readdirSync(new URL('docs/', root)).filter((f) => f.endsWith('.md') && f !== 'kode-error.md').map((f) => `docs/${f}`),
  'src/pages/index.tsx',
  'src/components/ApiExplorer/index.tsx',
  'scripts/kode-error.mjs',
  'i18n/id/code.json',
];

test('visible copy has no em dash, en dash or spaced double hyphen', () => {
  for (const f of files) {
    const lines = readFileSync(new URL(f, root), 'utf8').split('\n');
    lines.forEach((line, i) => assert.ok(!/[\u2013\u2014]| -- /.test(line), `${f}:${i + 1} ${line.trim().slice(0, 80)}`));
  }
});

test('guides do not bold key terms or use inline-header bullets', () => {
  for (const f of files.filter((x) => x.startsWith('docs/'))) {
    const text = readFileSync(new URL(f, root), 'utf8');
    assert.ok(!/\*\*[^*]+\*\*/.test(text), `${f} has bold text`);
  }
});

test('the explorer states that responses are spec examples and never claims a real call', () => {
  const src = readFileSync(new URL('src/components/ApiExplorer/index.tsx', root), 'utf8');
  assert.match(src, /bukan panggilan nyata/);
  assert.match(src, /bukan pengiriman nyata/);
  assert.ok(!/>\s*Kirim\b|Mengirim/.test(src), 'a button or status that sounds like a real request');
});

// Technical terms are written in English, the way Indonesian engineers write them. The left
// side of the glossary (Indonesian) must not appear as a whole word in prose. Common suffixes
// (-nya, -an, -kan, -lah, -kah, -i) are covered, so "permintaannya" is caught too.
const GLOSSARY = [
  'permintaan', 'respons', 'antrean', 'kuota', 'sinkron', 'asinkron', 'tanda\\s+tangan', 'kredensial',
  'rahasia', 'batas\\s+laju', 'idempotensi', 'pengiriman\\s+ulang', 'percobaan\\s+ulang', 'meminta\\s+ulang',
  'mengirim\\s+ulang', 'kirim\\s+ulang', 'mencoba\\s+lagi', 'status\\s+akhir', 'penolakan', 'kontrak', 'sidik',
  'jendela', 'kode\\s+error', 'kedaluwarsa', 'spesifikasi',
  // not in the owner's list, converted for the same reason (engineers say them in English)
  'kunci', 'pembatas', 'prefiks', 'ditandatangani', 'alamat\\s+dasar', 'variabel\\s+lingkungan', 'mengulang\\s+request',
];
// Only Indonesian suffixes count, so English words that start the same (like 'responses') pass.
const TERM = new RegExp(`(?<![\\p{L}\\p{N}_])(?:${GLOSSARY.join('|')})(?:nya|an|kan|lah|kah|i)?(?![\\p{L}\\p{N}_])`, 'giu');

// Unavoidable cases, each justified. A line is skipped when it contains the quoted text.
const ALLOW = [
  // Internal ids and doc ids that double as URL slugs or hash anchors. They are never shown
  // as text and must not change, so links stay stable.
  { file: 'src/operation-meta.mjs', text: "id: 'sinkron'" },
  { file: 'src/operation-meta.mjs', text: "id: 'asinkron'" },
  { file: 'sidebars.ts', text: "'idempotensi-dan-batas-laju'" },
];

/** Prose only: no code fences, inline code, link targets, URL paths or import lines. */
function prose(text) {
  return text
    .replace(/```[\s\S]*?```/g, '')
    .replace(/`[^`\n]*`/g, '')
    .replace(/\]\([^)]*\)/g, ']')
    .replace(/'\/[^']*'/g, "''")
    .replace(/^import .*$/gm, '');
}

test('technical terms are in English: no glossary term in prose, home page, explorer or labels', () => {
  const targets = [
    ...readdirSync(new URL('docs/', root)).filter((f) => f.endsWith('.md') && f !== 'kode-error.md').map((f) => `docs/${f}`),
    'src/pages/index.tsx',
    'src/components/ApiExplorer/index.tsx',
    'src/operation-meta.mjs',
    'sidebars.ts',
    'scripts/kode-error.mjs',
  ];
  const hits = [];
  for (const f of targets) {
    prose(readFileSync(new URL(f, root), 'utf8')).split('\n').forEach((line, i) => {
      for (const m of line.matchAll(TERM)) {
        if (ALLOW.some((a) => a.file === f && line.includes(a.text))) continue;
        hits.push(`${f}:${i + 1} "${m[0]}" in: ${line.trim().slice(0, 90)}`);
      }
    });
  }
  assert.equal(hits.length, 0, `${hits.length} glossary hits:\n${hits.join('\n')}`);
});
