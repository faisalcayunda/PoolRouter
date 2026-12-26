// Small client-side fixes for third-party markup that CSS cannot reach:
//  - the empty tab scroll arrows of docusaurus-theme-openapi-docs get an accessible name,
//  - the plugin renders <ul> elements whose children are <div>s (axe rule "list"), so those lists
//    get role="presentation": the markup is not a real list and nothing is lost for screen readers,
//  - the plugin's search page gets a main landmark and loses the repeated crumb ("Panduan › Panduan"),
//  - horizontally scrollable regions (code blocks, tab strips, tables) become keyboard focusable
//    with a name (axe rule "scrollable-region-focusable"),
//  - Esc closes the mobile navigation drawer.
// It reads and labels only elements that React does not re-render (`button.openapi-tabs__arrow`
// is stable once mounted), and never observes the whole document, so it cannot disturb the
// code block hooks. No network access.

const LABEL = { left: 'Geser tab ke kiri', right: 'Geser tab ke kanan' };

function labelArrows(): void {
  document.querySelectorAll<HTMLButtonElement>('button.openapi-tabs__arrow:not([aria-label])').forEach((b) => {
    b.setAttribute('aria-label', b.classList.contains('left') ? LABEL.left : LABEL.right);
  });
}

function fixPluginLists(): void {
  document.querySelectorAll<HTMLUListElement>('ul:not([role])').forEach((ul) => {
    const kids = Array.from(ul.children);
    if (kids.length > 0 && kids.every((k) => k.tagName === 'DIV' && /(?:params|schema)__list-item|openapi-/.test(k.className))) {
      ul.setAttribute('role', 'presentation');
    }
  });
}

const SCROLL_SELECTOR = 'pre, .tabs, .openapi-tabs__response-list-container, .markdown > table, [class*="tabs"]';

function focusableScrollers(): void {
  document.querySelectorAll<HTMLElement>(SCROLL_SELECTOR).forEach((el) => {
    if (el.hasAttribute('tabindex') || el.scrollWidth <= el.clientWidth + 1) return;
    if (getComputedStyle(el).overflowX === 'visible') return;
    // a scrollable element that already contains a focusable control does not need its own stop
    if (el.querySelector('a[href], button, input, select, textarea, [tabindex]')) return;
    el.setAttribute('tabindex', '0');
    if (!el.hasAttribute('aria-label') && !el.hasAttribute('aria-labelledby')) {
      el.setAttribute('role', el.tagName === 'PRE' ? 'region' : 'group');
      el.setAttribute('aria-label', el.tagName === 'PRE' ? 'Kode, bisa digulir' : 'Konten bisa digulir');
    }
  });
}

// The search page of the local-search plugin renders inside Layout without a <main>.
function ensureMainLandmark(): void {
  if (document.querySelector('main, [role="main"]')) return;
  document.querySelector('.main-wrapper')?.setAttribute('role', 'main');
}

// The search page prints the path of a hit as "Panduan › Panduan › Webhook": the plugin indexes
// the active navbar item and the active sidebar category, which share a name. Drop the repeat.
function dedupeSearchPaths(): void {
  document.querySelectorAll<HTMLElement>('[class*="searchResultItemPath"]').forEach((el) => {
    const text = el.textContent ?? '';
    const parts = text.split(' › ');
    const deduped = parts.filter((p, i) => i === 0 || p !== parts[i - 1]);
    if (deduped.length !== parts.length) el.textContent = deduped.join(' › ');
  });
}

function patch(): void {
  dedupeSearchPaths();
  ensureMainLandmark();
  labelArrows();
  fixPluginLists();
  focusableScrollers();
}

if (typeof window !== 'undefined') {
  // Arrows only exist on operation pages; re-check after route changes and clicks, not on every mutation.
  window.addEventListener('load', patch);
  ['click', 'popstate', 'resize'].forEach((ev) => window.addEventListener(ev, () => window.setTimeout(patch, 150)));
  window.setTimeout(patch, 600);
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !document.querySelector('.navbar-sidebar--show')) return;
    document.querySelector<HTMLButtonElement>('.navbar__toggle')?.click();
  });
}
