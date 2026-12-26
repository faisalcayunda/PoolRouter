import type { i18n as I18n } from 'i18next';
import type { StatusLabelTone } from '../../components/m3/StatusLabel';
import type { MessageId } from '../../i18n/types';

/**
 * Himpunan tertutup `transaction_log.status_akses` (CHECK di `20261103000002_request_log.sql`):
 * `berhasil`, `gagal_provider`, `gagal_jaringan`, `tidak_diketahui`. Baris yang masih menunggu
 * hasil bernilai NULL di database. Yaml admin (`LogBaris.status_akses`) masih menulis
 * `diizinkan | ditolak` dan `ok`/`timeout` adalah sisa katalog lama; keduanya dipetakan supaya
 * tidak ada nilai lama yang jatuh ke label mentah.
 */
export const STATUS_AKSES = [
  'berhasil',
  'gagal_provider',
  'gagal_jaringan',
  'tidak_diketahui',
] as const;

/** Nilai di luar himpunan (termasuk sisa `ok`, `timeout`, `diizinkan`, `ditolak`) dipetakan di sini. */
const TONE: Record<string, StatusLabelTone> = {
  berhasil: 'success',
  ok: 'success',
  diizinkan: 'success',
  gagal_provider: 'error',
  gagal_jaringan: 'error',
  timeout: 'error',
  gagal: 'error',
  ditolak: 'error',
  tidak_diketahui: 'neutral',
};

/** Access status to tone. The label always carries text; the tone only reinforces it (section 8). */
export function accessTone(status: string): StatusLabelTone {
  // `Object.hasOwn`: `TONE['constructor']` atau `TONE['__proto__']` mengembalikan prototipe, bukan nada.
  return Object.hasOwn(TONE, status) ? TONE[status]! : 'neutral';
}

/**
 * Label teks untuk `status_akses`. Nilai di luar himpunan atau kosong (baris yang masih menunggu
 * hasil bernilai NULL di database) memakai label netral `enum.status_akses.unknown`, bukan kode
 * mentah: enum bisa bertambah sebelum katalog, tetapi pengguna tidak boleh membaca kode internal.
 */
export function accessLabel(instance: I18n, status: unknown): string {
  const key =
    typeof status === 'string' && Object.hasOwn(TONE, status)
      ? `enum.status_akses.${status}`
      : 'enum.status_akses.unknown';
  return instance.t(key as MessageId);
}
