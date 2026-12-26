-- Admin auth: optional self-service MFA and OIDC SSO schema (ADR-0011).
-- Source: docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md. Additive; rollback in backend/db/rollback/.
--
--   * audit_akses: five new `aksi` values (nonaktifkan_mfa, ganti_kode_pemulihan, verifikasi_mfa, tautkan_sso, lepas_sso).
--     Every value of the F1 constraints stays: audit_akses is append-only, so rows with the old values exist
--     and must keep validating (terbit_kode_daftar, bootstrap_mfa, reset_mfa* stay, though the application no
--     longer writes terbit_kode_daftar or daftar_mfa from an enrolment code).
--   * admin_user_sso: link between an admin account and one SSO identity. Only pr_admin_api may touch it.
--   * admin_session.metode_login and audit_login.metode: how the first factor was proven (password | sso).
--   * fn_catat_login gains p_metode with a default, so a six-argument call keeps working during a rolling deploy.
-- Nothing is added for the 10 minute pending-secret lifetime: pengguna_mfa.didaftarkan_at already stores the start.

-- ---------------------------------------------------------------- audit_akses
-- One ALTER TABLE, so the append-only table is scanned once to validate the new constraints.
-- chk_audit_target_pengguna is an equality: an action is in the set exactly when the row names a target account.
-- verifikasi_mfa stays outside (a step-up concerns the actor only); the four others name the account they changed.
-- chk_audit_mfa_mandiri: removing or replacing your own factor is a self-service action, so it points at the actor. An
-- admin removing someone else's factor is reset_mfa, whose own check (chk_audit_reset_beda) requires the target to differ
-- from the actor.
ALTER TABLE audit_akses
  DROP CONSTRAINT chk_aksi,
  DROP CONSTRAINT chk_audit_target_pengguna,
  ADD CONSTRAINT chk_aksi CHECK (aksi IN ('lihat_log', 'cari_log', 'cari_nik', 'lihat_payload', 'ekspor',
    'lihat_audit', 'restore_arsip', 'ubah_peran', 'akses_ditolak',
    'minta_restore', 'terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa', 'pakai_kode_pemulihan', 'reset_mfa', 'reset_mfa_darurat',
    'nonaktifkan_mfa', 'ganti_kode_pemulihan', 'verifikasi_mfa', 'tautkan_sso', 'lepas_sso')),
  ADD CONSTRAINT chk_audit_target_pengguna CHECK (
    (aksi IN ('terbit_kode_daftar', 'daftar_mfa', 'bootstrap_mfa', 'reset_mfa', 'reset_mfa_darurat',
              'nonaktifkan_mfa', 'ganti_kode_pemulihan', 'tautkan_sso', 'lepas_sso')) = (target_pengguna_id IS NOT NULL)),
  ADD CONSTRAINT chk_audit_mfa_mandiri CHECK (
    aksi NOT IN ('nonaktifkan_mfa', 'ganti_kode_pemulihan') OR target_pengguna_id = pengguna_id);

-- ---------------------------------------------------------------- login method
ALTER TABLE admin_session ADD COLUMN metode_login text NOT NULL DEFAULT 'password'
  CONSTRAINT chk_session_metode_login CHECK (metode_login IN ('password', 'sso'));
ALTER TABLE audit_login ADD COLUMN metode text NOT NULL DEFAULT 'password'
  CONSTRAINT chk_audit_login_metode CHECK (metode IN ('password', 'sso'));

-- The old six-argument function is replaced, not overloaded: with both present a six-argument call would still resolve,
-- but two bodies would have to be kept in step. The grant is repeated for the new signature.
DROP FUNCTION fn_catat_login(uuid, text, text, text, text, text);
CREATE FUNCTION fn_catat_login(p_pengguna_id uuid, p_aksi text, p_hasil text, p_sesi_id text, p_ip text, p_user_agent text,
                               p_metode text DEFAULT 'password')
RETURNS void LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  INSERT INTO audit_login (audit_id, pengguna_id, aksi, hasil, sesi_id, sumber_ip, user_agent, metode)
  VALUES (uuidv7(), p_pengguna_id, p_aksi, p_hasil, p_sesi_id, p_ip, p_user_agent, p_metode);
END $$;
REVOKE ALL ON FUNCTION fn_catat_login(uuid, text, text, text, text, text, text) FROM PUBLIC;

-- ---------------------------------------------------------------- SSO link
-- One identity at the issuer per account and one account per identity. `subjek` is the issuer's stable subject; it is
-- stored here (it is the join key) and never written to a log or an audit row.
CREATE TABLE admin_user_sso (
  pengguna_id uuid PRIMARY KEY REFERENCES admin_user (pengguna_id),
  issuer text NOT NULL CHECK (length(issuer) BETWEEN 1 AND 512),
  subjek text NOT NULL CHECK (length(subjek) BETWEEN 1 AND 255),
  ditautkan_at timestamptz NOT NULL DEFAULT now(),
  ditautkan_oleh uuid NOT NULL REFERENCES admin_user (pengguna_id),   -- the account itself for a self-service link
  CONSTRAINT admin_user_sso_identitas_uq UNIQUE (issuer, subjek)
);
-- Link and unlink only (no UPDATE: a changed identity is an unlink and a new link, each audited). Nobody else has a right.
