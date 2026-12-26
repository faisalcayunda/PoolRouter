// State of the two collapsible desktop panels (sidebar and table of contents).
// The page is styled from <html> attributes, which an inline head script sets before first
// paint, so a collapsed panel never flashes open. localStorage is optional everywhere.

export const PANELS = {
  sidebar: { key: 'pr-sidebar-collapsed', attr: 'data-pr-sidebar' },
  toc: { key: 'pr-toc-collapsed', attr: 'data-pr-toc' },
};

/** localStorage, or null when the browser blocks access to it. */
export function getStorage(win) {
  try {
    return win.localStorage ?? null;
  } catch {
    return null;
  }
}

export function readCollapsed(storage, panel) {
  try {
    return storage?.getItem(PANELS[panel].key) === '1';
  } catch {
    return false;
  }
}

/** Returns false when the value could not be saved (the panel still works for this visit). */
export function writeCollapsed(storage, panel, collapsed) {
  try {
    if (!storage) return false;
    if (collapsed) storage.setItem(PANELS[panel].key, '1');
    else storage.removeItem(PANELS[panel].key);
    return true;
  } catch {
    return false;
  }
}

/** ES5 source of the inline <head> script that restores the saved state. */
export function headScript() {
  const body = Object.values(PANELS)
    .map(({ key, attr }) => `if(s.getItem(${JSON.stringify(key)})==='1')d.setAttribute(${JSON.stringify(attr)},'collapsed');`)
    .join('');
  return `(function(){try{var d=document.documentElement,s=window.localStorage;${body}}catch(e){}})();`;
}
