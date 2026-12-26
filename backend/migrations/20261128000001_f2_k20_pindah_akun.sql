-- F2 K-20: deactivating one account moves its requests to another active account (ADR-0014 D14, plan task 14).
-- Rollback: backend/db/rollback/20261128000001_f2_k20_pindah_akun.down.sql.
--
--   1. audit_konfigurasi.jumlah_dipindah: how many requests a deactivation moved (only for entitas_jenis = 'upstream_pool').
--   2. fn_rute_aktif_lain(downstream_pool, account): does the downstream pool have an active route (r.aktif AND u.aktif) other
--      than the account? One predicate for the preview, the action and the gate, so their numbers cannot disagree (EN-08).
--   3. fn_upstream_bisa_pindah(request): the request's upstream pool is inactive and the downstream pool has another active
--      route. fn_entitas_nonaktif_pertama step 5 (upstream pool) applies only when it is false, so the sweeper and the worker
--      gate stop closing such requests. The other five steps are untouched.
--   4. fn_nonaktifkan_entitas returns a third number, jumlah_dipindah; fn_pratinjau_nonaktif a third column, akan_dipindah.
--      PostgreSQL cannot change a return type in place, so both are dropped and created again. For an upstream pool, a request
--      that can move is not closed: dispatched goes back to queued with a history row (alasan pool_nonaktif, objek_pemicu_id
--      the account, actor the admin), queued is left as it is; both count as moved. No request row is touched by this
--      migration itself.
-- Every new or recreated function is revoked from PUBLIC explicitly (the default privileges of 20261103000004 already do it).

SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- 1. audit column
-- NOT VALID is exact: the column is NULL in every existing row. It is enforced for every new row from here on.
ALTER TABLE audit_konfigurasi
  ADD COLUMN jumlah_dipindah integer,
  ADD CONSTRAINT chk_jumlah_dipindah CHECK (jumlah_dipindah IS NULL OR (jumlah_dipindah >= 0 AND entitas_jenis = 'upstream_pool')) NOT VALID;

-- ---------------------------------------------------------------- 2. the shared predicate
CREATE FUNCTION fn_rute_aktif_lain(p_downstream_pool_id uuid, p_kecuali uuid) RETURNS boolean
LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
  SELECT EXISTS (
    SELECT 1 FROM downstream_pool_rute rt JOIN upstream_pool u ON u.upstream_pool_id = rt.upstream_pool_id
     WHERE rt.downstream_pool_id = p_downstream_pool_id AND rt.upstream_pool_id <> p_kecuali AND rt.aktif AND u.aktif);
$$;
REVOKE ALL ON FUNCTION fn_rute_aktif_lain(uuid, uuid) FROM PUBLIC;

-- ---------------------------------------------------------------- 3. the gate
CREATE FUNCTION fn_upstream_bisa_pindah(p_request_id uuid) RETURNS boolean
LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
  SELECT EXISTS (
    SELECT 1 FROM request r JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id
     WHERE r.request_id = p_request_id AND NOT u.aktif AND fn_rute_aktif_lain(r.downstream_pool_id, r.upstream_pool_id));
$$;
REVOKE ALL ON FUNCTION fn_upstream_bisa_pindah(uuid) FROM PUBLIC;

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
    -- EN-04: only when upstream_pool_id is set. ADR-0014 D14: not when the request can move to another active route.
    SELECT 5, 'upstream_pool', r.upstream_pool_id, 'pool_nonaktif'
      FROM request r JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id
     WHERE r.request_id = p_request_id AND NOT u.aktif AND NOT fn_upstream_bisa_pindah(r.request_id)
    UNION ALL
    SELECT 6, 'provider', r.provider_id, 'provider_nonaktif'
      FROM request r JOIN provider p ON p.provider_id = r.provider_id WHERE r.request_id = p_request_id AND NOT p.aktif
  ) x ORDER BY x.urut LIMIT 1;
$$;
REVOKE ALL ON FUNCTION fn_entitas_nonaktif_pertama(uuid) FROM PUBLIC;

-- ---------------------------------------------------------------- 4. K-20 action and preview
DROP FUNCTION fn_nonaktifkan_entitas(text, uuid, uuid, text);
CREATE FUNCTION fn_nonaktifkan_entitas(p_jenis text, p_id uuid, p_pengguna_id uuid, p_alasan text)
RETURNS TABLE (jumlah_cancelled integer, jumlah_failed integer, jumlah_dipindah integer)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
  v_reason text;
  v_kolom text;
  v_lama boolean;
  v_c integer := 0;
  v_f integer := 0;
  v_m integer := 0;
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
      'SELECT request_id, attempt_count, status, downstream_endpoint_id, downstream_pool_id, client_id FROM request
        WHERE status IN (''queued'', ''dispatched'') AND %I = $1 ORDER BY request_id FOR UPDATE', v_kolom) USING p_id
  LOOP
    -- ADR-0014 D14: an account is not the end of its requests while its downstream pool has another active route. A queued
    -- request stays as it is (the dispatcher no longer picks the inactive account); a dispatched one goes back to queued.
    -- Both are counted as moved. Only for upstream_pool: any other kind closes the request as before.
    IF p_jenis = 'upstream_pool' AND fn_rute_aktif_lain(r.downstream_pool_id, p_id) THEN
      IF r.status = 'dispatched' THEN
        UPDATE request SET status = 'queued' WHERE request_id = r.request_id;
        SELECT coalesce(max(seq), 0) + 1 INTO v_seq FROM request_status_history WHERE request_id = r.request_id;
        INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, alasan, aktor, objek_pemicu_id)
          VALUES (r.request_id, v_seq, 'dispatched', 'queued', v_reason, p_pengguna_id::text, p_id);
      END IF;
      v_m := v_m + 1;
      CONTINUE;
    END IF;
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

  INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, nilai_lama, nilai_baru, alasan, jumlah_cancelled, jumlah_failed, jumlah_dipindah)
  VALUES (uuidv7(), p_pengguna_id, p_jenis, p_id, CASE WHEN p_jenis = 'kredensial' THEN 'cabut' ELSE 'nonaktifkan' END,
          jsonb_build_object('aktif', v_lama), jsonb_build_object('aktif', false), p_alasan, v_c, v_f,
          CASE WHEN p_jenis = 'upstream_pool' THEN v_m END);
  RETURN QUERY SELECT v_c, v_f, v_m;
END $$;
REVOKE ALL ON FUNCTION fn_nonaktifkan_entitas(text, uuid, uuid, text) FROM PUBLIC;

DROP FUNCTION fn_pratinjau_nonaktif(text, uuid);
CREATE FUNCTION fn_pratinjau_nonaktif(p_jenis text, p_id uuid) RETURNS TABLE (akan_cancelled integer, akan_failed integer, akan_dipindah integer, dihitung_at timestamptz)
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
  -- ADR-0014 D14: for an upstream pool, a request whose downstream pool has another active route would move, not close. The
  -- account is still active here, so the check names the route to leave out (`$1`) instead of reading the inactive flag; it is
  -- the same predicate fn_nonaktifkan_entitas applies, so the preview equals the action (EN-08).
  RETURN QUERY EXECUTE format(
    'SELECT count(*) FILTER (WHERE attempt_count = 0 AND NOT x.pindah)::int, count(*) FILTER (WHERE attempt_count > 0 AND NOT x.pindah)::int,
            count(*) FILTER (WHERE x.pindah)::int, now()
       FROM request, LATERAL (SELECT ($2 = ''upstream_pool'' AND fn_rute_aktif_lain(request.downstream_pool_id, $1)) AS pindah) x
      WHERE status IN (''queued'', ''dispatched'') AND %I = $1', v_kolom) USING p_id, p_jenis;
END $$;
REVOKE ALL ON FUNCTION fn_pratinjau_nonaktif(text, uuid) FROM PUBLIC;
