-- Rollback of 20261126000001_f2_rute_multi_akun.sql (ADR-0014). Run as the migrating login, after the rollback of
-- 20261126000010_f2_rute_indeks.sql (the index; that one runs outside a transaction). Refuses while data written under it
-- exists unless
--   SET poolrouter.izinkan_hapus_data_f2 = 'ya';   (needs the owner's approval)
-- Data that counts: an account override, an intake booking, a route that is not at its default (priority, weight, switched
-- off), a downstream pool with more than one route, a downstream pool whose strategy is not `urutan`, an account health
-- setting an admin changed, and an audit row of the new entity kind.
-- Asymmetry: audit_konfigurasi is append-only, so a row with entitas_jenis = 'upstream_pool_secret' cannot be removed. With
-- such a row the F4 CHECK comes back NOT VALID (still enforced for new rows, old rows are not re-checked); an empty trail
-- gets it validated. Everything else is dropped with its data.
DO $$
DECLARE
  v_ada bigint;
  v_audit boolean;
BEGIN
  SELECT EXISTS (SELECT 1 FROM audit_konfigurasi WHERE entitas_jenis = 'upstream_pool_secret') INTO v_audit;
  SELECT (SELECT count(*) FROM upstream_pool_secret)
       + (SELECT count(*) FROM request WHERE antre_upstream_pool_id IS NOT NULL)
       + (SELECT count(*) FROM downstream_pool_rute WHERE prioritas_rute <> 1 OR bobot <> 1 OR NOT aktif)
       + (SELECT count(*) FROM (SELECT 1 FROM downstream_pool_rute GROUP BY downstream_pool_id HAVING count(*) > 1) banyak)
       + (SELECT count(*) FROM downstream_pool WHERE strategi_rute <> 'urutan')
       + (SELECT count(*) FROM konfigurasi_platform WHERE starts_with(kunci, 'akun_') AND diubah_oleh IS NOT NULL)
       + CASE WHEN v_audit THEN 1 ELSE 0 END
    INTO v_ada;
  IF v_ada > 0 AND coalesce(current_setting('poolrouter.izinkan_hapus_data_f2', true), '') <> 'ya' THEN
    RAISE EXCEPTION 'rollback ditolak: % baris data multi akun (set poolrouter.izinkan_hapus_data_f2 = ya setelah persetujuan owner)', v_ada;
  END IF;

  -- One ALTER TABLE: the append-only table is scanned once.
  EXECUTE format($f$ALTER TABLE audit_konfigurasi
    DROP CONSTRAINT audit_konfigurasi_entitas_jenis_check,
    ADD CONSTRAINT audit_konfigurasi_entitas_jenis_check CHECK (entitas_jenis IN (
      'client', 'kredensial', 'downstream_endpoint', 'downstream_pool', 'upstream_pool', 'provider',
      'client_webhook', 'webhook_domain_allowlist', 'provider_config', 'endpoint_config',
      'endpoint_metadata_field', 'konfigurasi_platform', 'admin_user', 'endpoint_blend', 'provider_secret'))%s$f$,
    CASE WHEN v_audit THEN ' NOT VALID' ELSE '' END);
END $$;

DROP TRIGGER tg_konfigurasi_rute ON konfigurasi_platform;
DROP FUNCTION tg_konfigurasi_rute();
DELETE FROM konfigurasi_platform WHERE starts_with(kunci, 'akun_');

DROP TRIGGER tg_rute_satu_provider ON downstream_endpoint;
DROP TRIGGER tg_rute_satu_provider ON upstream_pool;
DROP TRIGGER tg_rute_satu_provider ON downstream_pool_rute;
DROP FUNCTION tg_rute_satu_provider();
DROP FUNCTION fn_rute_provider_cocok(uuid);

DROP TABLE upstream_pool_secret;

-- The partial index is gone with the rollback of 20261126000010; dropping the column would drop it anyway.
ALTER TABLE request
  DROP CONSTRAINT chk_antre_async,
  DROP CONSTRAINT chk_antre_rejected,
  DROP CONSTRAINT request_antre_upstream_pool_id_fkey,
  DROP COLUMN antre_upstream_pool_id;

ALTER TABLE downstream_pool_rute DROP COLUMN prioritas_rute, DROP COLUMN bobot, DROP COLUMN aktif;
ALTER TABLE downstream_pool DROP COLUMN strategi_rute;
