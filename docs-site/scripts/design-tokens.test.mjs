import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (f) => readFileSync(new URL(`../${f}`, import.meta.url), 'utf8');
const SOURCES = ['src/css/custom.css', 'src/components/ApiExplorer/styles.module.css', 'src/components/PanelToggle/styles.module.css'];

test('retired indigo, lavender and the violet gradient end are gone from docs styles and logos', () => {
  const retired = ['#4945ff', '#271fe0', '#7b79ff', '#d9d8ff', '#f0f0ff', '#7c3aed', 'poppins'];
  for (const f of [...SOURCES, 'src/pages/index.tsx', 'static/img/logo.svg', 'static/img/logo-dark.svg']) {
    const text = read(f).toLowerCase();
    for (const c of retired) assert.ok(!text.includes(c), `${f} still has ${c}`);
  }
});

test('every :hover rule sits inside the (hover: hover) and (pointer: fine) gate', () => {
  for (const f of SOURCES) {
    const css = read(f).replace(/\/\*[\s\S]*?\*\//g, '');
    let depth = 0;
    let gateDepth = -1;
    for (const line of css.split('\n')) {
      if (/@media\s*\(hover:\s*hover\)\s*and\s*\(pointer:\s*fine\)/.test(line)) gateDepth = depth;
      if (/:hover/.test(line) && !/^\s*--/.test(line) && /[{,]\s*$/.test(line)) assert.ok(gateDepth >= 0 && depth > gateDepth, `${f}: ungated ${line.trim()}`);
      depth += (line.match(/{/g) || []).length - (line.match(/}/g) || []).length;
      if (gateDepth >= 0 && depth <= gateDepth) gateDepth = -1;
    }
  }
});

test('no layout property is animated and nothing uses transition: all or a hard-coded ease', () => {
  for (const f of SOURCES) {
    const css = read(f).replace(/\/\*[\s\S]*?\*\//g, '');
    for (const m of css.matchAll(/transition(?:-property)?\s*:([^;]+);/g)) {
      assert.ok(!/\b(width|height|flex-basis|max-width|margin|padding|all)\b/.test(m[1]), `${f}: transition ${m[1].trim()}`);
    }
    assert.ok(!/cubic-bezier\(0\.16, 1, 0\.3, 1\)/.test(css), `${f} keeps the old easing`);
    assert.ok(!/backdrop-filter|radial-gradient|text-transform:\s*uppercase/.test(css), `${f} has a banned effect`);
  }
});

test('the panel toggle only animates for pointer clicks (event.detail > 0)', () => {
  const src = read('src/components/PanelToggle/index.tsx');
  assert.match(src, /e\.detail > 0/);
  assert.match(read('src/css/custom.css'), /html\[data-pr-motion='pointer'\]/);
});

test('the landing has no kicker, grid or gradient word', () => {
  const tsx = read('src/pages/index.tsx');
  assert.ok(!/eyebrow|__label|<span>PoolRouter<\/span>/.test(tsx));
  assert.ok(!/gradient/.test(read('src/css/custom.css')));
});

test('hanken grotesk is pinned to the version the admin UI uses', () => {
  const docs = JSON.parse(read('package.json'));
  const admin = JSON.parse(readFileSync(new URL('../../frontend/package.json', import.meta.url), 'utf8'));
  assert.equal(docs.dependencies['@fontsource-variable/hanken-grotesk'], admin.dependencies['@fontsource-variable/hanken-grotesk']);
  assert.equal(docs.dependencies['@fontsource/poppins'], undefined);
});

test('border radius stays on the 6 / 8 / 12 / full scale (no 4px or 10px)', () => {
  for (const f of SOURCES) {
    const css = read(f).replace(/\/\*[\s\S]*?\*\//g, '');
    for (const m of css.matchAll(/border-radius:\s*([^;]+);/g)) assert.ok(!/\b(4|10|16|20)px\b/.test(m[1]), `${f}: border-radius ${m[1].trim()}`);
  }
});
