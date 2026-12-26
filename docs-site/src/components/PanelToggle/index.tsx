import { useEffect, useState } from 'react';
import type { MouseEvent, ReactNode } from 'react';
import { PANELS, getStorage, writeCollapsed } from '@site/src/panel-state.mjs';
import styles from './styles.module.css';

type Panel = keyof typeof PANELS;

const COPY: Record<Panel, { hide: string; show: string }> = {
  sidebar: { hide: 'Sembunyikan navigasi', show: 'Tampilkan navigasi' },
  toc: { hide: 'Sembunyikan daftar isi halaman', show: 'Tampilkan daftar isi halaman' },
};

/**
 * Collapse button for a desktop panel. The collapsed look is driven by an attribute on <html>
 * (set by the inline head script before first paint), so this component only flips the
 * attribute, saves the choice, and keeps aria-expanded in sync.
 */
export default function PanelToggle({ panel, controls }: { panel: Panel; controls: string }): ReactNode {
  const [collapsed, setCollapsed] = useState(false);
  const { attr } = PANELS[panel];

  useEffect(() => {
    setCollapsed(document.documentElement.getAttribute(attr) === 'collapsed');
  }, [attr]);

  const toggle = (e: MouseEvent<HTMLButtonElement>) => {
    const next = !collapsed;
    const html = document.documentElement;
    // detail is 0 for Enter and Space: keyboard use never animates (DESIGN.md motion rules)
    if (e.detail > 0) {
      html.setAttribute('data-pr-motion', 'pointer');
      window.setTimeout(() => html.removeAttribute('data-pr-motion'), 200);
    } else {
      html.removeAttribute('data-pr-motion');
    }
    if (next) html.setAttribute(attr, 'collapsed');
    else html.removeAttribute(attr);
    writeCollapsed(getStorage(window), panel, next);
    setCollapsed(next);
  };

  const label = collapsed ? COPY[panel].show : COPY[panel].hide;
  return (
    <button
      type="button"
      className={`${styles.toggle} pr-panel-toggle pr-panel-toggle--${panel}`}
      aria-label={label}
      title={label}
      aria-expanded={!collapsed}
      aria-controls={controls}
      onClick={toggle}
    >
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
        <path d="M10.5 3.2v9.6a.6.6 0 0 1-.95.49L3.6 8.49a.6.6 0 0 1 0-.98l5.95-4.8a.6.6 0 0 1 .95.49Z" fill="currentColor" />
      </svg>
    </button>
  );
}
