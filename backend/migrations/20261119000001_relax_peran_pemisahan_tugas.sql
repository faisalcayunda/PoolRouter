-- Separation of duties A-02 relaxed (ADR-0012, owner decision 2026-11-17).
--
-- One active platform admin may now grant any role (platform_admin, client_owner, operator, auditor) to any user,
-- including themselves, without a second approving admin. The CHECK `peran_pemisahan_tugas` of
-- 20261103000001_config.sql (auditor/operator need an approver who differs from proposer and holder) therefore goes.
-- The columns `diajukan_oleh` and `disetujui_oleh` stay; `disetujui_oleh` is NULL for every new grant.
-- The reason (`alasan`), the `ubah_peran` and `audit_konfigurasi` rows and the session revocation are written by the
-- application, not by this constraint, and are unchanged.
-- Rollback: backend/db/rollback/20261119000001_relax_peran_pemisahan_tugas.down.sql.

ALTER TABLE admin_user_peran DROP CONSTRAINT peran_pemisahan_tugas;
