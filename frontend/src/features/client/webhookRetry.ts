import type { WebhookLog } from '../../api/client';

/**
 * Catatan retry pada satu baris kegagalan webhook. Mengikuti `klasifikasi` di
 * `backend/crates/core/src/webhook/retry.rs`: status HTTP 408, 429 dan 5xx diulang, status lain final;
 * tanpa status, hanya `gagal_jaringan` dan `klaim_kedaluwarsa` yang diulang, sisanya final.
 * `null` berarti baris tidak membawa status maupun kelas, jadi tidak ada catatan sama sekali: lebih
 * baik kosong daripada keliru. Baris log tidak punya jumlah percobaan, jadi "percobaan habis" tidak
 * pernah diklaim di sini.
 */
export type CatatanRetry = 'retryable' | 'final' | null;

export function catatanRetry(row: Pick<WebhookLog, 'http_status' | 'error_class'>): CatatanRetry {
  const kode = row.http_status;
  if (kode != null) {
    return kode === 408 || kode === 429 || (kode >= 500 && kode <= 599) ? 'retryable' : 'final';
  }
  if (!row.error_class) return null;
  return row.error_class === 'gagal_jaringan' || row.error_class === 'klaim_kedaluwarsa'
    ? 'retryable'
    : 'final';
}
