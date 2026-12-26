import type { ReactNode } from 'react';
import { Trans, useTranslation } from 'react-i18next';
import { ApiError } from '../../api/client';
import { InlineAlert } from '../../components/m3/InlineAlert';

/**
 * Kalimat tunggu untuk 429. Hanya `Retry-After` server yang membuat kalimat ini spesifik; tanpa itu
 * katalog memberi kalimat umum (ADR-0003 3.6: jendela tunggu milik server, tidak ditebak UI).
 * Satu menit atau lebih dibaca sebagai menit.
 */
export function TungguCoba({
  detik,
  umum,
}: {
  detik: number | null;
  /** Kalimat tanpa angka, dari katalog pemanggil. */
  umum: string;
}): ReactNode {
  if (detik === null) return umum;
  const bold = { b: <span className="font-semibold tabular-nums" /> };
  return detik >= 60 ? (
    <Trans
      i18nKey="login.error.throttled_menit"
      values={{ menit: Math.ceil(detik / 60) }}
      components={bold}
    />
  ) : (
    <Trans i18nKey="login.error.throttled_retry" values={{ detik }} components={bold} />
  );
}

/**
 * Konteks panggilan menentukan arti 409 `mfa_keadaan_tidak_cocok`: pada konfirmasi ia berarti
 * pendaftaran kedaluwarsa atau tidak ada; pada panggilan lain keadaan MFA akun sudah berubah.
 */
export type KonteksMfa = 'konfirmasi' | 'lain' | 'stepup';

/** Galat panggilan MFA mandiri sebagai alert error; tidak pernah memuat nilai input atau isi respons. */
export function MfaGalat({
  error,
  konteks = 'lain',
}: {
  error: unknown;
  konteks?: KonteksMfa;
}): ReactNode {
  const { t } = useTranslation();
  if (error === null || error === undefined) return null;
  let isi: ReactNode;
  if (
    error instanceof ApiError &&
    error.status === 403 &&
    error.code === 'reauthentication_failed'
  ) {
    // Hanya `lain` mengetik kata sandi; langkah kode saja dan step-up berbicara tentang kode.
    isi = t(konteks === 'lain' ? 'auth.mfa.error.reautentikasi' : 'stepup.error.salah');
  } else if (error instanceof ApiError && error.status === 429) {
    isi = <TungguCoba detik={error.retryAfterDetik} umum={t('auth.mfa.error.throttled')} />;
  } else if (error instanceof ApiError && error.status === 409) {
    // `keadaan` mengaku data sudah diperbarui: benar hanya di layar yang memuat ulang `me`.
    isi = t(
      konteks === 'konfirmasi'
        ? 'auth.mfa.error.kedaluwarsa'
        : konteks === 'stepup'
          ? 'auth.mfa.error.keadaan_muat_ulang'
          : 'auth.mfa.error.keadaan',
    );
  } else if (error instanceof ApiError && error.status === 403) {
    // origin_tidak_valid, akses_ditolak dan 403 lain: ditolak, bukan jaringan putus.
    isi = t('error.http.403.title');
  } else if (
    error instanceof ApiError &&
    (error.status === 400 || error.status === 415 || error.status === 422)
  ) {
    isi = t('auth.mfa.error.bad_request');
  } else {
    // 503 dan galat jaringan: isian dipertahankan, jadi kirim ulang adalah "coba lagi".
    isi = t('auth.mfa.error.network');
  }
  return (
    <InlineAlert tone="error" live="assertive">
      {isi}
    </InlineAlert>
  );
}
