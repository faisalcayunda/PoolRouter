-- Rollback of 20261110000002_f1_metrik_grants.sql (BE-1). Run as poolrouter_owner, before 20261110000001.
-- Pure grants and two functions, no data: nothing to refuse.
DROP FUNCTION IF EXISTS fn_admin_mfa_aktif();
DROP FUNCTION IF EXISTS fn_kredensial_kedaluwarsa_terdekat();
