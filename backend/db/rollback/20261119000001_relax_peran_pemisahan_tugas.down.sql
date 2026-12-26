-- Rollback of 20261119000001_relax_peran_pemisahan_tugas.sql (ADR-0012). Run as poolrouter_owner.
-- Re-adds the CHECK `peran_pemisahan_tugas` exactly as 20261103000001_config.sql defined it.
-- Refuses while a row violates the old predicate (an auditor or operator grant without an approver, or whose approver
-- is the proposer or the holder, which includes every self-grant): such grants were legal under ADR-0012, so
-- keeping them under a restored rule needs the owner's approval. After that approval, set
-- poolrouter.izinkan_peran_tanpa_penyetuju = 'ya': the CHECK is then added NOT VALID, so the existing rows stay
-- and every insert or update from now on must satisfy the old rule. Without violating rows the CHECK is added
-- validated.
-- With the override the rollback first REVOKES every ACTIVE violating grant (dicabut_at = now(), the number is
-- reported by RAISE NOTICE). A NOT VALID CHECK is still enforced on UPDATE, so a violating row could never be
-- revoked afterwards (`peran cabut` would fail with 23514) and the holder would keep the role. Revoked rows stay as
-- history. Sessions are not touched: the admin gateway reads the active roles from this table on every request
-- (webserver admin/gerbang.rs `peran_aktif`), so a revoked row takes effect at once.

DO $$
DECLARE
  v_pelanggar bigint;
  v_dicabut bigint;
  v_izin boolean := coalesce(current_setting('poolrouter.izinkan_peran_tanpa_penyetuju', true), '') = 'ya';
BEGIN
  SELECT count(*) INTO v_pelanggar FROM admin_user_peran
   WHERE NOT (peran NOT IN ('auditor', 'operator')
              OR (disetujui_oleh IS NOT NULL
                  AND diajukan_oleh <> pengguna_id
                  AND disetujui_oleh <> pengguna_id
                  AND disetujui_oleh <> diajukan_oleh));
  IF v_pelanggar > 0 AND NOT v_izin THEN
    RAISE EXCEPTION 'rollback ditolak: % peran auditor/operator tanpa penyetuju yang sah (set poolrouter.izinkan_peran_tanpa_penyetuju = ya setelah persetujuan owner)', v_pelanggar;
  END IF;
  IF v_pelanggar > 0 THEN
    -- must run before the ADD CONSTRAINT below: afterwards even this UPDATE would violate the CHECK
    UPDATE admin_user_peran SET dicabut_at = now()
     WHERE dicabut_at IS NULL
       AND NOT (peran NOT IN ('auditor', 'operator')
                OR (disetujui_oleh IS NOT NULL
                    AND diajukan_oleh <> pengguna_id
                    AND disetujui_oleh <> pengguna_id
                    AND disetujui_oleh <> diajukan_oleh));
    GET DIAGNOSTICS v_dicabut = ROW_COUNT;
    RAISE NOTICE 'rollback: % peran aktif tanpa penyetuju yang sah dicabut', v_dicabut;
  END IF;
  EXECUTE 'ALTER TABLE admin_user_peran ADD CONSTRAINT peran_pemisahan_tugas CHECK ('
       || 'peran NOT IN (''auditor'', ''operator'') '
       || 'OR (disetujui_oleh IS NOT NULL AND diajukan_oleh <> pengguna_id '
       || 'AND disetujui_oleh <> pengguna_id AND disetujui_oleh <> diajukan_oleh))'
       || CASE WHEN v_pelanggar > 0 THEN ' NOT VALID' ELSE '' END;
END $$;
