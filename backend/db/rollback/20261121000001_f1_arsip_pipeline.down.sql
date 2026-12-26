-- Rollback of 20261121000001_f1_arsip_pipeline.sql (BE-4). Run as poolrouter_owner, after the three index rollbacks
-- 20261121000004, 20261121000003 and 20261121000002 (each outside a transaction).
-- Refuses while the archive has done anything that the old schema cannot hold:
--   * a manifest is online_dihapus: transaction_log rows were deleted while request rows still point at them, so the FK
--     request_final_log_fk cannot come back;
--   * an audit_akses row says cari_nik with sumber = arsip (the old CHECK forbids it; audit_akses is append-only, so
--     those rows can never be removed).
-- SET poolrouter.izinkan_hapus_data_f1_arsip = 'ya' (after the owner's approval) re-adds the constraints NOT VALID instead:
-- they then refuse new violations and leave the existing rows alone. Rows written with a keyed HMAC and a
-- kunci_hmac_versi stay valid, the column predates this migration.

DO $$ BEGIN
  IF coalesce(current_setting('poolrouter.izinkan_hapus_data_f1_arsip', true), '') <> 'ya' THEN
    IF EXISTS (SELECT 1 FROM arsip_manifest WHERE status = 'online_dihapus') THEN
      RAISE EXCEPTION 'rollback ditolak: ada unit arsip berstatus online_dihapus (set poolrouter.izinkan_hapus_data_f1_arsip = ya setelah persetujuan owner)';
    END IF;
    IF EXISTS (SELECT 1 FROM audit_akses WHERE aksi = 'cari_nik' AND target_restore_id IS NOT NULL) THEN
      RAISE EXCEPTION 'rollback ditolak: ada baris audit_akses cari_nik dengan sumber arsip (set poolrouter.izinkan_hapus_data_f1_arsip = ya setelah persetujuan owner)';
    END IF;
  END IF;
END $$;

-- what the migration added around the pipeline: the freeze of a finished manifest, the key fingerprints, the restore cap and
-- the controller's expiry, the retention function, the narrower grants (table-wide again for pr_worker, audit_akses read
-- back for pr_job_arsip)
DROP TRIGGER arsip_manifest_beku ON arsip_manifest;
DROP FUNCTION tg_arsip_manifest_beku();
DROP TRIGGER arsip_restore_batas_aktif ON arsip_restore_permintaan;
DROP FUNCTION tg_restore_batas_aktif();
DROP FUNCTION fn_arsip_pulih_jatuh_tempo(integer);
DROP FUNCTION fn_nik_hmac_sidik_cocok(integer, text);
DROP TABLE nik_hmac_kunci_sidik;
DROP FUNCTION fn_arsip_ubah_retensi(uuid, integer, text);

-- the keyed-HMAC functions out, the F0 functions back (bodies as in 20261103000003)
DROP FUNCTION fn_auditor_cari_nik(uuid, text, text, timestamptz, timestamptz, text, text, text, integer);
DROP FUNCTION fn_ekspor_log_auditor(uuid, uuid, text, text, text, timestamptz, timestamptz, uuid, text, text, text, integer);
CREATE FUNCTION fn_auditor_cari_nik(p_pengguna_id uuid, p_nik text, p_nik_hmac text, p_dari timestamptz, p_sampai timestamptz,
                                    p_alasan text, p_ip text, p_sesi text)
RETURNS TABLE (kode_transaksi uuid, request_id uuid, client_id uuid, requested_at timestamptz, status_akses text)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_n integer;
BEGIN
  IF NOT fn_punya_peran(p_pengguna_id, 'auditor') THEN
    PERFORM fn_catat_ditolak(p_pengguna_id, 'tidak_berwenang', jsonb_build_object('rentang', jsonb_build_array(p_dari, p_sampai)), p_ip, p_sesi);
    RETURN;
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) = 0 THEN
    RAISE EXCEPTION 'alasan wajib' USING ERRCODE = 'check_violation';
  END IF;
  SELECT count(*) INTO v_n FROM transaction_log l
   WHERE l.nik = p_nik AND l.requested_at >= p_dari AND l.requested_at < p_sampai;
  INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil, sumber_ip, sesi_id)
  VALUES (uuidv7(), p_pengguna_id, 'auditor', 'cari_nik', 'utuh',
          jsonb_build_object('nik_hmac', p_nik_hmac, 'nik_tersamar', repeat('*', 12) || right(p_nik, 4), 'dari', p_dari, 'sampai', p_sampai),
          p_nik_hmac, repeat('*', 12) || right(p_nik, 4), v_n, p_alasan, 'diizinkan', p_ip, p_sesi);
  RETURN QUERY SELECT l.kode_transaksi, l.request_id, l.client_id, l.requested_at, l.status_akses FROM transaction_log l
   WHERE l.nik = p_nik AND l.requested_at >= p_dari AND l.requested_at < p_sampai ORDER BY l.requested_at, l.kode_transaksi;
END $$;
CREATE FUNCTION fn_ekspor_log_auditor(p_pengguna_id uuid, p_audit_id uuid, p_alasan text, p_nik_hmac text, p_nik_tersamar text,
                                      p_dari timestamptz, p_sampai timestamptz, p_client_id uuid, p_ip text, p_sesi text,
                                      p_nik text DEFAULT NULL)
RETURNS TABLE (audit_id uuid, berkas bytea, ekspor_checksum text, jumlah_record integer, hasil text)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_batas integer;
  v_n integer;
  v_csv text;
  v_bytes bytea;
  v_sum text;
  v_filter jsonb;
BEGIN
  v_filter := jsonb_strip_nulls(jsonb_build_object('nik_hmac', p_nik_hmac, 'nik_tersamar', p_nik_tersamar,
                                                    'dari', p_dari, 'sampai', p_sampai, 'client_id', p_client_id));
  IF NOT fn_punya_peran(p_pengguna_id, 'auditor') THEN
    PERFORM fn_catat_ditolak(p_pengguna_id, 'tidak_berwenang', v_filter, p_ip, p_sesi);
    RETURN QUERY SELECT p_audit_id, NULL::bytea, NULL::text, 0, 'ditolak'::text;
    RETURN;
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) = 0 THEN
    RAISE EXCEPTION 'alasan wajib' USING ERRCODE = 'check_violation';
  END IF;
  SELECT (nilai #>> '{}')::integer INTO v_batas FROM konfigurasi_platform WHERE kunci = 'ekspor_batas_baris';
  SELECT count(*) INTO v_n FROM transaction_log l
   WHERE l.requested_at >= p_dari AND l.requested_at < p_sampai
     AND (p_client_id IS NULL OR l.client_id = p_client_id) AND (p_nik IS NULL OR l.nik = p_nik) AND l.nik IS NOT NULL;
  IF v_n > v_batas THEN
    INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil, sumber_ip, sesi_id)
    VALUES (p_audit_id, p_pengguna_id, 'auditor', 'ekspor', 'utuh', v_filter, p_nik_hmac, p_nik_tersamar, v_n, p_alasan, 'ditolak', p_ip, p_sesi);
    RETURN QUERY SELECT p_audit_id, NULL::bytea, NULL::text, v_n, 'ditolak'::text;
    RETURN;
  END IF;
  -- E-04: fixed header, nik as text, +07:00 offsets, ordered by requested_at then kode_transaksi, spreadsheet-injection prefix (E-02).
  SELECT 'nik,requested_at,status_akses,kode_transaksi,queue_id,client_id' || E'\n' || coalesce(string_agg(
           format('%s,%s,%s,%s,%s,%s',
             CASE WHEN l.nik ~ '^[=+\-@\t\r]' THEN '''' || l.nik ELSE l.nik END,
             to_char(l.requested_at AT TIME ZONE 'Asia/Jakarta', 'YYYY-MM-DD"T"HH24:MI:SS.US') || '+07:00',
             coalesce(l.status_akses, ''), l.kode_transaksi, l.request_id, l.client_id),
           E'\n' ORDER BY l.requested_at, l.kode_transaksi), '') || CASE WHEN v_n > 0 THEN E'\n' ELSE '' END
    INTO v_csv
    FROM transaction_log l
   WHERE l.requested_at >= p_dari AND l.requested_at < p_sampai
     AND (p_client_id IS NULL OR l.client_id = p_client_id) AND (p_nik IS NULL OR l.nik = p_nik) AND l.nik IS NOT NULL;
  v_bytes := convert_to(v_csv, 'UTF8');
  v_sum := encode(sha256(v_bytes), 'hex');
  INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record,
                           ekspor_checksum, alasan, hasil, sumber_ip, sesi_id)
   VALUES (p_audit_id, p_pengguna_id, 'auditor', 'ekspor', 'utuh', v_filter, p_nik_hmac, p_nik_tersamar, v_n,
          v_sum, p_alasan, 'diizinkan', p_ip, p_sesi);
  RETURN QUERY SELECT p_audit_id, v_bytes, v_sum, v_n, 'diizinkan'::text;
END $$;
REVOKE ALL ON FUNCTION fn_auditor_cari_nik(uuid, text, text, timestamptz, timestamptz, text, text, text) FROM PUBLIC;
REVOKE ALL ON FUNCTION fn_ekspor_log_auditor(uuid, uuid, text, text, text, timestamptz, timestamptz, uuid, text, text, text) FROM PUBLIC;

-- the audit constraint as it was (NOT VALID when the override lets existing archive rows through)
ALTER TABLE audit_akses DROP CONSTRAINT chk_audit_target_restore;
DO $$ BEGIN
  IF EXISTS (SELECT 1 FROM audit_akses WHERE (aksi IN ('minta_restore', 'restore_arsip')) <> (target_restore_id IS NOT NULL)) THEN
    ALTER TABLE audit_akses ADD CONSTRAINT chk_audit_target_restore CHECK (
      (aksi IN ('minta_restore', 'restore_arsip')) = (target_restore_id IS NOT NULL)) NOT VALID;
  ELSE
    ALTER TABLE audit_akses ADD CONSTRAINT chk_audit_target_restore CHECK (
      (aksi IN ('minta_restore', 'restore_arsip')) = (target_restore_id IS NOT NULL));
  END IF;
END $$;

-- the delete path out, the role branch of F0 back
DROP FUNCTION fn_arsip_hapus_online(uuid);
CREATE OR REPLACE FUNCTION tg_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' AND current_user = 'pr_job_arsip' THEN
    RETURN OLD;
  END IF;
  RAISE EXCEPTION '% bersifat append-only', TG_TABLE_NAME USING ERRCODE = 'integrity_constraint_violation';
END $$;

-- the FK back (NOT VALID when archived rows are already gone: it then guards new writes only)
DROP TRIGGER request_final_log_ada ON request;
DROP FUNCTION tg_request_final_log_ada();
DO $$ BEGIN
  IF EXISTS (SELECT 1 FROM request r WHERE r.final_kode_transaksi IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM transaction_log l WHERE l.kode_transaksi = r.final_kode_transaksi)) THEN
    ALTER TABLE request ADD CONSTRAINT request_final_log_fk
      FOREIGN KEY (final_kode_transaksi) REFERENCES transaction_log (kode_transaksi) DEFERRABLE INITIALLY DEFERRED NOT VALID;
  ELSE
    ALTER TABLE request ADD CONSTRAINT request_final_log_fk
      FOREIGN KEY (final_kode_transaksi) REFERENCES transaction_log (kode_transaksi) DEFERRABLE INITIALLY DEFERRED;
  END IF;
END $$;

-- retention and the controller's read of the manifest
DROP FUNCTION fn_arsip_batas_tanggal();
DROP TRIGGER konfigurasi_platform_retensi ON konfigurasi_platform;
DROP FUNCTION tg_konfigurasi_retensi();
DELETE FROM konfigurasi_platform WHERE kunci = 'retensi_online_hari';
