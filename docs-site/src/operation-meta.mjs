// Single source for the short operation labels and the API Explorer grouping.
// Imported by docusaurus.config.ts (sidebar and page titles), scripts/explorer-data.mjs
// and, through the generated explorer.json, the landing page component.

/** operationId to short label. */
export const OPERATION_LABELS = {
  issueToken: 'Ambil token',
  getEndpointContract: 'Endpoint contract',
  submitSync: 'Kirim request sync',
  enqueueAsync: 'Kirim request async',
  getRequest: 'Cek status request',
  cancelRequest: 'Batalkan request',
  requestTerminal: 'Webhook terminal status',
};

/** Tabs of the landing API Explorer: every operationId appears in exactly one group. */
export const EXPLORER_GROUPS = [
  { id: 'dasar', label: 'Dasar', operations: ['issueToken', 'getEndpointContract'] },
  { id: 'sinkron', label: 'Sync', operations: ['submitSync'] },
  { id: 'asinkron', label: 'Async', operations: ['enqueueAsync', 'getRequest', 'cancelRequest'] },
  { id: 'webhook', label: 'Webhook', operations: ['requestTerminal'] },
];
