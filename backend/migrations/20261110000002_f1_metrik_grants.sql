-- F1 monitoring: what the controller job `metrik_platform` reads (BE-1).
--
-- The job exports gauges from the database (queue depth and age, credential days left, admins with MFA, alert
-- thresholds). It runs as pr_controller, which already reads `request` (every column except the payloads),
-- `upstream_pool`, `downstream_pool_rute`, `client` (client_id, aktif) and `client_kredensial` (credential_id,
-- client_id, status). Missing:
--
--   * konfigurasi_platform (kunci, nilai): the five `ambang_alert.*` thresholds. Column grant, same shape as the
--     pr_webhook grant of 20261107000001; the controller never writes it.
--   * the earliest expiry of each client's active credentials, and the number of platform admins with active MFA.
--     Data contract 8.1b (db test 30_roles.sql) denies pr_controller `client_kredensial.kedaluwarsa_at`, and
--     60_f1_roles.sql denies it the MFA tables (secret ciphertext lives there). Both denials stay: the controller
--     gets two SECURITY DEFINER functions that return only the derived value instead of a table or column grant.
--       - fn_kredensial_kedaluwarsa_terdekat(): one row per client (active or not): client_id and the earliest
--         `kedaluwarsa_at` among its active credentials, NULL when the client is inactive or has none with an
--         expiry. Never the hash, the revocation data or a credential id.
--       - fn_admin_mfa_aktif(): "platform admin with MFA" = active user, platform_admin role granted, not revoked
--         and not expired, and a confirmed TOTP enrolment (pengguna_mfa.status = 'aktif'); the population ADR-0006
--         section 9 counts for the "fewer than 2" rule.
-- Rollback: backend/db/rollback/20261110000002_f1_metrik_grants.down.sql.


CREATE FUNCTION fn_kredensial_kedaluwarsa_terdekat() RETURNS TABLE (client_id uuid, kedaluwarsa_terdekat timestamptz)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT c.client_id,
         min(k.kedaluwarsa_at) FILTER (WHERE c.aktif AND k.status = 'aktif' AND k.kedaluwarsa_at IS NOT NULL)
    FROM public.client c
    LEFT JOIN public.client_kredensial k ON k.client_id = c.client_id
   GROUP BY c.client_id;
$$;
REVOKE ALL ON FUNCTION fn_kredensial_kedaluwarsa_terdekat() FROM PUBLIC;

CREATE FUNCTION fn_admin_mfa_aktif() RETURNS integer
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
  SELECT count(*)::integer
    FROM public.admin_user u
   WHERE u.aktif
     AND EXISTS (SELECT 1 FROM public.admin_user_peran p
                  WHERE p.pengguna_id = u.pengguna_id AND p.peran = 'platform_admin' AND p.dicabut_at IS NULL
                    AND (p.berlaku_sampai IS NULL OR p.berlaku_sampai > now()))
     AND EXISTS (SELECT 1 FROM public.pengguna_mfa m WHERE m.pengguna_id = u.pengguna_id AND m.status = 'aktif');
$$;
REVOKE ALL ON FUNCTION fn_admin_mfa_aktif() FROM PUBLIC;
