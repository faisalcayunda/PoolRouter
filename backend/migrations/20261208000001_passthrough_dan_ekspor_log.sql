-- Passthrough response_payload on failed requests (Phase 1) and operational CSV export audit action (Phase 3).

ALTER TABLE request DROP CONSTRAINT chk_output;
ALTER TABLE request ADD CONSTRAINT chk_output CHECK (
  CASE WHEN status = 'done' THEN output_payload IS NOT NULL OR output_purged_at IS NOT NULL
       WHEN status = 'failed' THEN true
       ELSE output_payload IS NULL END
);

ALTER TABLE audit_akses
  DROP CONSTRAINT chk_aksi,
  DROP CONSTRAINT chk_filter_wajib,
  ADD CONSTRAINT chk_aksi CHECK (aksi IN (
    'lihat_log', 'cari_log', 'cari_nik', 'lihat_payload', 'ekspor', 'ekspor_log',
    'lihat_audit', 'restore_arsip', 'ubah_peran', 'akses_ditolak',
    'minta_restore', 'terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa',
    'pakai_kode_pemulihan', 'reset_mfa', 'reset_mfa_darurat',
    'nonaktifkan_mfa', 'ganti_kode_pemulihan', 'verifikasi_mfa', 'tautkan_sso', 'lepas_sso'
  )),
  ADD CONSTRAINT chk_filter_wajib CHECK (
    aksi NOT IN ('cari_log', 'cari_nik', 'lihat_log', 'ekspor', 'ekspor_log', 'lihat_audit', 'akses_ditolak')
    OR filter_kueri IS NOT NULL
  );
