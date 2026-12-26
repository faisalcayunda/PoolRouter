-- Rollback of 20261128000001_f2_k20_pindah_akun.sql (ADR-0014 D14). Run before the rollback of 20261127000001. Refuses while
-- a K-20 audit row carries jumlah_dipindah unless
--   SET poolrouter.izinkan_hapus_data_f2 = 'ya';   (needs the owner's approval)
-- The three functions come back exactly as 20261103000003 created them. Requests already moved stay as they are: a queued
-- request on an inactive account then falls under the F0 rule again and the sweeper closes it, as it did before F2.
DO $$
BEGIN
  IF EXISTS (SELECT 1 FROM audit_konfigurasi WHERE jumlah_dipindah IS NOT NULL)
     AND coalesce(current_setting('poolrouter.izinkan_hapus_data_f2', true), '') <> 'ya' THEN
    RAISE EXCEPTION 'rollback ditolak: audit_konfigurasi memuat jumlah_dipindah (set poolrouter.izinkan_hapus_data_f2 = ya setelah persetujuan owner)';
  END IF;
END $$;

CREATE OR REPLACE FUNCTION fn_entitas_nonaktif_pertama(p_request_id uuid)
RETURNS TABLE (jenis text, entitas_id uuid, cancel_reason text)
LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
  SELECT x.jenis, x.id, x.cancel_reason FROM (
    SELECT 1 AS urut, 'client'::text AS jenis, r.client_id AS id, 'client_nonaktif'::text AS cancel_reason
      FROM request r JOIN client c ON c.client_id = r.client_id WHERE r.request_id = p_request_id AND NOT c.aktif
    UNION ALL
    SELECT 2, 'kredensial', r.credential_id, 'kredensial_nonaktif'
      FROM request r JOIN client_kredensial k ON k.credential_id = r.credential_id WHERE r.request_id = p_request_id AND k.status <> 'aktif'
    UNION ALL
    SELECT 3, 'downstream_endpoint', r.downstream_endpoint_id, 'endpoint_nonaktif'
      FROM request r JOIN downstream_endpoint e ON e.downstream_endpoint_id = r.downstream_endpoint_id WHERE r.request_id = p_request_id AND NOT e.aktif
    UNION ALL
    SELECT 4, 'downstream_pool', r.downstream_pool_id, 'pool_nonaktif'
      FROM request r JOIN downstream_pool d ON d.downstream_pool_id = r.downstream_pool_id WHERE r.request_id = p_request_id AND NOT d.aktif
    UNION ALL
    -- EN-04: only when upstream_pool_id is set
    SELECT 5, 'upstream_pool', r.upstream_pool_id, 'pool_nonaktif'
      FROM request r JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id WHERE r.request_id = p_request_id AND NOT u.aktif
    UNION ALL
    SELECT 6, 'provider', r.provider_id, 'provider_nonaktif'
      FROM request r JOIN provider p ON p.provider_id = r.provider_id WHERE r.request_id = p_request_id AND NOT p.aktif
  ) x ORDER BY x.urut LIMIT 1;
$$;
REVOKE ALL ON FUNCTION fn_entitas_nonaktif_pertama(uuid) FROM PUBLIC;

DROP FUNCTION fn_nonaktifkan_entitas(text, uuid, uuid, text);
CREATE FUNCTION fn_nonaktifkan_entitas(p_jenis text, p_id uuid, p_pengguna_id uuid, p_alasan text)
RETURNS TABLE (jumlah_cancelled integer, jumlah_failed integer)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_reason text;
  v_kolom text;
  v_lama boolean;
  v_c integer := 0;
  v_f integer := 0;
  r record;
  v_seq integer;
  v_webhook text;
BEGIN
  IF NOT fn_punya_peran(p_pengguna_id, 'platform_admin') THEN
    IF NOT (p_jenis = 'kredensial' AND fn_punya_peran(p_pengguna_id, 'client_owner')
            AND EXISTS (SELECT 1 FROM client_kredensial k JOIN admin_user u ON u.client_id = k.client_id
                        WHERE k.credential_id = p_id AND u.pengguna_id = p_pengguna_id)) THEN
      RAISE EXCEPTION 'hanya platform admin atau pemilik client' USING ERRCODE = 'insufficient_privilege';
    END IF;
  END IF;
  IF p_alasan IS NULL OR length(btrim(p_alasan)) = 0 THEN
    RAISE EXCEPTION 'alasan wajib' USING ERRCODE = 'check_violation';
  END IF;

  CASE p_jenis
    WHEN 'client' THEN
      SELECT aktif INTO v_lama FROM client WHERE client_id = p_id FOR UPDATE;
      UPDATE client SET aktif = false, diubah_at = now() WHERE client_id = p_id;
      v_reason := 'client_nonaktif'; v_kolom := 'client_id';
    WHEN 'kredensial' THEN
      PERFORM fn_set_status_kredensial(p_id, 'dicabut', p_pengguna_id, p_alasan);
      v_lama := true; v_reason := 'kredensial_nonaktif'; v_kolom := 'credential_id';
    WHEN 'downstream_endpoint' THEN
      SELECT aktif INTO v_lama FROM downstream_endpoint WHERE downstream_endpoint_id = p_id FOR UPDATE;
      UPDATE downstream_endpoint SET aktif = false, diubah_at = now() WHERE downstream_endpoint_id = p_id;
      v_reason := 'endpoint_nonaktif'; v_kolom := 'downstream_endpoint_id';
    WHEN 'downstream_pool' THEN
      SELECT aktif INTO v_lama FROM downstream_pool WHERE downstream_pool_id = p_id FOR UPDATE;
      UPDATE downstream_pool SET aktif = false, diubah_at = now() WHERE downstream_pool_id = p_id;
      v_reason := 'pool_nonaktif'; v_kolom := 'downstream_pool_id';
    WHEN 'upstream_pool' THEN
      SELECT aktif INTO v_lama FROM upstream_pool WHERE upstream_pool_id = p_id FOR UPDATE;
      UPDATE upstream_pool SET aktif = false, diubah_at = now() WHERE upstream_pool_id = p_id;
      v_reason := 'pool_nonaktif'; v_kolom := 'upstream_pool_id';   -- EN-04: matches only requests already dispatched once
    WHEN 'provider' THEN
      SELECT aktif INTO v_lama FROM provider WHERE provider_id = p_id FOR UPDATE;
      UPDATE provider SET aktif = false, diubah_at = now() WHERE provider_id = p_id;
      v_reason := 'provider_nonaktif'; v_kolom := 'provider_id';    -- EN-09: pool flags untouched
    ELSE
      RAISE EXCEPTION 'jenis entitas tidak dikenal: %', p_jenis USING ERRCODE = 'check_violation';
  END CASE;
  IF NOT FOUND AND p_jenis <> 'kredensial' THEN
    RAISE EXCEPTION 'entitas tidak ada' USING ERRCODE = 'no_data_found';
  END IF;

  FOR r IN EXECUTE format(
      'SELECT request_id, attempt_count, status, downstream_endpoint_id, client_id FROM request
        WHERE status IN (''queued'', ''dispatched'') AND %I = $1 ORDER BY request_id FOR UPDATE', v_kolom) USING p_id
  LOOP
    SELECT CASE WHEN w.aktif THEN 'menunggu' ELSE 'tidak_dikirim' END INTO v_webhook
      FROM (SELECT coalesce((SELECT aktif FROM client_webhook WHERE client_id = r.client_id), false) AS aktif) w;
    SELECT coalesce(max(seq), 0) + 1 INTO v_seq FROM request_status_history WHERE request_id = r.request_id;
    IF r.attempt_count = 0 THEN
      UPDATE request SET status = 'cancelled', cancel_reason = v_reason, cancelled_by = p_pengguna_id::text,
             completed_at = now(), webhook_status = v_webhook WHERE request_id = r.request_id;
      PERFORM fn_purge_p02(r.request_id);
      INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, alasan, aktor, objek_pemicu_id)
        VALUES (r.request_id, v_seq, r.status, 'cancelled', v_reason, p_pengguna_id::text, p_id);
      v_c := v_c + 1;
    ELSE
      UPDATE request SET status = 'failed', failure_reason = 'objek_nonaktif', completed_at = now(),
             final_kode_transaksi = (SELECT kode_transaksi FROM transaction_log WHERE request_id = r.request_id ORDER BY attempt_no DESC LIMIT 1),
             webhook_status = v_webhook WHERE request_id = r.request_id;
      INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, alasan, aktor, objek_pemicu_id)
        VALUES (r.request_id, v_seq, r.status, 'failed', 'objek_nonaktif', p_pengguna_id::text, p_id);
      v_f := v_f + 1;
    END IF;
  END LOOP;

  INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, nilai_lama, nilai_baru, alasan, jumlah_cancelled, jumlah_failed)
  VALUES (uuidv7(), p_pengguna_id, p_jenis, p_id, CASE WHEN p_jenis = 'kredensial' THEN 'cabut' ELSE 'nonaktifkan' END,
          jsonb_build_object('aktif', v_lama), jsonb_build_object('aktif', false), p_alasan, v_c, v_f);
  RETURN QUERY SELECT v_c, v_f;
END $$;
REVOKE ALL ON FUNCTION fn_nonaktifkan_entitas(text, uuid, uuid, text) FROM PUBLIC;

DROP FUNCTION fn_pratinjau_nonaktif(text, uuid);
CREATE FUNCTION fn_pratinjau_nonaktif(p_jenis text, p_id uuid) RETURNS TABLE (akan_cancelled integer, akan_failed integer, dihitung_at timestamptz)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_kolom text;
BEGIN
  v_kolom := CASE p_jenis WHEN 'client' THEN 'client_id' WHEN 'kredensial' THEN 'credential_id'
    WHEN 'downstream_endpoint' THEN 'downstream_endpoint_id' WHEN 'downstream_pool' THEN 'downstream_pool_id'
    WHEN 'upstream_pool' THEN 'upstream_pool_id' WHEN 'provider' THEN 'provider_id' END;
  IF v_kolom IS NULL THEN
    RAISE EXCEPTION 'jenis entitas tidak dikenal: %', p_jenis USING ERRCODE = 'check_violation';
  END IF;
  RETURN QUERY EXECUTE format(
    'SELECT count(*) FILTER (WHERE attempt_count = 0)::int, count(*) FILTER (WHERE attempt_count > 0)::int, now()
       FROM request WHERE status IN (''queued'', ''dispatched'') AND %I = $1', v_kolom) USING p_id;
END $$;
REVOKE ALL ON FUNCTION fn_pratinjau_nonaktif(text, uuid) FROM PUBLIC;

DROP FUNCTION fn_upstream_bisa_pindah(uuid);
DROP FUNCTION fn_rute_aktif_lain(uuid, uuid);

ALTER TABLE audit_konfigurasi DROP CONSTRAINT chk_jumlah_dipindah, DROP COLUMN jumlah_dipindah;
