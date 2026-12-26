import assert from 'node:assert/strict';
import vm from 'node:vm';
import { test } from 'node:test';
import { PANELS, getStorage, headScript, readCollapsed, writeCollapsed } from '../src/panel-state.mjs';

const memory = (init = {}) => {
  const data = { ...init };
  return {
    getItem: (k) => (k in data ? data[k] : null),
    setItem: (k, v) => { data[k] = String(v); },
    removeItem: (k) => { delete data[k]; },
    data,
  };
};
const blocked = {
  getItem() { throw new Error('SecurityError'); },
  setItem() { throw new Error('QuotaExceededError'); },
  removeItem() { throw new Error('SecurityError'); },
};

test('write then read round-trips for each panel and clears on expand', () => {
  const s = memory();
  for (const panel of Object.keys(PANELS)) {
    assert.equal(readCollapsed(s, panel), false);
    assert.equal(writeCollapsed(s, panel, true), true);
    assert.equal(readCollapsed(s, panel), true);
    assert.equal(writeCollapsed(s, panel, false), true);
    assert.equal(readCollapsed(s, panel), false);
  }
  assert.deepEqual(s.data, {});
});

test('a blocked or missing storage never throws and reads as expanded', () => {
  assert.equal(readCollapsed(blocked, 'sidebar'), false);
  assert.equal(writeCollapsed(blocked, 'toc', true), false);
  assert.equal(readCollapsed(null, 'sidebar'), false);
  assert.equal(writeCollapsed(null, 'sidebar', true), false);
  const throwing = { get localStorage() { throw new Error('SecurityError'); } };
  assert.equal(getStorage(throwing), null);
  assert.equal(getStorage({ localStorage: memory() }) !== null, true);
});

function runHead(storage) {
  const attrs = {};
  const win = {};
  if (storage === 'throws') Object.defineProperty(win, 'localStorage', { get() { throw new Error('SecurityError'); } });
  else win.localStorage = storage;
  const ctx = { window: win, document: { documentElement: { setAttribute: (k, v) => { attrs[k] = v; } } } };
  vm.runInNewContext(headScript(), ctx);
  return attrs;
}

test('head script sets only the attributes of panels that were saved as collapsed', () => {
  assert.deepEqual(runHead(memory()), {});
  assert.deepEqual(runHead(memory({ [PANELS.sidebar.key]: '1' })), { 'data-pr-sidebar': 'collapsed' });
  assert.deepEqual(runHead(memory({ [PANELS.toc.key]: '1', [PANELS.sidebar.key]: '1' })), {
    'data-pr-sidebar': 'collapsed',
    'data-pr-toc': 'collapsed',
  });
  assert.deepEqual(runHead(memory({ [PANELS.sidebar.key]: '0' })), {});
});

test('head script survives blocked storage and stays valid ES5 without template syntax', () => {
  assert.deepEqual(runHead(blocked), {});
  assert.deepEqual(runHead('throws'), {});
  const src = headScript();
  assert.ok(!/=>|`|\blet\b|\bconst\b/.test(src), src);
});
