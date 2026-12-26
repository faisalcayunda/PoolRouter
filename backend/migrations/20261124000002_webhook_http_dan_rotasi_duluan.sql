-- Keputusan owner 2026-11-24 (mengalahkan ADR-0001 §7.2 dan ADR-0002 "Webhook tetap wajib https"):
--   A. URL webhook boleh http ATAU https di semua lingkungan. Ini pelonggaran keamanan (NIK terkirim tanpa TLS),
--      dicatat di ADR dan butuh persetujuan Luca sebelum produksi.
--   B. rotateWebhookSecret harus berjalan sebelum ada baris konfigurasi (rotasi-duluan), membuat barisnya bila absen.
-- Rollback: backend/db/rollback/20261124000002_webhook_http_dan_rotasi_duluan.down.sql.
--
--   1. client_webhook.webhook_url boleh NULL: baris yang lahir dari rotasi-duluan belum punya alamat. CHECK skema
--      menjadi `webhook_url IS NULL OR webhook_url ~ '^https?://'` (http dan https diterima).
--   2. client_webhook.aktif diberi DEFAULT false supaya baris rotasi-duluan otomatis nonaktif (tetap NOT NULL).
-- Tidak ada data yang dibuang: semua baris lama sudah punya url dan aktif.

SET LOCAL lock_timeout = '3s';

-- ---------------------------------------------------------------- 1. webhook_url boleh NULL dan http/https
-- Nama CHECK inline bawaan Postgres. IF EXISTS menjaga migrasi tetap aman bila nama berubah.
-- DROP IF EXISTS atas nama baru juga membuat migrasi idempoten saat diterapkan ulang (db-test menerapkan ulang pita
-- glob 20261124* tanpa me-rollback berkas ini).
ALTER TABLE client_webhook DROP CONSTRAINT IF EXISTS client_webhook_webhook_url_check;
ALTER TABLE client_webhook DROP CONSTRAINT IF EXISTS ck_webhook_url_skema;
ALTER TABLE client_webhook ALTER COLUMN webhook_url DROP NOT NULL;
ALTER TABLE client_webhook ADD CONSTRAINT ck_webhook_url_skema CHECK (
  webhook_url IS NULL OR webhook_url ~ '^https?://'
);

-- ---------------------------------------------------------------- 2. aktif default false untuk baris tanpa konfigurasi
ALTER TABLE client_webhook ALTER COLUMN aktif SET DEFAULT false;
