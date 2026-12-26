-- Rollback of 20261123000002_f1_arsip_kek_sidik.sql. Run as poolrouter_owner.
-- The table holds one fingerprint, derivable again from the KEK, so nothing is lost beyond the fleet check itself: after the
-- rollback a worker with another KEK is no longer refused at start. A worker image that calls the function fails to start
-- until its image is rolled back too.
DROP FUNCTION IF EXISTS fn_arsip_kek_sidik_cocok(text);
DROP TABLE IF EXISTS arsip_kek_sidik;
