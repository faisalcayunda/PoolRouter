import type { i18n as I18n } from 'i18next';
import type { MessageId } from '../../i18n/types';

/**
 * Himpunan tertutup `audit_akses.aksi`: sama dengan deskripsi filter `AuditCariRequest.aksi` di yaml
 * (21 nilai setelah ADR-0011 menambah `nonaktifkan_mfa`, `ganti_kode_pemulihan`, `verifikasi_mfa`,
 * `tautkan_sso`, `lepas_sso`). `terbit_kode_daftar` hanya muncul pada baris lama: tidak ada kode yang
 * menulisnya lagi. `AuditAksesBaris.aksi` di yaml hanya `string`, jadi daftar yang diikuti.
 * `ditolak` adalah nilai filter lama yang tetap dilabeli. Filter di layar menawarkan semua ini
 * kecuali `ditolak`, yang bukan aksi di database.
 */
export const AKSI_AUDIT = [
  'lihat_log',
  'cari_log',
  'cari_nik',
  'lihat_payload',
  'ekspor',
  'ekspor_log',
  'lihat_audit',
  'restore_arsip',
  'ubah_peran',
  'akses_ditolak',
  'pakai_kode_pemulihan',
  'daftar_mfa',
  'terbit_kode_daftar',
  'minta_restore',
  'bootstrap_mfa',
  'reset_mfa',
  'reset_mfa_darurat',
  'nonaktifkan_mfa',
  'ganti_kode_pemulihan',
  'verifikasi_mfa',
  'tautkan_sso',
  'lepas_sso',
] as const;

const DIKENAL: ReadonlySet<string> = new Set([...AKSI_AUDIT, 'ditolak']);

/** Label aksi; nilai asing atau kosong memakai label netral, tidak pernah kode internal mentah. */
export function aksiLabel(instance: I18n, aksi: unknown): string {
  const key =
    typeof aksi === 'string' && DIKENAL.has(aksi)
      ? `enum.aksi_audit.${aksi}`
      : 'enum.aksi_audit.unknown';
  return instance.t(key as MessageId);
}
