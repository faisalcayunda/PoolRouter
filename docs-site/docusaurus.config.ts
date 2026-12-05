import type * as Preset from '@docusaurus/preset-classic';
import type { Config } from '@docusaurus/types';
import type * as OpenApiPlugin from 'docusaurus-plugin-openapi-docs';
import { createInfoPageMD } from 'docusaurus-plugin-openapi-docs/lib/markdown';

// Short Indonesian labels per operationId. The YAML `summary` is a long multi-line
// text, so it would otherwise become the sidebar label, page title and heading.
const OPERATION_LABELS: Record<string, string> = {
  issueToken: 'Ambil token',
  getEndpointKontrak: 'Kontrak endpoint',
  submitSync: 'Kirim sinkron',
  enqueueAsync: 'Kirim asinkron',
  getRequest: 'Cek status permintaan',
  cancelRequest: 'Batalkan permintaan',
  requestTerminal: 'Webhook status akhir',
};

const config: Config = {
  title: 'PoolRouter',
  tagline: 'Dokumentasi API downstream PoolRouter',
  favicon: 'img/logo.svg',
  // Placeholder: set the real site URL before any deploy.
  url: 'https://docs.example.invalid',
  baseUrl: '/',
  onBrokenLinks: 'throw',
  onBrokenAnchors: 'throw',
  markdown: { format: 'detect' },
  i18n: { defaultLocale: 'id', locales: ['id'] },

  presets: [
    [
      'classic',
      {
        docs: {
          routeBasePath: '/',
          sidebarPath: './sidebars.ts',
          docItemComponent: '@theme/ApiItem',
        },
        blog: false,
        theme: { customCss: './src/css/custom.css' },
      } satisfies Preset.Options,
    ],
  ],

  plugins: [
    'docusaurus-plugin-sass',
    [
      'docusaurus-plugin-openapi-docs',
      {
        id: 'api',
        docsPluginId: 'classic',
        config: {
          api: {
            specPath: '../backend/openapi/downstream-api.yaml',
            outputDir: 'docs/api',
            hideSendButton: true,
            // Copy of the plugin's default front matter template (lib/index.js) with the
            // hard-coded `sidebar_label: Introduction` of the info page translated.
            template: 'api-template.mustache',
            sidebarOptions: {
              groupPathsBy: 'tag',
              sidebarGenerators: {
                // Same shape as the plugin default, with a short label. The plugin builds
                // the sidebar before it renders the pages and reuses the same item objects,
                // so setting `title` here also shortens the page <title> and heading. The
                // original summary moves into the description so it stays on the page.
                createDocItem: (item, { sidebarOptions: { customProps }, basePath }) => {
                  if (item.type !== 'api') {
                    throw new Error(`Unexpected ${item.type} item: schema pages are not enabled`);
                  }
                  const { operationId, summary, method } = item.api;
                  item.title = OPERATION_LABELS[operationId ?? ''] ?? operationId ?? item.title;
                  item.api.description ||= summary;
                  return {
                    type: 'doc',
                    id: basePath === '' ? item.id : `${basePath}/${item.id}`,
                    label: item.title,
                    customProps,
                    className: `api-method ${method}`,
                  };
                },
              },
            },
            markdownGenerators: {
              // The "Authentication" heading is hard-coded in the plugin.
              createInfoPageMD: (page) => {
                const md = createInfoPageMD(page);
                const out = md.replace('children={"Authentication"}', 'children={"Autentikasi"}');
                if (out === md && page.securitySchemes) {
                  throw new Error('Authentication heading not found in the generated info page');
                }
                return out;
              },
            },
          } satisfies OpenApiPlugin.Options,
        },
      },
    ],
  ],
  themes: [
    'docusaurus-theme-openapi-docs',
    [
      '@easyops-cn/docusaurus-search-local',
      {
        // lunr-languages has no Indonesian module, so keep the base English
        // pipeline and switch off its English stemmer and stop words.
        language: ['en'],
        removeDefaultStemmer: true,
        removeDefaultStopWordFilter: true,
        docsRouteBasePath: '/',
        indexBlog: false,
        hashed: true,
      },
    ],
  ],

  themeConfig: {
    colorMode: { respectPrefersColorScheme: true },
    navbar: {
      title: 'PoolRouter',
      logo: { alt: 'PoolRouter', src: 'img/logo.svg' },
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
