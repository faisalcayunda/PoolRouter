---
title: Pengantar
slug: /pengantar
sidebar_position: 1
---

PoolRouter adalah API yang dipakai aplikasi ORG seperti MPM, LKS, dan SIPHR untuk mengirim request pemeriksaan ke provider lewat satu pintu. Dokumentasi ini membahas API downstream: enam operasi dan satu webhook.

## Isi dokumentasi

- [Mulai cepat](/mulai-cepat): ambil token dan kirim satu request sync.
- [Panduan integrasi](/panduan-integrasi): alur lengkap dari credential sampai production, termasuk checklist go-live.
- [Autentikasi](/autentikasi): OAuth client credentials atau `X-API-Key`.
- [Sync dan async](/sync-vs-async): kapan memakai `submitSync` dan kapan `enqueueAsync`.
- [Webhook](/webhook): terima terminal status dan verifikasi signature-nya.
- [Idempotency dan rate limit](/idempotensi-dan-batas-laju): `Idempotency-Key` dan response 429.
- [Referensi API](/api/poolrouter-downstream-api): satu halaman per operasi, diambil dari OpenAPI spec.
- [Error code](/kode-error): arti setiap nilai `code` pada error.

## Ketentuan umum

- Semua error memakai `application/problem+json` (RFC 9457) dengan field `code` dari daftar tertutup. Lihat [Error code](/kode-error).
- Semua response membawa `Cache-Control: no-store`. Jangan menyimpan response di cache.
- Contoh di dokumentasi ini memakai `https://<host-poolrouter>` sebagai base URL. Ganti dengan alamat yang Anda terima.
