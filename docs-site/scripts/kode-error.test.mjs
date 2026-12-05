import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { buildPage, extractSections, readProblemKodeDown } from './kode-error.mjs';

const specText = readFileSync(new URL('../../backend/openapi/downstream-api.yaml', import.meta.url), 'utf8');

test('readProblemKodeDown returns the 16 downstream codes in spec order', () => {
  const codes = readProblemKodeDown(specText);
  assert.equal(codes.length, 16);
  assert.equal(codes[0], 'tidak_terautentikasi');
  assert.equal(codes[15], 'tidak_ditemukan');
});

test('buildPage leaves out codes that are not in the code list', () => {
  const md = '# Judul\n\nintro\n\n# a_satu\n\n400. Satu.\n\n# kredensial_salah\n\n401. Admin saja.\n';
  const page = buildPage(['a_satu'], extractSections(md));
  assert.ok(page.includes('a_satu'));
  assert.ok(!page.includes('kredensial_salah'));
});

test('buildPage throws naming the first code without a section', () => {
  const sections = extractSections('# a_satu\n\nisi\n');
  assert.throws(() => buildPage(['a_satu', 'kode_hilang', 'lain_hilang'], sections), /kode_hilang/);
});

test('buildPage escapes braces and angle brackets outside inline code', () => {
  const sections = extractSections('# a_satu\n\nPath {x} dan <y>, tetapi `{z}` dan `<w>` tetap.\n');
  const page = buildPage(['a_satu'], sections);
  assert.ok(page.includes('\\{x\\}'));
  assert.ok(page.includes('\\<y\\>'));
  assert.ok(page.includes('`{z}`'));
  assert.ok(page.includes('`<w>`'));
  assert.ok(!/(^|[^\\])[{<]x|(^|[^\\])<y/.test(page));
});

test('each code is an h2 heading, in spec order, with a slug-safe name', () => {
  const codes = readProblemKodeDown(specText);
  const masalah = readFileSync(new URL('../../docs/masalah.md', import.meta.url), 'utf8');
  const page = buildPage(codes, extractSections(masalah));
  const headings = page.split('\n').filter((l) => l.startsWith('## '));
  assert.deepEqual(headings, codes.map((c) => `## ${c}`));
  // Lowercase letters, digits and underscores keep their form in a Docusaurus heading slug.
  for (const c of codes) assert.match(c, /^[a-z0-9_]+$/);
});

test('buildPage escapes a leading "NNN." on every paragraph, not only the first', () => {
  const sections = extractSections('# a_satu\n\n401. Pertama.\n\nTeks biasa.\n\n409. Kedua.\n');
  const page = buildPage(['a_satu'], sections);
  assert.ok(page.includes('401\\. Pertama.'));
  assert.ok(page.includes('409\\. Kedua.'));
});

test('buildPage keeps <https://...> autolinks unescaped', () => {
  const sections = extractSections('# a_satu\n\nLihat <https://contoh.id/x> dan <y>.\n');
  const page = buildPage(['a_satu'], sections);
  assert.ok(page.includes('<https://contoh.id/x>'));
  assert.ok(page.includes('\\<y\\>'));
});

test('readProblemKodeDown throws when the schema or enum is missing', () => {
  assert.throws(() => readProblemKodeDown('components:\n  schemas: {}\n'), /ProblemKodeDown/);
  assert.throws(
    () => readProblemKodeDown('components:\n  schemas:\n    ProblemKodeDown:\n      type: string\n'),
    /ProblemKodeDown/,
  );
});

test('extractSections throws on a duplicate heading, naming it', () => {
  assert.throws(() => extractSections('# a_satu\n\nx\n\n# a_satu\n\ny\n'), /a_satu/);
});
