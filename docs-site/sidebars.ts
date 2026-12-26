import type { SidebarsConfig } from '@docusaurus/plugin-content-docs';

// `docs/api/sidebar.ts` is written by `pnpm gen`.
import apiSidebar from './docs/api/sidebar';

// The tag category is labelled after the tag ("downstream"), and the tag has no
// display-name hook reachable without editing the YAML, so rename it here.
const apiItems = apiSidebar.map((item) =>
  item.type === 'category' ? { ...item, label: 'Operasi' } : item,
);

const sidebars: SidebarsConfig = {
  docs: [
    {
      type: 'category',
      label: 'Panduan',
      className: 'pr-cat-guides',
      collapsible: false,
      items: ['index', 'mulai-cepat', 'panduan-integrasi', 'autentikasi', 'sync-vs-async', 'webhook', 'idempotensi-dan-batas-laju'],
    },
    {
      type: 'category',
      label: 'Referensi',
      className: 'pr-cat-reference',
      collapsible: false,
      items: [...apiItems, 'kode-error'],
    },
  ],
};

export default sidebars;
