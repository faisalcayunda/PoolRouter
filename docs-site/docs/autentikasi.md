---
title: Autentikasi
sidebar_position: 3
---

Semua operasi kecuali `issueToken` memerlukan salah satu dari dua skema berikut. Token OAuth adalah pilihan pertama.

## OAuth client credentials

Panggil `POST /v1/oauth/token` dengan `grant_type=client_credentials`. Kredensial dikirim lewat HTTP Basic atau lewat body (`client_id` dan `client_secret`). Rahasia tidak boleh muncul di URL.

- Respons 200 berisi `access_token`, `token_type: Bearer`, dan `expires_in: 900` (15 menit).
- Tidak ada `refresh_token`. Setelah token kedaluwarsa, panggil `issueToken` lagi.
- `access_token` adalah JWT mentah tanpa prefiks `Bearer`. Kirim sebagai `Authorization: Bearer <access_token>`.
- Kredensial salah dijawab 401 `tidak_terautentikasi`; penyebabnya tidak dibedakan.
- Pembatas token: 60 permintaan per menit per `client_id` (burst 10) dan 120 per menit per IP. Bila habis, jawabannya 429 `token_dibatasi` dengan `Retry-After`.

Spesifikasi lengkap: [`issueToken`](/api/issue-token).

## API key

Kirim header `X-API-Key` pada setiap permintaan. Skema ini terdaftar sebagai `apiKey` di kontrak.

## Jika autentikasi gagal

Token atau kunci yang tidak valid, kedaluwarsa, atau tidak dikirim dijawab 401 `tidak_terautentikasi` dengan `WWW-Authenticate: Bearer`. Permintaan itu tidak tercatat sebagai request dan tidak memotong kuota. Lihat [Kode error](/kode-error#tidak_terautentikasi).
