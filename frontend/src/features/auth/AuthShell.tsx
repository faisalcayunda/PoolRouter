import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { StatusLabel } from '../../components/m3/StatusLabel';

/** Brand mark, app name and environment label; top left of every auth screen. */
export function AuthBrand(): ReactNode {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-3">
      <div className="flex items-center gap-2.5">
        <span
          aria-hidden="true"
          className="flex h-8 w-8 items-center justify-center rounded-small bg-brand-navy"
        >
          <svg
            width="24"
            height="24"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
            className="text-inverse-on-surface"
            focusable="false"
          >
            <polyline points="4,12 10,12 12,6 14,18 16,12 20,12" />
          </svg>
        </span>
        <span className="typescale-title-large text-brand-navy">{t('login.page.brand')}</span>
      </div>
      <StatusLabel>{t('login.page.env')}</StatusLabel>
    </div>
  );
}

/** Y tempat semua jalur bertemu: tengah viewBox, jadi tengah tinggi lembar formulir. */
const TEMU = 160;
const JALUR_MASUK = [40, 104, 216, 280] as const;
/** Jalur yang sedang lewat: satu-satunya garis navy di kiri, diteruskan garis navy di kanan. */
const JALUR_AKTIF = 216;

/**
 * Motif kiri: beberapa aplikasi (kotak kecil) yang jalurnya menyatu di tepi kiri lembar formulir.
 * Dekoratif, tanpa angka atau nama aplikasi.
 */
function MotifMasuk(): ReactNode {
  return (
    <svg
      viewBox="0 0 400 320"
      className="h-auto w-full max-w-[400px] justify-self-end"
      fill="none"
      focusable="false"
    >
      {JALUR_MASUK.map((y) => {
        const aktif = y === JALUR_AKTIF;
        return (
          <g key={y} className={aktif ? 'text-brand-navy' : 'text-outline'}>
            <path
              d={`M44 ${y} H170 C270 ${y} 290 ${TEMU} 400 ${TEMU}`}
              stroke="currentColor"
              strokeWidth={aktif ? 1.5 : 1}
              strokeOpacity={aktif ? 1 : 0.45}
            />
            <rect
              x="20"
              y={y - 12}
              width="24"
              height="24"
              rx="6"
              className="fill-surface-container-lowest"
              stroke="currentColor"
              strokeOpacity={aktif ? 1 : 0.6}
            />
            {aktif ? <circle cx="120" cy={y} r="3" fill="currentColor" /> : null}
          </g>
        );
      })}
    </svg>
  );
}

/** Motif kanan: satu jalur keluar dari lembar ke satu provider. */
function MotifKeluar(): ReactNode {
  return (
    <svg
      viewBox="0 0 400 320"
      className="h-auto w-full max-w-[400px] justify-self-start"
      fill="none"
      focusable="false"
    >
      <path
        d={`M0 ${TEMU} H336`}
        className="text-brand-navy"
        stroke="currentColor"
        strokeWidth="1.5"
      />
      <g className="text-brand-navy">
        <rect
          x="336"
          y={TEMU - 20}
          width="40"
          height="40"
          rx="8"
          className="fill-surface-container-lowest"
          stroke="currentColor"
          strokeWidth="1.5"
        />
        <rect x="348" y={TEMU - 8} width="16" height="16" rx="3" fill="currentColor" />
      </g>
    </svg>
  );
}

/** Entrance plays once per page load; later steps (MFA, forced change) mount without motion. */
let masukSudahTampil = false;

/**
 * Bingkai halaman masuk, langkah MFA dan ganti kata sandi wajib. Kanvas `surface-container-low`
 * dengan merek di kiri atas; formulir ada di satu lembar putih di tengah. Dari 840 px lembar itu
 * diapit motif jalur: beberapa aplikasi menyatu di tepi kirinya, satu jalur keluar ke provider di
 * kanannya. Motif berupa SVG inline (tidak ada berkas yang dimuat), dekoratif (`aria-hidden`), dan
 * tidak dirender di bawah 840 px karena kolomnya `display:none`. Di bawah 600 px lembar menjadi
 * halaman putih biasa tanpa bingkai.
 */
export function AuthFrame({
  children,
  footer,
}: {
  children: ReactNode;
  footer?: ReactNode;
}): ReactNode {
  const { t } = useTranslation();
  const [animasi] = useState(() => !masukSudahTampil);
  useEffect(() => {
    masukSudahTampil = true;
  }, []);
  return (
    <div className="flex min-h-screen flex-col bg-surface-container-lowest medium:bg-surface-container-low">
      <header className="flex items-center justify-between gap-6 px-6 pt-6 medium:px-8 medium:pt-8">
        <AuthBrand />
        <p className="typescale-body-small hidden text-on-surface-variant expanded:block">
          {t('login.page.tagline')}
        </p>
      </header>
      <div className="flex flex-1 items-start justify-center px-6 py-10 medium:items-center medium:px-8">
        <div className="grid w-full grid-cols-1 items-center expanded:grid-cols-[1fr_minmax(0,448px)_1fr]">
          <div aria-hidden="true" className="hidden expanded:grid">
            <MotifMasuk />
          </div>
          <div
            className={`${animasi ? 'auth-masuk ' : ''}mx-auto flex w-full max-w-[448px] flex-col gap-6 medium:rounded-large medium:border medium:border-outline-variant medium:bg-surface-container-lowest medium:p-10`}
          >
            {children}
            {footer ? (
              <div className="typescale-body-small border-t border-outline-variant pt-5 text-on-surface-variant">
                {footer}
              </div>
            ) : null}
          </div>
          <div aria-hidden="true" className="hidden expanded:grid">
            <MotifKeluar />
          </div>
        </div>
      </div>
    </div>
  );
}

interface AuthCardProps {
  title: string;
  description?: ReactNode;
  /** Changing this value moves focus back to the heading (e.g. when the screen switches mode). */
  focusKey?: string;
  children?: ReactNode;
}

/** Input look for one-time codes: large, monospaced, letter-spaced (important modifiers beat FIELD). */
export const CODE_INPUT_CLASS = 'h-12! font-code! text-xl! tracking-[0.35em] text-center';

/**
 * Lembar untuk langkah kedua login dan ganti kata sandi wajib (bingkai yang sama dengan login). The h1
 * takes focus when the screen mounts, so every step change announces itself to a screen reader and
 * the keyboard starts at the top of the new step. No `m3-focus` here, as in `PageHeader`: the focus
 * is only programmatic (`tabIndex=-1`, not in the Tab order), and Chrome treats a script focus on a
 * fresh page as `:focus-visible`, which drew a frame around the heading.
 */
export function AuthCard({ title, description, focusKey, children }: AuthCardProps): ReactNode {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, [focusKey]);
  return (
    <section>
      <AuthFrame>
        <div className="flex flex-col gap-2">
          <h1
            ref={heading}
            tabIndex={-1}
            className="typescale-headline-large text-brand-navy outline-none"
          >
            {title}
          </h1>
          {description ? (
            <p className="typescale-body-large text-on-surface-variant">{description}</p>
          ) : null}
        </div>
        {children}
      </AuthFrame>
    </section>
  );
}
