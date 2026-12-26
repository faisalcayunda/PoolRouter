import assert from 'node:assert/strict';
import { test } from 'node:test';
import { darkTheme, lightTheme, HIGHLIGHT_BG } from '../src/prism-themes.mjs';

function luminance(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const lin = (c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}
function ratio(a, b) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

for (const [name, theme] of [['light', lightTheme], ['dark', darkTheme]]) {
  test(`prism ${name} theme: every token is at least 4.5:1 on the code and highlight backgrounds`, () => {
    const colours = [theme.plain.color, ...theme.styles.map((s) => s.style.color)];
    for (const bg of [theme.plain.backgroundColor, HIGHLIGHT_BG[name]]) {
      for (const c of colours) assert.ok(ratio(c, bg) >= 4.5, `${name} ${c} on ${bg} is ${ratio(c, bg).toFixed(2)}`);
    }
  });

  test(`prism ${name} theme: bash tokens used by curl samples are all styled`, () => {
    const types = new Set(theme.styles.flatMap((s) => s.types));
    for (const t of ['function', 'variable', 'string', 'parameter', 'comment', 'operator']) {
      assert.ok(types.has(t), `${name} theme does not style ${t}`);
    }
  });
}

test('no retired indigo in the prism themes', () => {
  const text = JSON.stringify([lightTheme, darkTheme]).toLowerCase();
  for (const c of ['#4945ff', '#7b79ff', '#271fe0', '#d9d8ff', '#f0f0ff']) assert.ok(!text.includes(c), c);
});
