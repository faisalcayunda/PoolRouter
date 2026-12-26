-- Rollback of 20261120000001_admin_user_ganti_password_wajib.sql. Run as poolrouter_owner.
-- Drops the column. The flag is the only record that a user still holds a temporary password, so dropping it while a
-- row is true would leave that password valid with nothing forcing its holder to replace it. The rollback therefore
-- refuses while any row is true. After the owner has accepted that, set poolrouter.izinkan_hapus_ganti_password = 'ya'
-- and the column is dropped anyway (the temporary passwords then stay until their holders change them or an admin
-- resets them again).

DO $$
DECLARE
  v_wajib bigint;
  v_izin boolean := coalesce(current_setting('poolrouter.izinkan_hapus_ganti_password', true), '') = 'ya';
BEGIN
  SELECT count(*) INTO v_wajib FROM admin_user WHERE ganti_password_wajib;
  IF v_wajib > 0 AND NOT v_izin THEN
    RAISE EXCEPTION 'rollback ditolak: % pengguna masih wajib mengganti kata sandi sementara (set poolrouter.izinkan_hapus_ganti_password = ya setelah persetujuan owner)', v_wajib;
  END IF;
  ALTER TABLE admin_user DROP COLUMN ganti_password_wajib;
END $$;
