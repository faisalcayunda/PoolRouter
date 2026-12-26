-- Rollback of 20261127000001_f2_rute_kendala_satu_provider.sql: the trigger function goes back to raising without a constraint
-- name, exactly as 20261126000001 created it. Run before the rollback of 20261126000001. No data is involved, so nothing refuses.
CREATE OR REPLACE FUNCTION tg_rute_satu_provider() RETURNS trigger LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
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
