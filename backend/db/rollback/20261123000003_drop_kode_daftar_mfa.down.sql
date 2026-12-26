-- Rollback of 20261123000003_drop_kode_daftar_mfa.sql. Run as poolrouter_owner. Recreates the empty table with the exact
-- shape of 20261104000003 and the grant of 20261104000004; the rows that existed when it was dropped are not restored (they
-- were hashes of codes that had expired within 24 hours of issue).
CREATE TABLE kode_daftar_mfa (
  kode_id uuid PRIMARY KEY,
  pengguna_id uuid NOT NULL REFERENCES admin_user (pengguna_id),
  kode_hash char(64) NOT NULL CHECK (kode_hash ~ '^[0-9a-f]{64}$'),
  diterbitkan_oleh uuid NOT NULL REFERENCES admin_user (pengguna_id),
  diterbitkan_at timestamptz NOT NULL DEFAULT now(),
  kedaluwarsa_at timestamptz NOT NULL,
  gagal_count integer NOT NULL DEFAULT 0 CHECK (gagal_count BETWEEN 0 AND 5),
  dipakai_at timestamptz,
  gugur_at timestamptz,
  gugur_alasan text CHECK (gugur_alasan IN ('gagal_5x', 'diganti')),
  CONSTRAINT chk_kode_daftar_penerbit CHECK (diterbitkan_oleh <> pengguna_id),
  CONSTRAINT chk_kode_daftar_umur CHECK (kedaluwarsa_at - diterbitkan_at = interval '24 hours'),
  CONSTRAINT chk_kode_daftar_gugur CHECK ((gugur_at IS NULL) = (gugur_alasan IS NULL)),
  CONSTRAINT chk_kode_daftar_5x CHECK (gagal_count < 5 OR gugur_at IS NOT NULL),
  CONSTRAINT chk_kode_daftar_gagal5 CHECK (gugur_alasan IS DISTINCT FROM 'gagal_5x' OR gagal_count = 5),
  CONSTRAINT chk_kode_daftar_terpakai CHECK (dipakai_at IS NULL OR (gugur_at IS NULL AND dipakai_at <= kedaluwarsa_at))
);
CREATE UNIQUE INDEX kode_daftar_mfa_aktif_uq ON kode_daftar_mfa (pengguna_id) WHERE dipakai_at IS NULL AND gugur_at IS NULL;
CREATE INDEX kode_daftar_mfa_pengguna_idx ON kode_daftar_mfa (pengguna_id, diterbitkan_at);

CREATE FUNCTION tg_kode_daftar_beku() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF (NEW.kode_id, NEW.pengguna_id, NEW.kode_hash, NEW.diterbitkan_oleh, NEW.diterbitkan_at, NEW.kedaluwarsa_at)
       IS DISTINCT FROM (OLD.kode_id, OLD.pengguna_id, OLD.kode_hash, OLD.diterbitkan_oleh, OLD.diterbitkan_at, OLD.kedaluwarsa_at)
     OR NEW.gagal_count < OLD.gagal_count
     OR (OLD.dipakai_at IS NOT NULL AND NEW.dipakai_at IS DISTINCT FROM OLD.dipakai_at)
     OR (OLD.gugur_at IS NOT NULL AND (NEW.gugur_at IS DISTINCT FROM OLD.gugur_at OR NEW.gugur_alasan IS DISTINCT FROM OLD.gugur_alasan)) THEN
    RAISE EXCEPTION 'kode_daftar_mfa: identitas, hash, dan keadaan akhir tidak boleh diubah (MF-10)' USING ERRCODE = 'integrity_constraint_violation';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER kode_daftar_mfa_beku BEFORE UPDATE ON kode_daftar_mfa
  FOR EACH ROW EXECUTE FUNCTION tg_kode_daftar_beku();

