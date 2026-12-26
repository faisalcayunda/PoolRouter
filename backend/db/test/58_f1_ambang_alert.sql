-- F1 monitoring (BE-1, BE-3): alert thresholds in konfigurasi_platform and the controller's read access
-- (migrations 20261110000001 and 20261110000002). Synthetic data only. Every block is rolled back.
\set ON_ERROR_STOP on

-- ============ the five thresholds are seeded with the numbers of the ADR
SELECT t.ok(t.hitung($q$SELECT count(*) FROM konfigurasi_platform WHERE (kunci, nilai) IN (
  ('ambang_alert.kuota_peringatan', '0.80'::jsonb), ('ambang_alert.kuota_kritis', '0.95'::jsonb),
  ('ambang_alert.dlq_pesan', '0'::jsonb), ('ambang_alert.kredensial_sisa_hari', '30'::jsonb),
  ('ambang_alert.admin_mfa_aktif_min', '2'::jsonb))$q$) = 5, 'five ambang_alert.* rows seeded with the ADR defaults');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.')$q$) = 5, 'no other ambang_alert.* key is seeded');

-- ============ range, kind and ordering are enforced by tg_konfigurasi_f1 (second line behind the admin API 422)
BEGIN;
-- ranges, both edges of every key
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.49'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, '23514', 'kuota_peringatan >= 0.50');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.95'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, '23514', 'kuota_peringatan stays below kuota_kritis (0.95)');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '1.00'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, '23514', 'kuota_peringatan <= 0.99');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.50'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, '23514', 'kuota_kritis >= 0.51 (0.50 is refused; the ordering rule would refuse it too, so this case does not isolate the floor)');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.49'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, '23514', 'kuota_kritis below the floor');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '1.01'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, '23514', 'kuota_kritis <= 1.00');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.80'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, '23514', 'kuota_kritis stays above kuota_peringatan (0.80, equal is refused)');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0.855'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, '23514', 'ratios have at most two decimals');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '-1'::jsonb WHERE kunci = 'ambang_alert.dlq_pesan'$$, '23514', 'dlq_pesan >= 0');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '10001'::jsonb WHERE kunci = 'ambang_alert.dlq_pesan'$$, '23514', 'dlq_pesan <= 10000');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '2.5'::jsonb WHERE kunci = 'ambang_alert.dlq_pesan'$$, '23514', 'dlq_pesan is a whole number');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0'::jsonb WHERE kunci = 'ambang_alert.kredensial_sisa_hari'$$, '23514', 'kredensial_sisa_hari >= 1');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '366'::jsonb WHERE kunci = 'ambang_alert.kredensial_sisa_hari'$$, '23514', 'kredensial_sisa_hari <= 365');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '0'::jsonb WHERE kunci = 'ambang_alert.admin_mfa_aktif_min'$$, '23514', 'admin_mfa_aktif_min >= 1');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '11'::jsonb WHERE kunci = 'ambang_alert.admin_mfa_aktif_min'$$, '23514', 'admin_mfa_aktif_min <= 10');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '"dua"'::jsonb WHERE kunci = 'ambang_alert.admin_mfa_aktif_min'$$, '23514', 'thresholds are numbers');
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = 'null'::jsonb WHERE kunci = 'ambang_alert.dlq_pesan'$$, '23514', 'json null is not a number');
-- closed key set
SELECT t.gagal($$INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('ambang_alert.tidak_dikenal', '1'::jsonb)$$, '23514', 'unknown ambang_alert.* key refused');
SELECT t.gagal($$INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('ambang_alert.', '1'::jsonb)$$, '23514', 'empty ambang_alert name refused');
-- edges are accepted (peringatan and kritis moved in an order that keeps peringatan < kritis)
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '1.00'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, 'kuota_kritis 1.00 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '0.99'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, 'kuota_peringatan 0.99 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '0.50'::jsonb WHERE kunci = 'ambang_alert.kuota_peringatan'$$, 'kuota_peringatan 0.50 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '0.51'::jsonb WHERE kunci = 'ambang_alert.kuota_kritis'$$, 'kuota_kritis 0.51 accepted (above 0.50)');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '10000'::jsonb WHERE kunci = 'ambang_alert.dlq_pesan'$$, 'dlq_pesan 10000 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '365'::jsonb WHERE kunci = 'ambang_alert.kredensial_sisa_hari'$$, 'kredensial_sisa_hari 365 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '1'::jsonb WHERE kunci = 'ambang_alert.kredensial_sisa_hari'$$, 'kredensial_sisa_hari 1 accepted');
SELECT t.jalan($$UPDATE konfigurasi_platform SET nilai = '10'::jsonb WHERE kunci = 'ambang_alert.admin_mfa_aktif_min'$$, 'admin_mfa_aktif_min 10 accepted');
-- the old keys keep their rules, other keys still pass through
SELECT t.gagal($$UPDATE konfigurasi_platform SET nilai = '11'::jsonb WHERE kunci = 'webhook_batas_percobaan'$$, '23514', 'old key webhook_batas_percobaan still 1..10');
SELECT t.jalan($$INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('ekspor_catatan_ambang', '"bebas"'::jsonb)$$, 'other keys are not validated by the F1 trigger');
ROLLBACK;

-- ============ pr_controller reads thresholds, credential expiry and one MFA count, and nothing more
BEGIN;
SELECT t.jalan('SELECT kunci, nilai FROM konfigurasi_platform', 'pr_controller: reads konfigurasi_platform (kunci, nilai)');
SELECT t.jalan('SELECT client_id, kedaluwarsa_terdekat FROM fn_kredensial_kedaluwarsa_terdekat()', 'pr_controller: executes fn_kredensial_kedaluwarsa_terdekat');
SELECT t.jalan('SELECT fn_admin_mfa_aktif()', 'pr_controller: executes fn_admin_mfa_aktif');
SELECT t.jalan('SELECT aktif, tanpa_batas FROM fn_admin_auditor_aktif()', 'pr_controller: executes fn_admin_auditor_aktif');
ROLLBACK;
BEGIN;
ROLLBACK;
BEGIN;
ROLLBACK;
BEGIN;
ROLLBACK;

-- ============ fn_admin_mfa_aktif counts active platform admins with a confirmed TOTP, and only them
BEGIN;
CREATE TEMP TABLE sebelum AS SELECT fn_admin_mfa_aktif() AS n;
INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES
  ('f8000000-0000-7000-8000-000000000001', 'mfa-ok', 'x', true),
  ('f8000000-0000-7000-8000-000000000002', 'mfa-menunggu', 'x', true),
  ('f8000000-0000-7000-8000-000000000003', 'mfa-tanpa', 'x', true),
  ('f8000000-0000-7000-8000-000000000004', 'mfa-dicabut', 'x', true),
  ('f8000000-0000-7000-8000-000000000005', 'mfa-kedaluwarsa', 'x', true),
  ('f8000000-0000-7000-8000-000000000006', 'mfa-nonaktif', 'x', false),
  ('f8000000-0000-7000-8000-000000000007', 'mfa-tanpa-peran', 'x', true);
INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai, dicabut_at)
SELECT p, 'platform_admin', p,
       CASE WHEN p = 'f8000000-0000-7000-8000-000000000005' THEN now() - interval '1 day' END,
       CASE WHEN p = 'f8000000-0000-7000-8000-000000000004' THEN now() END
  FROM (VALUES ('f8000000-0000-7000-8000-000000000001'::uuid), ('f8000000-0000-7000-8000-000000000002'),
               ('f8000000-0000-7000-8000-000000000003'), ('f8000000-0000-7000-8000-000000000004'),
               ('f8000000-0000-7000-8000-000000000005'), ('f8000000-0000-7000-8000-000000000006')) v(p);
INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at)
SELECT p, '\xaa', '\xbb', '\xcc', 'kek-uji', s, CASE WHEN s = 'aktif' THEN now() END
  FROM (VALUES ('f8000000-0000-7000-8000-000000000001'::uuid, 'aktif'), ('f8000000-0000-7000-8000-000000000002', 'menunggu_konfirmasi'),
               ('f8000000-0000-7000-8000-000000000004', 'aktif'), ('f8000000-0000-7000-8000-000000000005', 'aktif'),
               ('f8000000-0000-7000-8000-000000000006', 'aktif'), ('f8000000-0000-7000-8000-000000000007', 'aktif')) v(p, s);
SELECT t.ok(fn_admin_mfa_aktif() = (SELECT n FROM sebelum) + 1,
  'only the active platform admin with a confirmed TOTP is counted (not pending, revoked, expired, inactive, no role, no TOTP)');
ROLLBACK;

-- ============ fn_admin_auditor_aktif counts live auditor grants, and those among them without an expiry
BEGIN;
CREATE TEMP TABLE sebelum_aud AS SELECT aktif, tanpa_batas FROM fn_admin_auditor_aktif();
INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES
  ('f8400000-0000-7000-8000-000000000001', 'aud-terbatas', 'x', true),
  ('f8400000-0000-7000-8000-000000000002', 'aud-tanpa-batas', 'x', true),
  ('f8400000-0000-7000-8000-000000000003', 'aud-dicabut', 'x', true),
  ('f8400000-0000-7000-8000-000000000004', 'aud-kedaluwarsa', 'x', true),
  ('f8400000-0000-7000-8000-000000000005', 'aud-nonaktif', 'x', false),
  ('f8400000-0000-7000-8000-000000000006', 'aud-bukan-auditor', 'x', true);
INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh, berlaku_sampai, dicabut_at) VALUES
  ('f8400000-0000-7000-8000-000000000001', 'auditor', 'f8400000-0000-7000-8000-000000000006', 'f8400000-0000-7000-8000-000000000005', now() + interval '30 days', NULL),
  ('f8400000-0000-7000-8000-000000000002', 'auditor', 'f8400000-0000-7000-8000-000000000006', 'f8400000-0000-7000-8000-000000000005', NULL, NULL),
  ('f8400000-0000-7000-8000-000000000003', 'auditor', 'f8400000-0000-7000-8000-000000000006', 'f8400000-0000-7000-8000-000000000005', NULL, now()),
  ('f8400000-0000-7000-8000-000000000004', 'auditor', 'f8400000-0000-7000-8000-000000000006', 'f8400000-0000-7000-8000-000000000005', now() - interval '1 day', NULL),
  ('f8400000-0000-7000-8000-000000000005', 'auditor', 'f8400000-0000-7000-8000-000000000006', 'f8400000-0000-7000-8000-000000000001', NULL, NULL),
  ('f8400000-0000-7000-8000-000000000006', 'operator', 'f8400000-0000-7000-8000-000000000001', 'f8400000-0000-7000-8000-000000000005', NULL, NULL);
SELECT t.ok((SELECT aktif FROM fn_admin_auditor_aktif()) = (SELECT aktif FROM sebelum_aud) + 2,
  'only the two live auditor grants count (not revoked, expired, inactive user or another role)');
SELECT t.ok((SELECT tanpa_batas FROM fn_admin_auditor_aktif()) = (SELECT tanpa_batas FROM sebelum_aud) + 1,
  'of the live ones, only the grant without berlaku_sampai is counted as tanpa_batas');
ROLLBACK;

-- ============ fn_kredensial_kedaluwarsa_terdekat: earliest expiry among ACTIVE credentials of ACTIVE clients
BEGIN;
INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('f8100000-0000-7000-8000-000000000001', 'kred-admin', 'x');
INSERT INTO client (client_id, nama, aktif) VALUES
  ('f8200000-0000-7000-8000-000000000001', 'kred-a', true),
  ('f8200000-0000-7000-8000-000000000002', 'kred-b', true),
  ('f8200000-0000-7000-8000-000000000003', 'kred-c', false),
  ('f8200000-0000-7000-8000-000000000004', 'kred-d', true);
-- A: a revoked credential that expires first (ignored), then two active ones (the earlier of them counts).
INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh, kedaluwarsa_at) VALUES
  ('f8300000-0000-7000-8000-000000000001', 'f8200000-0000-7000-8000-000000000001', 'api_key', '\x01', 'f8100000-0000-7000-8000-000000000001', '2030-01-01 00:00+00');
UPDATE client_kredensial SET status = 'dicabut', dicabut_at = now(), dicabut_oleh = 'f8100000-0000-7000-8000-000000000001'
 WHERE credential_id = 'f8300000-0000-7000-8000-000000000001';
INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh, kedaluwarsa_at) VALUES
  ('f8300000-0000-7000-8000-000000000002', 'f8200000-0000-7000-8000-000000000001', 'api_key', '\x02', 'f8100000-0000-7000-8000-000000000001', '2031-06-01 00:00+00'),
  ('f8300000-0000-7000-8000-000000000003', 'f8200000-0000-7000-8000-000000000001', 'api_key', '\x03', 'f8100000-0000-7000-8000-000000000001', '2031-03-01 00:00+00');
-- B: active credential without an expiry. C: inactive client with an active credential. D: no credential.
INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh, kedaluwarsa_at) VALUES
  ('f8300000-0000-7000-8000-000000000004', 'f8200000-0000-7000-8000-000000000002', 'api_key', '\x04', 'f8100000-0000-7000-8000-000000000001', NULL),
  ('f8300000-0000-7000-8000-000000000005', 'f8200000-0000-7000-8000-000000000003', 'api_key', '\x05', 'f8100000-0000-7000-8000-000000000001', '2031-01-01 00:00+00');
SELECT t.ok((SELECT kedaluwarsa_terdekat FROM fn_kredensial_kedaluwarsa_terdekat() WHERE client_id = 'f8200000-0000-7000-8000-000000000001') = '2031-03-01 00:00+00',
  'A: the earlier active expiry counts, the revoked credential does not');
SELECT t.ok(t.hitung($q$SELECT count(*) FROM fn_kredensial_kedaluwarsa_terdekat()
  WHERE client_id IN ('f8200000-0000-7000-8000-000000000002', 'f8200000-0000-7000-8000-000000000003', 'f8200000-0000-7000-8000-000000000004')
    AND kedaluwarsa_terdekat IS NULL$q$) = 3, 'B (no expiry), C (inactive client) and D (no credential) are listed with NULL, not left out');
ROLLBACK;
