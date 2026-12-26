-- F2 follow-up: the one-provider trigger names itself as the violated constraint (ADR-0014 D1 butir 6, review finding N3).
-- Rollback: backend/db/rollback/20261127000001_f2_rute_kendala_satu_provider.down.sql.
--
-- tg_rute_satu_provider raised integrity_constraint_violation (SQLSTATE 23000) with no constraint name, so the admin API could
-- only recognise it by the class code, which any other trigger that raises 23000 shares. The same function now raises with
-- `CONSTRAINT = 'tg_rute_satu_provider'` (the trigger's own name), which PostgreSQL reports as the constraint name of the
-- error; the admin API matches on that name. Only the function body changes: the SQLSTATE, the messages, the advisory lock,
-- the triggers and the grants (CREATE OR REPLACE keeps the ACL) are as in 20261126000001. No table is touched, so no lock
-- is taken on a live table.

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
          USING ERRCODE = 'integrity_constraint_violation', CONSTRAINT = 'tg_rute_satu_provider';
      END IF;
    END LOOP;
  ELSIF NOT fn_rute_provider_cocok(NEW.downstream_pool_id) THEN
    RAISE EXCEPTION 'downstream pool % punya dua rute atau lebih dan harus memakai satu provider untuk semua rute dan endpoint-nya', NEW.downstream_pool_id
      USING ERRCODE = 'integrity_constraint_violation', CONSTRAINT = 'tg_rute_satu_provider';
  END IF;
  RETURN NULL;
END $$;
