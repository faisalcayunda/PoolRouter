/**
 * Index of the example the API Explorer shows first for an operation: the first 2xx example,
 * otherwise the lowest status (webhook examples have no status, so the first one).
 */
export function defaultExampleIndex(examples) {
  if (examples.length === 0) return 0;
  const ok = examples.findIndex((e) => e.status !== null && e.status >= 200 && e.status < 300);
  if (ok >= 0) return ok;
  let best = 0;
  examples.forEach((e, i) => {
    if (e.status !== null && (examples[best].status === null || e.status < examples[best].status)) best = i;
  });
  return best;
}
