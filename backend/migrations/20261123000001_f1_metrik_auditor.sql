-- F1 monitoring: what the controller job `metrik_platform` reads about auditor grants.
--
-- An auditor sees full NIK and payloads, so how many grants are live (and whether one of them never expires) is a signal the
-- platform wants on a dashboard and behind an alert. pr_controller reads none of the admin tables (the role matrix denies
-- it, like the MFA tables), so, like fn_admin_mfa_aktif (20261110000002), it gets one SECURITY DEFINER function that
-- returns only the two derived numbers:
--   aktif        auditor grants that count right now: user active, role `auditor` granted, not revoked, not expired
--                (the same predicate as fn_punya_peran);
--   tanpa_batas  of those, how many have no `berlaku_sampai`. The `poc` environment requires an expiry for an auditor grant
--                (R-12, enforced by the application); a non-zero value there means a grant got in another way.
-- Counts only: no user id, no username. Rollback: backend/db/rollback/20261123000001_f1_metrik_auditor.down.sql.
SET LOCAL lock_timeout = '3s';

CREATE FUNCTION fn_admin_auditor_aktif() RETURNS TABLE (aktif integer, tanpa_batas integer)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT count(*)::integer,
         (count(*) FILTER (WHERE p.berlaku_sampai IS NULL))::integer
    FROM public.admin_user u
    JOIN public.admin_user_peran p ON p.pengguna_id = u.pengguna_id
   WHERE u.aktif AND p.peran = 'auditor' AND p.dicabut_at IS NULL
     AND (p.berlaku_sampai IS NULL OR p.berlaku_sampai > now());
$$;
REVOKE ALL ON FUNCTION fn_admin_auditor_aktif() FROM PUBLIC;
