---
title: Pengantar
slug: /
sidebar_position: 1
---

PoolRouter adalah API untuk aplikasi BGN (misalnya MPM, LKS, dan SIPHR) yang mengirim permintaan pemeriksaan ke provider lewat satu pintu. Dokumentasi ini mencakup API downstream: enam operasi dan satu webhook.

## Isi dokumentasi

- [Mulai cepat](/mulai-cepat): ambil token dan kirim satu permintaan sinkron.
- [Autentikasi](/autentikasi): OAuth client credentials atau `X-API-Key`.
- [Sinkron dan asinkron](/sync-vs-async): kapan memakai `submitSync` dan kapan `enqueueAsync`.
- [Webhook](/webhook): menerima status akhir dan memverifikasi tanda tangan.
- [Idempotensi dan batas laju](/idempotensi-dan-batas-laju): `Idempotency-Key` dan respons 429.
- [Referensi API](/api/poolrouter-downstream-api): halaman per operasi, dibuat dari kontrak OpenAPI.
- [Kode error](/kode-error): arti setiap nilai `kode` pada error.

## Ketentuan umum

- Semua error memakai `application/problem+json` (RFC 9457) dengan field `kode` dari daftar tertutup. Lihat [Kode error](/kode-error).
- Semua respons membawa `Cache-Control: no-store`. Jangan menyimpan respons di cache.
- Contoh di dokumentasi ini memakai `https://<host-poolrouter>` sebagai alamat dasar. Ganti dengan alamat yang diberikan kepada Anda.
