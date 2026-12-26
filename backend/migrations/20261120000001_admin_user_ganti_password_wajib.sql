-- Admin user management (docs/superpowers/specs/2026-11-18-user-management-design.md): a password the server generated
-- for a new user, or that an admin reset, must be replaced by its holder at the first login.
--
--   * admin_user.ganti_password_wajib: true while the holder still owes a password change. The admin gateway answers 403
--     `ganti_password_diperlukan` to every operation except the password change itself until it is false again.
--     NOT NULL DEFAULT false is a constant default, so PostgreSQL 11+ adds it without rewriting the table, and every
--     existing row (bootstrap, seed, CLI-created users) is unaffected. pr_admin_api already holds table-level
--     SELECT/INSERT/UPDATE on admin_user (20261103000004_grants.sql), which covers the new column.
-- Rollback: backend/db/rollback/20261120000001_admin_user_ganti_password_wajib.down.sql.

ALTER TABLE admin_user ADD COLUMN ganti_password_wajib boolean NOT NULL DEFAULT false;
