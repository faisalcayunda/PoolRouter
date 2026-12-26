import type { ReactNode } from 'react';
import { cx } from './cx';
import { Icon, icons } from '../../icons';

/**
 * Status label (extensions 7.1, replacing the earlier non-catalog `Badge`).
 * Short, non-interactive status text on a tinted container. The text comes from
 * the catalog (`enum.status_*`) at the usage site, never from the component.
 */
export type StatusLabelTone = 'neutral' | 'info' | 'success' | 'warning' | 'error';

/**
 * Pill (DESIGN.md): isi container status dengan teks on-container, ikon 12 px, label small. Hanya `warning` berborder (isi amber).
 * Teks selalu menyebut statusnya (§7.5), jadi warna bukan satu-satunya penanda.
 */
const TONE: Record<StatusLabelTone, string> = {
  neutral: 'bg-surface-container text-on-surface-variant',
  info: 'bg-info-container text-on-info-container',
  success: 'bg-success-container text-on-success-container',
  warning: 'border border-warning bg-warning-container text-on-warning-container',
  error: 'bg-error-container text-on-error-container',
};

/** Tone → catalogued icon key; `Icon` resolves the component (icons stay in one place). */
const ICON: Record<StatusLabelTone, keyof typeof icons | null> = {
  neutral: null,
  info: 'info',
  success: 'checkCircle',
  warning: 'warning',
  error: 'error',
};

export function StatusLabel({
  tone = 'neutral',
  icon,
  className,
  children,
}: {
  tone?: StatusLabelTone;
  /** Defaults to the tone's icon; pass `null` to hide it. */
  icon?: keyof typeof icons | null;
  className?: string;
  children: ReactNode;
}) {
  const glyph = icon === undefined ? ICON[tone] : icon;
  return (
    <span
      className={cx(
        'typescale-label-small inline-flex h-6 items-center gap-1 whitespace-nowrap rounded-full px-2',
        TONE[tone],
        className,
      )}
    >
      {glyph ? <Icon icon={icons[glyph]} className="h-3 w-3" /> : null}
      {children}
    </span>
  );
}
