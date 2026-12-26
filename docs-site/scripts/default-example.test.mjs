import assert from 'node:assert/strict';
import { test } from 'node:test';
import { defaultExampleIndex } from '../src/default-example.mjs';

const ex = (status, key = null) => ({ status, key, body: {} });

test('picks the first 2xx example when there is one', () => {
  assert.equal(defaultExampleIndex([ex(401), ex(200), ex(202)]), 1);
  assert.equal(defaultExampleIndex([ex(200, 'a'), ex(200, 'b'), ex(404)]), 0);
});

test('without a 2xx example it picks the lowest status, not the first listed', () => {
  assert.equal(defaultExampleIndex([ex(503), ex(401), ex(404)]), 1);
  assert.equal(defaultExampleIndex([ex(429, 'x'), ex(400, 'y'), ex(422)]), 1);
});

test('webhook examples have no status and the first one is used', () => {
  assert.equal(defaultExampleIndex([ex(null, 'cancelled'), ex(null, 'done')]), 0);
});

test('an empty list returns 0 so the component can show its empty state', () => {
  assert.equal(defaultExampleIndex([]), 0);
});

test('a 2xx after an earlier lower non-2xx status still wins', () => {
  assert.equal(defaultExampleIndex([ex(100), ex(301), ex(204)]), 2);
});
