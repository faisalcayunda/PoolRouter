import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { createRequire } from 'node:module';
import { EXPLORER_GROUPS, OPERATION_LABELS } from '../src/operation-meta.mjs';
import { buildExplorerData } from './explorer-data.mjs';

const { parse } = createRequire(import.meta.url)('yaml');
const specText = readFileSync(new URL('../../backend/openapi/downstream-api.yaml', import.meta.url), 'utf8');
const real = buildExplorerData(specText, { labels: OPERATION_LABELS, groups: EXPLORER_GROUPS });
const allOps = real.groups.flatMap((g) => g.operations);
const byId = Object.fromEntries(allOps.map((o) => [o.operationId, o]));

// Every example value that exists anywhere in the YAML, serialised, to prove nothing is invented.
function collectExamples(node, out = new Set()) {
  if (Array.isArray(node)) node.forEach((n) => collectExamples(n, out));
  else if (node && typeof node === 'object') {
    for (const [k, v] of Object.entries(node)) {
      if (k === 'example') out.add(JSON.stringify(v));
      else if (k === 'examples' && v && typeof v === 'object') {
        for (const e of Object.values(v)) if (e && 'value' in e) out.add(JSON.stringify(e.value));
      }
      collectExamples(v, out);
    }
  }
  return out;
}
const yamlExamples = collectExamples(parse(specText));

test('real spec: six operations plus the requestTerminal webhook, grouped, with spec methods and paths', () => {
  assert.equal(allOps.length, 7);
  const sig = (o) => `${o.method} ${o.path}`;
  assert.equal(sig(byId.issueToken), 'POST /v1/oauth/token');
  assert.equal(sig(byId.getEndpointContract), 'GET /v1/endpoints/{endpoint_id}/contract');
  assert.equal(sig(byId.submitSync), 'POST /v1/endpoints/{endpoint_id}/sync');
  assert.equal(sig(byId.enqueueAsync), 'POST /v1/endpoints/{endpoint_id}/async');
  assert.equal(sig(byId.getRequest), 'GET /v1/requests/{queue_id}');
  assert.equal(sig(byId.cancelRequest), 'POST /v1/requests/{queue_id}/cancel');
  assert.equal(byId.requestTerminal.kind, 'webhook');
  assert.equal(byId.requestTerminal.path, null);
  assert.equal(byId.requestTerminal.method, 'POST');
  assert.equal(byId.issueToken.label, OPERATION_LABELS.issueToken);
  assert.deepEqual(real.groups.map((g) => g.id), EXPLORER_GROUPS.map((g) => g.id));
});

test('real spec: every emitted body and request example is an example value from the YAML', () => {
  let bodies = 0;
  for (const op of allOps) {
    if (op.request) {
      assert.ok(yamlExamples.has(JSON.stringify(op.request.example)), `${op.operationId} request example`);
      bodies += 1;
    }
    for (const r of op.responses) {
      assert.ok(yamlExamples.has(JSON.stringify(r.body)), `${op.operationId} ${r.status ?? ''} ${r.key ?? ''}`);
      bodies += 1;
    }
  }
  assert.ok(bodies > 30, `expected many examples, got ${bodies}`);
});

test('real spec: statuses without an example are not emitted, several examples per status are kept', () => {
  // getEndpointContract gained a 200 example in the spec; it must now be emitted, from the YAML only.
  assert.ok(byId.getEndpointContract.responses.some((r) => r.status === 200), 'contract 200 example is emitted once the spec has it');
  const statuses = byId.getRequest.responses.filter((r) => r.status === 200).map((r) => r.key);
  assert.deepEqual([...statuses].sort(), ['cancelled', 'done', 'expired', 'failed', 'processing', 'queued']);
  assert.deepEqual(byId.issueToken.responses.map((r) => r.status), [200, 400, 401, 429]);
  // a response that only exists through components.responses ($ref) is resolved
  assert.ok(byId.submitSync.responses.some((r) => r.status === 401 && r.key === 'unauthenticated'));
  // webhook bodies come from the request body examples and carry no HTTP status
  assert.deepEqual(byId.requestTerminal.responses.map((r) => [r.status, r.key]), [[null, 'cancelled'], [null, 'done']]);
});

const fixture = `
openapi: 3.1.0
paths:
  /a:
    get:
      operationId: opA
      responses:
        '200':
          description: no example here
          content:
            application/json:
              schema: { type: object }
        '404':
          $ref: '#/components/responses/NotFound'
        '429':
          description: single example
          content:
            application/json:
              example: { kode: satu }
  /b:
    post:
      operationId: opB
      requestBody:
        content:
          application/x-www-form-urlencoded:
            example: { grant_type: x }
      responses:
        '204': { description: empty }
components:
  responses:
    NotFound:
      description: missing
      content:
        application/problem+json:
          examples:
            tidak_ditemukan:
              summary: Tidak ada
              value: { kode: tidak_ditemukan }
`;
const fx = { labels: { opA: 'A', opB: 'B' }, groups: [{ id: 'g', label: 'G', operations: ['opA', 'opB'] }] };

test('fixture: missing examples are skipped, $ref and singular example are resolved', () => {
  const [a, b] = buildExplorerData(fixture, fx).groups[0].operations;
  assert.deepEqual(a.responses.map((r) => [r.status, r.key, r.body]), [
    [404, 'tidak_ditemukan', { kode: 'tidak_ditemukan' }],
    [429, null, { kode: 'satu' }],
  ]);
  assert.equal(a.responses[0].summary, 'Tidak ada');
  assert.deepEqual(b.responses, []);
  assert.deepEqual(b.request, { contentType: 'application/x-www-form-urlencoded', example: { grant_type: 'x' } });
});

test('fixture: an operation missing from the label map or groups, or a stale entry, throws naming it', () => {
  assert.throws(() => buildExplorerData(fixture, { labels: { opA: 'A' }, groups: fx.groups }), /opB/);
  assert.throws(() => buildExplorerData(fixture, { labels: fx.labels, groups: [{ id: 'g', label: 'G', operations: ['opA'] }] }), /opB/);
  assert.throws(() => buildExplorerData(fixture, { labels: { ...fx.labels, gone: 'X' }, groups: fx.groups }), /gone/);
  assert.throws(() => buildExplorerData(fixture, { labels: fx.labels, groups: [{ id: 'g', label: 'G', operations: ['opA', 'opB', 'nope'] }] }), /nope/);
});
