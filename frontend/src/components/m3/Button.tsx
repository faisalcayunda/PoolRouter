import { Button as RacButton, type ButtonProps as RacButtonProps } from 'react-aria-components';
import { cx } from './cx';

export type ButtonVariant = 'filled' | 'filled-tonal' | 'outlined' | 'text';

const VARIANT: Record<ButtonVariant, string> = {
  // Isi biru, hover `accent-hover`, tekan `accent-pressed`; lapisan state M3 dimatikan karena warna isi sudah berganti.
  filled:
    'bg-primary text-on-primary hovered:bg-accent-hover data-[pressed]:bg-accent-pressed before:opacity-0! data-[disabled]:bg-surface-container-high',
  'filled-tonal':
    'bg-secondary-container text-on-secondary-container data-[disabled]:bg-surface-container-high',
  // Sekunder: putih, label navy, batas `outline`.
  outlined:
    'border border-outline bg-surface-container-lowest text-brand-navy hovered:bg-surface-container before:opacity-0! data-[disabled]:border-on-surface/12',
  // Teks: label biru (4,86:1 di putih, 4,53:1 di surface-container-low).
  // Tanpa lapisan state (biru 8 sampai 10% di atas putih turun ke 4,22 sampai 4,35:1): hover dan tekan mengganti warna label.
  text: 'text-accent px-3 before:opacity-0! hovered:text-accent-hover data-[pressed]:text-accent-pressed',
};

export interface ButtonProps extends Omit<RacButtonProps, 'className'> {
  className?: string;
  variant?: ButtonVariant;
  /**
   * React Aria's button renders a native `<button>` but does not forward `type`, so a submit
   * button would silently never submit its form (the S11/S12 "Cari" buttons rely on this).
   * Declared explicitly and passed through as the native attribute.
   */
  type?: 'button' | 'submit' | 'reset';
  /** Use the `error` role for destructive confirmations (ADR-0003 7.2). */
  destructive?: boolean;
}

/** Tombol umum (DESIGN.md): utama biru, sekunder putih berlabel navy, teks biru, destruktif isi merah; label large, radius 8, tinggi 36 px (44 px pada penunjuk kasar). */
export function Button({
  variant = 'filled',
  destructive = false,
  className,
  type = 'button',
  ...props
}: ButtonProps) {
  const tone = destructive
    ? variant === 'filled'
      ? 'bg-error text-on-error before:opacity-0! hovered:bg-on-error-container data-[pressed]:bg-on-error-container data-[disabled]:bg-surface-container-high'
      : 'text-error'
    : VARIANT[variant];
  return (
    <RacButton
      {...props}
      type={type}
      className={cx(
        'm3-state m3-press m3-focus m3-disabled typescale-label-large relative inline-flex h-9 min-w-9 items-center justify-center gap-2 rounded-small px-4',
        'cursor-pointer select-none',
        // Target sentuh ≥44 px (ARC-370 AC3) tanpa mengubah ukuran visual 36 px: pseudo-element
        // tak terlihat melebar 4 px tiap sisi, ikut klik lewat tombol induknya. Dipasang di
        // ::after, bukan ::before: `.m3-state::before` (components.css) sudah dipakai untuk
        // ripple dan dideklarasikan di luar @layer, jadi mengalahkan inset dari @layer utilities.
        "after:absolute after:-inset-1 after:content-['']",
        variant === 'filled' && 'data-[disabled]:text-on-surface-variant',
        variant === 'filled-tonal' && 'data-[disabled]:text-on-surface-variant',
        variant === 'text' ? 'px-3' : null,
        tone,
        destructive && variant === 'outlined' && 'border border-error',
        className,
      )}
    />
  );
}
