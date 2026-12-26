import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { inlineScriptHashes } from './csp-hashes.mjs';

const h = (s) => `'sha256-${createHash('sha256').update(s, 'utf8').digest('base64')}'`;

test('hashes inline executable scripts exactly as written, once each', () => {
  const html = '<script>a()</script><p>x</p><script type="text/javascript">b()</script><script>a()</script>';
  assert.deepEqual(inlineScriptHashes(html), [h('a()'), h('b()')].sort());
});

test('skips external, data and empty scripts', () => {
  const html = '<script src="/a.js"></script><script type="application/ld+json">{"a":1}</script><script></script>';
  assert.deepEqual(inlineScriptHashes(html), []);
});
