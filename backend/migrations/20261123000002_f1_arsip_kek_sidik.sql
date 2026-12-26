-- A worker started with the wrong POOLROUTER_ARSIP_KEK would seal objects the rest of the fleet cannot open (and could not
-- open the existing ones): a silent split that shows up months later at the first restore. Like the NIK HMAC key
-- (nik_hmac_kunci_sidik, 20261121000001), the archive KEK gets a fingerprint registered by the first worker that starts
-- and compared by every later one; a mismatch is a refusal to start.
--
-- The fingerprint is the `kek_id` the application already writes into every manifest row (`kek-` and the first eight bytes of
-- the SHA-256 of the KEK), so it names the key without being it. One row for the whole fleet (`satu_baris`): a second KEK
-- must NOT register itself as another row, that would let the wrong key through. Immutable, so replacing the KEK is a
-- deliberate act (a rotation procedure with its own migration), never a side effect of a start.
-- Rollback: backend/db/rollback/20261123000002_f1_arsip_kek_sidik.down.sql.
SET LOCAL lock_timeout = '3s';

CREATE TABLE arsip_kek_sidik (
  satu_baris boolean PRIMARY KEY DEFAULT true CHECK (satu_baris),
  kek_id text NOT NULL CHECK (length(kek_id) BETWEEN 1 AND 128),
  dicatat_at timestamptz NOT NULL DEFAULT now()
);
CREATE TRIGGER arsip_kek_sidik_immutable BEFORE UPDATE OR DELETE ON arsip_kek_sidik
  FOR EACH ROW EXECUTE FUNCTION tg_immutable();
REVOKE ALL ON arsip_kek_sidik FROM PUBLIC;

-- Registers the fingerprint when none exists, then says whether the stored one equals the given one.
CREATE FUNCTION fn_arsip_kek_sidik_cocok(p_kek_id text) RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
  INSERT INTO arsip_kek_sidik (kek_id) VALUES (p_kek_id) ON CONFLICT (satu_baris) DO NOTHING;
  RETURN EXISTS (SELECT 1 FROM arsip_kek_sidik WHERE kek_id = p_kek_id);
END $$;
REVOKE ALL ON FUNCTION fn_arsip_kek_sidik_cocok(text) FROM PUBLIC;
