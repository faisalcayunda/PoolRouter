-- Drops `kode_daftar_mfa`, the one-time enrolment codes an admin issued to another user (F1, MF-10). ADR-0011 section 8 retired
-- that flow: a user enrols TOTP from their own settings, and `backend-cli mfa reset` issues no code. No application code
-- reads or writes the table any more (checked with git grep; the only reader left was a CLI test asserting zero rows), and
-- every role keeps no right on it other than pr_admin_api's old grant, which goes with the table.
--
-- DROP TABLE takes the trigger `kode_daftar_mfa_beku`, both indexes and the check constraints with it; the trigger function is
-- dropped by name. Rows still there are SHA-256 hashes of codes that expired within 24 hours of issue: nothing to keep.
-- Rollback: backend/db/rollback/20261123000003_drop_kode_daftar_mfa.down.sql recreates the empty table (the rows are not
-- brought back).
SET LOCAL lock_timeout = '3s';

DROP TABLE kode_daftar_mfa;
DROP FUNCTION tg_kode_daftar_beku();
