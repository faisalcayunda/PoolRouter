-- Rollback of 20261118000001_admin_auth_sso_mfa.sql. Refuses while data written under it exists unless
--   SET poolrouter.izinkan_hapus_data_f1 = 'ya';   (needs Klaus + owner approval)
-- Asymmetry: audit_akses is append-only, so rows with the new `aksi` values cannot be removed. When any exist the old
-- constraints are restored NOT VALID (still enforced for new rows, old rows are not re-checked); an empty trail gets them
-- validated. The SSO links and the login-method columns are dropped with their data.
DO $$
DECLARE
  v_ada bigint;
  v_audit boolean;
BEGIN
  SELECT EXISTS (SELECT 1 FROM audit_akses WHERE aksi IN ('nonaktifkan_mfa', 'ganti_kode_pemulihan', 'verifikasi_mfa', 'tautkan_sso', 'lepas_sso'))
    INTO v_audit;
  SELECT (SELECT count(*) FROM admin_user_sso) + (SELECT count(*) FROM audit_login WHERE metode <> 'password')
       + (SELECT count(*) FROM admin_session WHERE metode_login <> 'password') + CASE WHEN v_audit THEN 1 ELSE 0 END
    INTO v_ada;
  IF v_ada > 0 AND coalesce(current_setting('poolrouter.izinkan_hapus_data_f1', true), '') <> 'ya' THEN
    RAISE EXCEPTION 'rollback ditolak: % baris data SSO/MFA mandiri (set poolrouter.izinkan_hapus_data_f1 = ya setelah persetujuan Klaus dan owner)', v_ada;
  END IF;

  -- One ALTER TABLE: the append-only table is scanned once.
  EXECUTE format($f$ALTER TABLE audit_akses
    DROP CONSTRAINT chk_audit_mfa_mandiri, DROP CONSTRAINT chk_audit_target_pengguna, DROP CONSTRAINT chk_aksi,
    ADD CONSTRAINT chk_aksi CHECK (aksi IN ('lihat_log', 'cari_log', 'cari_nik', 'lihat_payload', 'ekspor',
      'lihat_audit', 'restore_arsip', 'ubah_peran', 'akses_ditolak',
      'minta_restore', 'terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa', 'pakai_kode_pemulihan', 'reset_mfa', 'reset_mfa_darurat'))%1$s,
    ADD CONSTRAINT chk_audit_target_pengguna CHECK (
      (aksi IN ('terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa', 'reset_mfa', 'reset_mfa_darurat')) = (target_pengguna_id IS NOT NULL))%1$s$f$,
    CASE WHEN v_audit THEN ' NOT VALID' ELSE '' END);
END $$;

DROP TABLE admin_user_sso;
ALTER TABLE audit_login DROP COLUMN metode;
ALTER TABLE admin_session DROP COLUMN metode_login;

DROP FUNCTION fn_catat_login(uuid, text, text, text, text, text, text);
CREATE FUNCTION fn_catat_login(p_pengguna_id uuid, p_aksi text, p_hasil text, p_sesi_id text, p_ip text, p_user_agent text)
RETURNS void LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  INSERT INTO audit_login (audit_id, pengguna_id, aksi, hasil, sesi_id, sumber_ip, user_agent)
  VALUES (uuidv7(), p_pengguna_id, p_aksi, p_hasil, p_sesi_id, p_ip, p_user_agent);
END $$;
REVOKE ALL ON FUNCTION fn_catat_login(uuid, text, text, text, text, text) FROM PUBLIC;
