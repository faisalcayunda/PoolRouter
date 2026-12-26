-- F1 monitoring: alert thresholds the admin can change (ADR-0006 section 7 item 3, BE-3).
--
-- The five thresholds live in konfigurasi_platform under `ambang_alert.<nama>`. The controller exports them as the
-- gauge `poolrouter_ambang_alert{nama}`, and the static Prometheus rules compare metrics with that gauge, so an
-- admin changes a number without touching a rule. Default values are the numbers of the ADR (section 7 item 4,
-- section 9 item 3b); the ranges below are assumptions of this migration (not in the ADR) and are mirrored by
-- `poolrouter_core::ambang` (one Rust table, one SQL table, kept equal by a test on each side).
--
--   nama                  default  range        kind
--   kuota_peringatan      0.80     0.50 - 0.99  ratio, two decimals, must stay below kuota_kritis
--   kuota_kritis          0.95     0.51 - 1.00  ratio, two decimals, must stay above kuota_peringatan (floor 0.51:
--                                              strictly above the 0.50 floor of kuota_peringatan)
--   dlq_pesan             0        0 - 10000    whole number (alert fires above it)
--   kredensial_sisa_hari  30       1 - 365      whole number (credentials last 365 days at most, ADR-0001 5a.5)
--   admin_mfa_aktif_min   2        1 - 10       whole number (alert fires below it)
--
-- tg_konfigurasi_f1 (20261104000001) only knew whole numbers; the ratio keys need a decimal branch. The function is
-- replaced here with the same body for the old keys. Unknown `ambang_alert.*` keys are refused (closed key set);
-- every other unknown key still passes through unvalidated, as before (db test 55_f1_constraints.sql).
-- Rollback: backend/db/rollback/20261110000001_f1_ambang_alert.down.sql.

CREATE OR REPLACE FUNCTION tg_konfigurasi_f1() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
  v integer;
  v_min integer;
  v_maks integer;
  a_jenis text;
  a_min numeric;
  a_maks numeric;
  a numeric;
  a_lain numeric;
BEGIN
  IF starts_with(NEW.kunci, 'ambang_alert.') THEN
    SELECT k.jenis, k.lo, k.hi INTO a_jenis, a_min, a_maks FROM (VALUES
      ('ambang_alert.kuota_peringatan', 'rasio', 0.50, 0.99),
      ('ambang_alert.kuota_kritis', 'rasio', 0.51, 1.00),
      ('ambang_alert.dlq_pesan', 'bulat', 0, 10000),
      ('ambang_alert.kredensial_sisa_hari', 'bulat', 1, 365),
      ('ambang_alert.admin_mfa_aktif_min', 'bulat', 1, 10)) k(nama, jenis, lo, hi)
     WHERE k.nama = NEW.kunci;
    IF NOT FOUND THEN
      RAISE EXCEPTION 'kunci ambang_alert tidak dikenal: %', NEW.kunci USING ERRCODE = 'check_violation';
    END IF;
    IF jsonb_typeof(NEW.nilai) <> 'number' THEN
      RAISE EXCEPTION '% harus berupa angka', NEW.kunci USING ERRCODE = 'check_violation';
    END IF;
    IF a_jenis = 'bulat' AND (NEW.nilai #>> '{}') !~ '^[0-9]+$' THEN
      RAISE EXCEPTION '% harus bilangan bulat tak negatif', NEW.kunci USING ERRCODE = 'check_violation';
    END IF;
    IF a_jenis = 'rasio' AND (NEW.nilai #>> '{}') !~ '^[01](\.[0-9]{1,2})?$' THEN
      RAISE EXCEPTION '% harus rasio dengan paling banyak dua desimal', NEW.kunci USING ERRCODE = 'check_violation';
    END IF;
    a := (NEW.nilai #>> '{}')::numeric;
    IF a < a_min OR a > a_maks THEN
      RAISE EXCEPTION '% di luar rentang sah % - % (nilai %)', NEW.kunci, a_min, a_maks, a USING ERRCODE = 'check_violation';
    END IF;
    IF NEW.kunci = 'ambang_alert.kuota_peringatan' THEN
      SELECT (nilai #>> '{}')::numeric INTO a_lain FROM konfigurasi_platform WHERE kunci = 'ambang_alert.kuota_kritis';
      IF a_lain IS NOT NULL AND a >= a_lain THEN
        RAISE EXCEPTION 'ambang_alert.kuota_peringatan harus di bawah ambang_alert.kuota_kritis' USING ERRCODE = 'check_violation';
      END IF;
    END IF;
    IF NEW.kunci = 'ambang_alert.kuota_kritis' THEN
      SELECT (nilai #>> '{}')::numeric INTO a_lain FROM konfigurasi_platform WHERE kunci = 'ambang_alert.kuota_peringatan';
      IF a_lain IS NOT NULL AND a <= a_lain THEN
        RAISE EXCEPTION 'ambang_alert.kuota_kritis harus di atas ambang_alert.kuota_peringatan' USING ERRCODE = 'check_violation';
      END IF;
    END IF;
    RETURN NEW;
  END IF;

  -- Everything below is the body of 20261104000001, unchanged.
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

INSERT INTO konfigurasi_platform (kunci, nilai) VALUES
  ('ambang_alert.kuota_peringatan', '0.80'::jsonb),        -- ADR-0006 section 7 item 4: 80%
  ('ambang_alert.kuota_kritis', '0.95'::jsonb),            -- ADR-0006 section 7 item 4: 95%
  ('ambang_alert.dlq_pesan', '0'::jsonb),                  -- docs/runbook/dlq.md: poolrouter_dlq_pesan > 0
  ('ambang_alert.kredensial_sisa_hari', '30'::jsonb),      -- ADR-0006 section 7 item 4: 30 days
  ('ambang_alert.admin_mfa_aktif_min', '2'::jsonb)         -- ADR-0006 section 9 item 3b: fewer than 2
ON CONFLICT (kunci) DO NOTHING;
