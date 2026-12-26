-- F2 schema: several accounts (upstream pools) per downstream pool (ADR-0014 D1, D2, D3; plan task 1).
-- Rollback: backend/db/rollback/20261126000001_f2_rute_multi_akun.down.sql.
--
--   1. downstream_pool.strategi_rute and the route columns prioritas_rute, bobot, aktif (D1 butir 1-4). Existing rows take
--      the defaults, so a downstream pool with one route behaves as before (R-1).
--   2. request.antre_upstream_pool_id: the account whose `antre` counter holds an async request that was never dispatched
--      (D1 butir 7). No request row is updated by this migration; F0 rows stay NULL. Its FK and its two CHECKs are added NOT
--      VALID (see the locking note below); the partial index is built by 20261126000010_f2_rute_indeks.sql (CONCURRENTLY).
--   3. upstream_pool_secret: a per-account override of a global provider secret (D2). The envelope columns and their
--      length checks are those of provider_secret (20261105000003). The AAD binds the row (`upstream_pool:<id>:<nama>`),
--      so a ciphertext copied to another account does not open; that is enforced by the application, not here.
--   4. audit_konfigurasi.entitas_jenis learns 'upstream_pool_secret' (D2 butir 8).
--   5. One provider for a downstream pool with two or more routes (D1 butir 6): fn_rute_provider_cocok and the deferred
--      constraint trigger tg_rute_satu_provider. A pool with one route is not checked, so what is legal today stays legal
--      (R-1). Existing violations only raise a NOTICE. The trigger function takes one advisory lock first, so two concurrent
--      transactions cannot each pass the check against a state that lacks the other's change.
--   6. The seven account health settings in konfigurasi_platform with their ranges (D3 butir 4).
--
-- Locking on `request` (the big table): ADD COLUMN of a nullable column without a default is a catalog change, and the CHECKs
-- and the FK are added NOT VALID, so no statement here scans the table while holding ACCESS EXCLUSIVE. NOT VALID is exact
-- for the existing rows: the new column is NULL in all of them, so both CHECKs and the FK hold. They are enforced for every
-- new and updated row from the moment they exist. A later VALIDATE CONSTRAINT would only take SHARE UPDATE EXCLUSIVE; it is
-- not scheduled because it changes no result. lock_timeout makes the migration fail fast instead of queueing behind traffic.
-- Like the recent migrations, every new function and table is revoked from PUBLIC explicitly (the default privileges of
-- 20261103000004 already do it for functions; the line states the intent).

SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- 1. strategy, priority, weight, soft switch
ALTER TABLE downstream_pool
  ADD COLUMN strategi_rute text NOT NULL DEFAULT 'urutan'
    CONSTRAINT chk_strategi_rute CHECK (strategi_rute IN ('urutan', 'round_robin', 'berbobot'));

ALTER TABLE downstream_pool_rute
  ADD COLUMN prioritas_rute smallint NOT NULL DEFAULT 1 CONSTRAINT chk_rute_prioritas CHECK (prioritas_rute BETWEEN 1 AND 100),
  ADD COLUMN bobot smallint NOT NULL DEFAULT 1 CONSTRAINT chk_rute_bobot CHECK (bobot BETWEEN 1 AND 1000),
  ADD COLUMN aktif boolean NOT NULL DEFAULT true;
-- "Active route" now means r.aktif AND u.aktif (the F1 comment on D2 said: both pools active). fn_alokasi_kelebihan is not
-- changed: a switched-off route still counts in the allocation sum, so switching it on again never exceeds Q.

-- ---------------------------------------------------------------- 2. the intake booking
ALTER TABLE request
  ADD COLUMN antre_upstream_pool_id uuid,
  ADD CONSTRAINT request_antre_upstream_pool_id_fkey FOREIGN KEY (antre_upstream_pool_id) REFERENCES upstream_pool (upstream_pool_id) NOT VALID,
  ADD CONSTRAINT chk_antre_async CHECK (mode = 'async' OR antre_upstream_pool_id IS NULL) NOT VALID,
  ADD CONSTRAINT chk_antre_rejected CHECK (status <> 'rejected' OR antre_upstream_pool_id IS NULL) NOT VALID;

-- ---------------------------------------------------------------- 3. per-account secret override
CREATE TABLE upstream_pool_secret (
  upstream_pool_id uuid NOT NULL REFERENCES upstream_pool (upstream_pool_id),
  nama_secret text NOT NULL REFERENCES provider_secret (nama_secret) ON DELETE RESTRICT,
  secret_versi integer NOT NULL DEFAULT 1 CHECK (secret_versi >= 1),
  secret_ciphertext bytea NOT NULL CHECK (octet_length(secret_ciphertext) > 0),
  secret_dek_terbungkus bytea NOT NULL CHECK (octet_length(secret_dek_terbungkus) = 60),   -- 12 nonce + 32 DEK + 16 tag
  secret_nonce bytea NOT NULL CHECK (octet_length(secret_nonce) = 12),
  kek_id varchar(100) NOT NULL CHECK (length(btrim(kek_id)) > 0),
  diubah_at timestamptz NOT NULL DEFAULT now(),
  diubah_oleh uuid NOT NULL REFERENCES admin_user (pengguna_id),
  PRIMARY KEY (upstream_pool_id, nama_secret)
);
-- deleteSecret asks "is this name overridden?" and the RESTRICT check of the FK does the same lookup.
CREATE INDEX upstream_pool_secret_nama_idx ON upstream_pool_secret (nama_secret);
REVOKE ALL ON upstream_pool_secret FROM PUBLIC;

-- ---------------------------------------------------------------- 4. audit
ALTER TABLE audit_konfigurasi
  DROP CONSTRAINT audit_konfigurasi_entitas_jenis_check,
  ADD CONSTRAINT audit_konfigurasi_entitas_jenis_check CHECK (entitas_jenis IN (
    'client', 'kredensial', 'downstream_endpoint', 'downstream_pool', 'upstream_pool', 'provider',
    'client_webhook', 'webhook_domain_allowlist', 'provider_config', 'endpoint_config',
    'endpoint_metadata_field', 'konfigurasi_platform', 'admin_user', 'endpoint_blend', 'provider_secret',
    'upstream_pool_secret'));

-- ---------------------------------------------------------------- 5. one provider for a multi-route pool
-- True when the downstream pool has fewer than two routes, or when its routes and its endpoints all name one provider.
-- Counts every route row, including a switched-off one: the switch is not a K-20 entity, the configuration stays.
CREATE FUNCTION fn_rute_provider_cocok(p_downstream_pool_id uuid) RETURNS boolean
LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
  SELECT (SELECT count(*) FROM downstream_pool_rute r WHERE r.downstream_pool_id = p_downstream_pool_id) < 2
      OR (SELECT count(DISTINCT x.provider_id) FROM (
            SELECT u.provider_id FROM downstream_pool_rute r JOIN upstream_pool u ON u.upstream_pool_id = r.upstream_pool_id
             WHERE r.downstream_pool_id = p_downstream_pool_id
            UNION ALL
            SELECT e.provider_id FROM downstream_endpoint e WHERE e.downstream_pool_id = p_downstream_pool_id) x) <= 1;
$$;

REVOKE ALL ON FUNCTION fn_rute_provider_cocok(uuid) FROM PUBLIC;

CREATE FUNCTION tg_rute_satu_provider() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
  v_dp uuid;
BEGIN
  -- The check reads committed rows plus this transaction's own. Two concurrent transactions (one adds a route of provider A
  -- to an empty pool, the other a route of provider B) would each see a state that lacks the other and both pass. One
  -- transaction-scoped lock for the whole rule makes the second checker wait for the first one's commit and then see it.
  -- It is one key, not one per pool: moving an upstream pool to another provider races with a route insert on a pool the
  -- mover does not know yet. Among holders of this lock nobody can wait in a cycle, because there is only one lock. The
  -- cost is that these rare commits queue behind one another. (READ COMMITTED sees the other commit; a REPEATABLE READ
  -- writer would not, and no writing transaction of the admin API runs at that level.)
  PERFORM pg_advisory_xact_lock(hashtextextended('poolrouter.f2.rute_satu_provider', 0));
  IF TG_TABLE_NAME = 'upstream_pool' THEN
    FOR v_dp IN SELECT DISTINCT r.downstream_pool_id FROM downstream_pool_rute r WHERE r.upstream_pool_id = NEW.upstream_pool_id LOOP
      IF NOT fn_rute_provider_cocok(v_dp) THEN
        RAISE EXCEPTION 'downstream pool % punya dua rute atau lebih dan harus memakai satu provider (upstream pool % berpindah provider)', v_dp, NEW.upstream_pool_id
          USING ERRCODE = 'integrity_constraint_violation';
      END IF;
    END LOOP;
  ELSIF NOT fn_rute_provider_cocok(NEW.downstream_pool_id) THEN
    RAISE EXCEPTION 'downstream pool % punya dua rute atau lebih dan harus memakai satu provider untuk semua rute dan endpoint-nya', NEW.downstream_pool_id
      USING ERRCODE = 'integrity_constraint_violation';
  END IF;
  RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION tg_rute_satu_provider() FROM PUBLIC;
-- Deferred: a transaction may pass through a mixed state (add the new account, then drop the old one) as long as the
-- commit is clean. The function reads the committed state plus the transaction's own writes at commit time.
CREATE CONSTRAINT TRIGGER tg_rute_satu_provider AFTER INSERT OR UPDATE OF upstream_pool_id, downstream_pool_id ON downstream_pool_rute
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION tg_rute_satu_provider();
CREATE CONSTRAINT TRIGGER tg_rute_satu_provider AFTER UPDATE OF provider_id ON upstream_pool
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (OLD.provider_id IS DISTINCT FROM NEW.provider_id)
  EXECUTE FUNCTION tg_rute_satu_provider();
CREATE CONSTRAINT TRIGGER tg_rute_satu_provider AFTER INSERT OR UPDATE OF provider_id, downstream_pool_id ON downstream_endpoint
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION tg_rute_satu_provider();

-- The migration never stops for old data (the pool may be a seed or a hand-written row); it names what it finds.
DO $$
DECLARE
  v record;
BEGIN
  FOR v IN SELECT d.downstream_pool_id, d.nama FROM downstream_pool d WHERE NOT fn_rute_provider_cocok(d.downstream_pool_id) ORDER BY d.nama LOOP
    RAISE NOTICE 'F2: downstream pool % (%) punya dua rute atau lebih lintas provider; perbaiki sebelum mengubah rute, endpoint, atau provider-nya', v.nama, v.downstream_pool_id;
  END LOOP;
END $$;

-- ---------------------------------------------------------------- 6. account health settings
-- Same shape as tg_konfigurasi_f1: a closed key set for the `akun_` prefix, whole numbers, a range per key. Defaults are
-- [asumsi] in ADR-0014 D3 butir 4 and were kept by the owner. Every other key passes through untouched.
CREATE FUNCTION tg_konfigurasi_rute() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
  v_min integer;
  v_maks integer;
  v integer;
BEGIN
  IF NOT starts_with(NEW.kunci, 'akun_') THEN
    RETURN NEW;
  END IF;
  SELECT k.lo, k.hi INTO v_min, v_maks FROM (VALUES
    ('akun_istirahat_bawaan_detik', 1, 3600), ('akun_istirahat_maks_detik', 60, 86400),
    ('akun_istirahat_kuota_provider_detik', 60, 86400), ('akun_ambang_gagal_beruntun', 1, 100),
    ('akun_buka_dasar_detik', 5, 3600), ('akun_buka_auth_detik', 30, 86400), ('akun_buka_maks_detik', 60, 86400)) k(nama, lo, hi)
   WHERE k.nama = NEW.kunci;
  IF NOT FOUND THEN
    RAISE EXCEPTION 'kunci akun_ tidak dikenal: %', NEW.kunci USING ERRCODE = 'check_violation';
  END IF;
  IF jsonb_typeof(NEW.nilai) <> 'number' OR (NEW.nilai #>> '{}') !~ '^[0-9]{1,9}$' THEN
    RAISE EXCEPTION '% harus bilangan bulat tak negatif', NEW.kunci USING ERRCODE = 'check_violation';
  END IF;
  v := (NEW.nilai #>> '{}')::integer;
  IF v < v_min OR v > v_maks THEN
    RAISE EXCEPTION '% di luar rentang sah % - % (nilai %)', NEW.kunci, v_min, v_maks, v USING ERRCODE = 'check_violation';
  END IF;
  RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION tg_konfigurasi_rute() FROM PUBLIC;
CREATE TRIGGER tg_konfigurasi_rute BEFORE INSERT OR UPDATE ON konfigurasi_platform
  FOR EACH ROW EXECUTE FUNCTION tg_konfigurasi_rute();

INSERT INTO konfigurasi_platform (kunci, nilai) VALUES
  ('akun_istirahat_bawaan_detik', '30'::jsonb),            -- [asumsi] rest after a 429 without Retry-After
  ('akun_istirahat_maks_detik', '3600'::jsonb),            -- [asumsi] ceiling of any rest
  ('akun_istirahat_kuota_provider_detik', '3600'::jsonb),  -- [asumsi]
  ('akun_ambang_gagal_beruntun', '5'::jsonb),              -- [asumsi] consecutive 5xx or timeouts before the breaker opens
  ('akun_buka_dasar_detik', '30'::jsonb),                  -- [asumsi]
  ('akun_buka_auth_detik', '300'::jsonb),                  -- [asumsi]
  ('akun_buka_maks_detik', '1800'::jsonb);                 -- [asumsi]
