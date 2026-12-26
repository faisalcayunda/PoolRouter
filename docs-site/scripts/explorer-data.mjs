import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { parse } from 'yaml';
import { EXPLORER_GROUPS, OPERATION_LABELS } from '../src/operation-meta.mjs';

const METHODS = ['get', 'put', 'post', 'delete', 'patch'];

function makeDeref(spec) {
  return function deref(node) {
    let cur = node;
    while (cur && typeof cur === 'object' && typeof cur.$ref === 'string') {
      cur = cur.$ref.replace(/^#\//, '').split('/').reduce((a, k) => a?.[k], spec);
    }
    return cur;
  };
}

/** The first media type with an `example` or `examples` value, expanded into plain entries. */
function mediaExamples(content) {
  for (const [contentType, media] of Object.entries(content ?? {})) {
    if (media?.examples && typeof media.examples === 'object') {
      const list = Object.entries(media.examples)
        .filter(([, e]) => e && 'value' in e)
        .map(([key, e]) => ({ contentType, key, summary: e.summary ?? null, body: e.value }));
      if (list.length) return list;
    }
    if (media && 'example' in media) return [{ contentType, key: null, summary: null, body: media.example }];
  }
  return [];
}

function buildOperation(operationId, method, path, kind, op, labels, deref) {
  const reqMedia = Object.entries(op.requestBody?.content ?? {}).find(([, m]) => m && 'example' in m);
  const request = reqMedia ? { contentType: reqMedia[0], example: reqMedia[1].example } : null;
  let responses;
  if (kind === 'webhook') {
    // A webhook is delivered, not answered: its examples are the request body variants.
    responses = mediaExamples(op.requestBody?.content).map((e) => ({ status: null, ...e }));
  } else {
    responses = Object.entries(op.responses ?? {}).flatMap(([status, r]) =>
      mediaExamples(deref(r)?.content).map((e) => ({ status: Number(status), ...e })),
    );
  }
  return { operationId, label: labels[operationId], kind, method: method.toUpperCase(), path, request, responses };
}

/**
 * Builds the landing page API Explorer data from the OpenAPI text. Only `example` and
 * `examples` values are emitted; nothing is generated. Throws when the label map or the
 * groups and the spec disagree, naming the operation.
 */
export function buildExplorerData(specYamlText, { labels = OPERATION_LABELS, groups = EXPLORER_GROUPS } = {}) {
  const spec = parse(specYamlText);
  const deref = makeDeref(spec);
  const found = new Map();
  for (const [path, item] of Object.entries(spec.paths ?? {})) {
    for (const m of METHODS) {
      const op = item?.[m];
      if (op?.operationId) found.set(op.operationId, [m, path, 'operation', op]);
    }
  }
  for (const item of Object.values(spec.webhooks ?? {})) {
    for (const m of METHODS) {
      const op = item?.[m];
      if (op?.operationId) found.set(op.operationId, [m, null, 'webhook', op]);
    }
  }
  const grouped = new Set(groups.flatMap((g) => g.operations));
  for (const id of found.keys()) {
    if (!labels[id]) throw new Error(`Operation "${id}" has no short label in src/operation-meta.mjs`);
    if (!grouped.has(id)) throw new Error(`Operation "${id}" is in no EXPLORER_GROUPS entry`);
  }
  for (const id of [...Object.keys(labels), ...grouped]) {
    if (!found.has(id)) throw new Error(`"${id}" in src/operation-meta.mjs is not an operationId in the spec`);
  }
  return {
    groups: groups.map((g) => ({
      id: g.id,
      label: g.label,
      operations: g.operations.map((id) => {
        const [m, path, kind, op] = found.get(id);
        return buildOperation(id, m, path, kind, op, labels, deref);
      }),
    })),
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const spec = readFileSync(new URL('../../backend/openapi/downstream-api.yaml', import.meta.url), 'utf8');
  const data = buildExplorerData(spec);
  const outDir = new URL('../src/data/', import.meta.url);
  mkdirSync(outDir, { recursive: true });
  writeFileSync(new URL('explorer.json', outDir), JSON.stringify(data, null, 2) + '\n');
  const n = data.groups.flatMap((g) => g.operations);
  console.log(`Wrote src/data/explorer.json (${n.length} operations, ${n.reduce((s, o) => s + o.responses.length, 0)} examples)`);
}
