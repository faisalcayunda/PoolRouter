// Prism themes for the docs, built from the DESIGN.md "Docs code tokens" palette.
// Every token colour is at least 4.5:1 on the code background (and on the highlighted-line
// background); scripts/prism-themes.test.mjs recomputes this with the WCAG formula.

const group = (types, color, extra = {}) => ({ types, style: { color, ...extra } });

export const lightTheme = {
  plain: { color: '#101928', backgroundColor: '#f5f7fb' },
  styles: [
    group(['comment', 'prolog', 'doctype', 'cdata'], '#5b6577'),
    group(['punctuation', 'operator', 'entity'], '#475367'),
    group(['keyword', 'builtin', 'property', 'selector', 'url'], '#0753c4'),
    group(['string', 'char', 'attr-value', 'inserted'], '#04702a'),
    group(['number', 'boolean', 'constant', 'regex', 'important'], '#9a4600'),
    group(['function', 'class-name'], '#071e49', { fontWeight: '700' }),
    group(['tag', 'deleted', 'symbol'], '#b0161b'),
    group(['attr-name', 'variable', 'parameter'], '#7a2fb8'),
  ],
};

export const darkTheme = {
  plain: { color: '#e6ebf5', backgroundColor: '#121b2e' },
  styles: [
    group(['comment', 'prolog', 'doctype', 'cdata'], '#98a4b9'),
    group(['punctuation', 'operator', 'entity'], '#a3aec2'),
    group(['keyword', 'builtin', 'property', 'selector', 'url'], '#7fb0fb'),
    group(['string', 'char', 'attr-value', 'inserted'], '#7ed69a'),
    group(['number', 'boolean', 'constant', 'regex', 'important'], '#f2b46b'),
    group(['function', 'class-name'], '#e6ebf5', { fontWeight: '700' }),
    group(['tag', 'deleted', 'symbol'], '#ff9a92'),
    group(['attr-name', 'variable', 'parameter'], '#c6a0f6'),
  ],
};

/** Background of a highlighted line (10% accent on light, 20% on dark): tokens must hold on it too. */
export const HIGHLIGHT_BG = { light: '#dde9fa', dark: '#1a3056' };
