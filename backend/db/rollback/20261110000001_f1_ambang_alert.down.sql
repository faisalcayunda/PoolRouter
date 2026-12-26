-- Rollback of 20261110000001_f1_ambang_alert.sql (BE-3). Run as poolrouter_owner, after 20261110000002 (2, then 1).
-- Restores tg_konfigurasi_f1 to the body of 20261104000001 and removes the five `ambang_alert.*` rows.
-- Refuses while an admin has changed one of the thresholds (diubah_oleh is set only by the admin API): that is
-- configuration somebody chose, so deleting it needs the owner's approval.

DO $$ BEGIN
  IF EXISTS (SELECT 1 FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.') AND diubah_oleh IS NOT NULL)
     AND coalesce(current_setting('poolrouter.izinkan_hapus_data_f1_ambang', true), '') <> 'ya' THEN
    RAISE EXCEPTION 'rollback ditolak: ada ambang alert yang diubah admin (set poolrouter.izinkan_hapus_data_f1_ambang = ya setelah persetujuan owner)';
  END IF;
END $$;

DELETE FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.');

CREATE OR REPLACE FUNCTION tg_konfigurasi_f1() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  v integer;
  v_min integer;
  v_maks integer;
BEGIN
  IF NEW.kunci NOT IN ('prioritas_maks', 'webhook_batas_percobaan', 'webhook_backoff_base_detik', 'webhook_backoff_cap_detik',
                       'webhook_jitter_persen', 'restore_masa_berlaku_hari', 'restore_rentang_dengan_nik_maks_bulan',
                       'restore_rentang_tanpa_nik_maks_hari') THEN
    RETURN NEW;
  END IF;
  IF jsonb_typeof(NEW.nilai) <> 'number' OR (NEW.nilai #>> '{}') !~ '^[0-9]+$' THEN
    RAISE EXCEPTION '% harus bilangan bulat tak negatif', NEW.kunci USING ERRCODE = 'check_violation';
  END IF;
  v := (NEW.nilai #>> '{}')::integer;
  SELECT lo, hi INTO v_min, v_maks FROM (VALUES
    ('prioritas_maks', 2, 10), ('webhook_batas_percobaan', 1, 10), ('webhook_backoff_base_detik', 1, 600),
    ('webhook_backoff_cap_detik', 1, 21600), ('webhook_jitter_persen', 0, 50), ('restore_masa_berlaku_hari', 1, 30),
    ('restore_rentang_dengan_nik_maks_bulan', 1, 36), ('restore_rentang_tanpa_nik_maks_hari', 1, 31)) k(nama, lo, hi)
   WHERE nama = NEW.kunci;
  IF v < v_min OR v > v_maks THEN
    RAISE EXCEPTION '% di luar rentang sah % - % (nilai %)', NEW.kunci, v_min, v_maks, v USING ERRCODE = 'check_violation';
  END IF;
  IF NEW.kunci = 'webhook_backoff_base_detik' AND v > fn_konfigurasi_int('webhook_backoff_cap_detik', 7200) THEN
    RAISE EXCEPTION 'webhook_backoff_base_detik tidak boleh melebihi webhook_backoff_cap_detik' USING ERRCODE = 'check_violation';
  END IF;
  IF NEW.kunci = 'webhook_backoff_cap_detik' AND v < fn_konfigurasi_int('webhook_backoff_base_detik', 30) THEN
    RAISE EXCEPTION 'webhook_backoff_cap_detik tidak boleh kurang dari webhook_backoff_base_detik' USING ERRCODE = 'check_violation';
  END IF;
  -- Lowering the number of levels below a pool's priority is rejected (F1-2.1).
  IF NEW.kunci = 'prioritas_maks' AND EXISTS (SELECT 1 FROM downstream_pool WHERE prioritas > v) THEN
    RAISE EXCEPTION 'prioritas_maks % lebih kecil dari prioritas sebuah downstream pool', v USING ERRCODE = 'check_violation';
  END IF;
  RETURN NEW;
END $$;
