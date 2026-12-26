import type * as Preset from '@docusaurus/preset-classic';
import type { Config } from '@docusaurus/types';
import type * as OpenApiPlugin from 'docusaurus-plugin-openapi-docs';
import { createInfoPageMD } from 'docusaurus-plugin-openapi-docs/lib/markdown';
import { OPERATION_LABELS } from './src/operation-meta.mjs';
import { headScript } from './src/panel-state.mjs';
import { darkTheme, lightTheme } from './src/prism-themes.mjs';

// Site address and base path come from the environment so one build can live under a gateway
// path (the image builds with DOCS_BASE_URL=/docs/). Defaults suit `pnpm start` and `pnpm build`.
const siteUrl = process.env.DOCS_SITE_URL ?? 'http://localhost:3000';
const baseUrl = process.env.DOCS_BASE_URL ?? '/';
if (!/^\/([^/\s]+\/)*$/.test(baseUrl)) {
  throw new Error(`DOCS_BASE_URL must start and end with "/" (got "${baseUrl}")`);
}
// Navbar activeBaseRegex is matched against the raw location.pathname, which includes baseUrl.
const guideSlugs = '(pengantar|mulai-cepat|panduan-integrasi|autentikasi|sync-vs-async|webhook|idempotensi-dan-batas-laju)';

const config: Config = {
  title: 'PoolRouter',
  tagline: 'Dokumentasi API downstream PoolRouter',
  favicon: 'img/favicon.svg',
  url: siteUrl,
  baseUrl,
  onBrokenLinks: 'throw',
  onBrokenAnchors: 'throw',
  markdown: { format: 'detect' },
  // Restores the collapsed sidebar and TOC before first paint (no layout flash).
  clientModules: ['./src/client/a11y.ts'],
  headTags: [
    { tagName: 'script', attributes: {}, innerHTML: headScript() },
    { tagName: 'link', attributes: { rel: 'icon', href: `${baseUrl}img/favicon.ico`, sizes: '32x32' } },
    { tagName: 'link', attributes: { rel: 'apple-touch-icon', href: `${baseUrl}img/apple-touch-icon.png` } },
    { tagName: 'meta', attributes: { name: 'theme-color', content: '#071e49' } },
  ],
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
    prism: {
      theme: lightTheme,
      darkTheme,
      additionalLanguages: ['bash'],
    },
    navbar: {
      title: 'PoolRouter',
      logo: { alt: 'PoolRouter', src: 'img/logo.svg', srcDark: 'img/logo-dark.svg' },
      items: [
        // Only the guide slugs count as "Panduan": the 404 and search pages must not light it up.
        {
          to: '/pengantar',
          label: 'Panduan',
          position: 'left',
          activeBaseRegex: `^${baseUrl}${guideSlugs}/?$`,
        },
        { to: '/api/poolrouter-downstream-api', label: 'Referensi API', position: 'left', activeBasePath: '/api' },
        { to: '/kode-error', label: 'Error code', position: 'left' },
      ],
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
