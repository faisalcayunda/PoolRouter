-- Rollback of 20261208000001_passthrough_dan_ekspor_log.sql.
-- Failed passthrough output_payload is purged first so chk_output can be restored validated
-- (otherwise NOT VALID would still reject subsequent terminal webhook updates).
UPDATE request
   SET output_payload = NULL,
       output_purged_at = coalesce(output_purged_at, now())
 WHERE status = 'failed' AND output_payload IS NOT NULL;

ALTER TABLE request
  DROP CONSTRAINT chk_output,
  ADD CONSTRAINT chk_output CHECK (
    CASE WHEN status = 'done' THEN output_payload IS NOT NULL OR output_purged_at IS NOT NULL
         ELSE output_payload IS NULL END
  );

DO $$
DECLARE
  v_ekspor_log boolean;
BEGIN
  SELECT EXISTS (SELECT 1 FROM audit_akses WHERE aksi = 'ekspor_log')
    INTO v_ekspor_log;

  EXECUTE format($f$ALTER TABLE audit_akses
    DROP CONSTRAINT chk_filter_wajib,
    DROP CONSTRAINT chk_aksi,
    ADD CONSTRAINT chk_aksi CHECK (aksi IN (
      'lihat_log', 'cari_log', 'cari_nik', 'lihat_payload', 'ekspor',
      'lihat_audit', 'restore_arsip', 'ubah_peran', 'akses_ditolak',
      'minta_restore', 'terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa',
      'pakai_kode_pemulihan', 'reset_mfa', 'reset_mfa_darurat',
      'nonaktifkan_mfa', 'ganti_kode_pemulihan', 'verifikasi_mfa', 'tautkan_sso', 'lepas_sso'
    ))%1$s,
    ADD CONSTRAINT chk_filter_wajib CHECK (
      aksi NOT IN ('cari_log', 'cari_nik', 'lihat_log', 'ekspor', 'lihat_audit', 'akses_ditolak')
      OR filter_kueri IS NOT NULL
    )%1$s$f$,
    CASE WHEN v_ekspor_log THEN ' NOT VALID' ELSE '' END);
END $$;
