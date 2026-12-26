/* eslint-disable no-restricted-syntax -- salinan hex DESIGN.md khusus test, di src/styles/m3/ sesuai pesan aturan. */
/**
 * Nilai dari `DESIGN.md` (sistem desain PoolRouter, navy dan biru interaksi). Hanya dipakai test:
 * sumber kebenaran runtime tetap `color.css` dan `tokens.css`; berkas ini yang dibandingkan dengan keduanya.
 */

/** 48 role warna menurut DESIGN.md: peran M3 tanpa tertiary dan primary-text, plus accent-hover, accent-pressed, brand-navy dan placeholder. */
export const FIGMA_COLOR_ROLES: Record<string, string> = {
  primary: '#0968f6',
  'on-primary': '#ffffff',
  'primary-container': '#e7efff',
  'on-primary-container': '#071e49',
  secondary: '#0968f6',
  'on-secondary': '#ffffff',
  'secondary-container': '#e7efff',
  'on-secondary-container': '#071e49',
  error: '#cb1a14',
  'on-error': '#ffffff',
  'error-container': '#fbeae9',
  'on-error-container': '#9e0a05',
  success: '#04802e',
  'on-success': '#ffffff',
  'success-container': '#e7f6ec',
  'on-success-container': '#036b26',
  warning: '#8a5a00',
  'on-warning': '#ffffff',
  'warning-container': '#f5b546',
  'on-warning-container': '#101928',
  info: '#0968f6',
  'on-info': '#ffffff',
  'info-container': '#e7efff',
  'on-info-container': '#071e49',
  surface: '#ffffff',
  'surface-bright': '#ffffff',
  'surface-container-lowest': '#ffffff',
  'surface-container-low': '#f5f7fb',
  'surface-container': '#f0f2f5',
  'surface-container-high': '#e4e7ec',
  'surface-container-highest': '#d0d5dd',
  'surface-dim': '#d0d5dd',
  'on-surface': '#101928',
  'on-surface-variant': '#475367',
  'inverse-surface': '#101928',
  'inverse-on-surface': '#f5f7fb',
  'inverse-primary': '#3a86f8',
  outline: '#7e8899',
  'outline-variant': '#e4e7ec',
  'outline-soft': '#d0d5dd',
  scrim: '#101928',
  shadow: '#101928',
  accent: '#0968f6',
  'accent-hover': '#085cd8',
  'accent-pressed': '#074eb8',
  'accent-container': '#e7efff',
  'brand-navy': '#071e49',
  placeholder: '#667085',
};

/** Typescale yang diubah spec §3: [ukuran, line-height, weight]; typeface `brand` atau `plain`. */
export const FIGMA_TYPESCALE: Record<
  string,
  { size: string; lineHeight: string; weight: string; font: 'brand' | 'plain' }
> = {
  'headline-large': { size: '25px', lineHeight: '32px', weight: '600', font: 'brand' },
  'headline-medium': { size: '25px', lineHeight: '32px', weight: '600', font: 'brand' },
  'headline-small': { size: '20px', lineHeight: '28px', weight: '700', font: 'brand' },
  'title-large': { size: '20px', lineHeight: '28px', weight: '600', font: 'brand' },
  'title-medium': { size: '18px', lineHeight: '24px', weight: '700', font: 'brand' },
  'title-small': { size: '14px', lineHeight: '20px', weight: '600', font: 'brand' },
  'body-large': { size: '16px', lineHeight: '23px', weight: '400', font: 'plain' },
  'body-medium': { size: '14px', lineHeight: '20px', weight: '400', font: 'plain' },
  'label-large': { size: '14px', lineHeight: '20px', weight: '600', font: 'brand' },
  'label-medium': { size: '14px', lineHeight: '20px', weight: '500', font: 'brand' },
};

/** Shape spec §3: skala DESIGN.md 6 / 8 / 12 / full: large dan extra-large dilipat ke 12. */
export const FIGMA_SHAPE: Record<string, string> = {
  none: '0px',
  'extra-small': '6px',
  small: '8px',
  medium: '12px',
  large: '12px',
  'extra-large': '12px',
  full: '9999px',
};

/** Elevation level1 = Figma Shadow/xs `2:19626` (`tokens.json`). */
export const FIGMA_ELEVATION_LEVEL1 = '0px 1px 2px 0px rgba(16, 24, 40, 0.05)';

/** Pasangan terverifikasi DESIGN.md (tabel kontras): [depan, latar, ambang]. 4,5 untuk teks, 3 untuk kontrol dan fokus. */
export const CONTRAST_PAIRS: ReadonlyArray<readonly [string, string, number]> = [
  // Teks
  ['on-primary', 'primary', 4.5],
  ['brand-navy', 'surface', 4.5],
  ['brand-navy', 'accent-container', 4.5],
  ['brand-navy', 'surface-container-low', 4.5],
  ['brand-navy', 'surface-container', 4.5],
  ['on-primary-container', 'primary-container', 4.5],
  ['on-secondary-container', 'secondary-container', 4.5],
  ['accent', 'surface', 4.5],
  ['accent', 'surface-container-low', 4.5],
  ['on-primary', 'accent-hover', 4.5],
  ['on-primary', 'accent-pressed', 4.5],
  ['on-surface-variant', 'surface', 4.5],
  ['on-surface-variant', 'surface-container-low', 4.5],
  ['on-surface-variant', 'surface-container', 4.5],
  ['on-surface-variant', 'surface-container-high', 4.5],
  ['placeholder', 'surface', 4.5],
  ['placeholder', 'surface-container-low', 4.5],
  ['on-error-container', 'error-container', 4.5],
  ['on-success-container', 'success-container', 4.5],
  ['on-warning-container', 'warning-container', 4.5],
  ['on-info-container', 'info-container', 4.5],
  ['on-error', 'error', 4.5],
  ['on-success', 'success', 4.5],
  ['inverse-on-surface', 'inverse-surface', 4.5],
  ['error', 'surface-container-low', 4.5],
  // Kontrol dan fokus
  ['outline', 'surface', 3],
  ['outline', 'surface-container-low', 3],
  ['accent', 'accent-container', 3],
  ['accent', 'brand-navy', 3],
  ['inverse-primary', 'inverse-surface', 3],
  ['warning', 'warning-container', 3],
];

/** Rasio yang ditulis DESIGN.md, dibulatkan dua desimal; test memastikan nilai kode sama. */
export const CONTRAST_CLAIMS: Record<string, number> = {
  'on-primary/primary': 4.86,
  'brand-navy/surface': 16.27,
  'brand-navy/accent-container': 14.09,
  'brand-navy/surface-container-low': 15.17,
  'brand-navy/surface-container': 14.5,
  'on-primary-container/primary-container': 14.09,
  'on-secondary-container/secondary-container': 14.09,
  'accent/surface': 4.86,
  'accent/surface-container-low': 4.53,
  'on-primary/accent-hover': 5.94,
  'on-primary/accent-pressed': 7.52,
  'on-surface-variant/surface': 7.77,
  'on-surface-variant/surface-container-low': 7.25,
  'on-surface-variant/surface-container': 6.93,
  'on-surface-variant/surface-container-high': 6.27,
  'placeholder/surface': 4.97,
  'placeholder/surface-container-low': 4.64,
  'on-error-container/error-container': 7.22,
  'on-success-container/success-container': 5.99,
  'on-warning-container/warning-container': 9.72,
  'on-info-container/info-container': 14.09,
  'on-error/error': 5.68,
  'on-success/success': 5.08,
  'inverse-on-surface/inverse-surface': 16.43,
  'error/surface-container-low': 5.3,
  'outline/surface': 3.58,
  'outline/surface-container-low': 3.34,
  'accent/accent-container': 4.21,
  'accent/brand-navy': 3.35,
  'inverse-primary/inverse-surface': 4.99,
  'warning/warning-container': 3.27,
};
