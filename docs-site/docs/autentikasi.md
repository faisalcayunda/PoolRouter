---
title: Autentikasi
sidebar_position: 4
---

Semua operasi kecuali `issueToken` memerlukan salah satu dari dua skema di bawah. Pakai token OAuth lebih dulu.

## OAuth client credentials

Panggil `POST /v1/oauth/token` dengan `grant_type=client_credentials`. Kirim credential lewat HTTP Basic atau lewat body (`client_id` dan `client_secret`). Jangan taruh secret di URL.

- Response 200 berisi `access_token`, `token_type: Bearer`, dan `expires_in: 900` (15 menit).
- Tidak ada `refresh_token`. Setelah token expired, panggil `issueToken` lagi.
- `access_token` adalah JWT mentah tanpa prefix `Bearer`. Kirim sebagai `Authorization: Bearer <access_token>`.
- Credential yang salah dijawab 401 `unauthenticated`. Server tidak membedakan penyebabnya.
- Rate limit token: 60 request per menit per `client_id` (burst 10) dan 120 per menit per IP. Jika limit habis, server menjawab 429 `token_rate_limited` dengan `Retry-After`.

Spec lengkap: [`issueToken`](/api/issue-token).

## API key

Kirim header `X-API-Key` pada setiap request. Contract mendaftarkan skema ini sebagai `apiKey`.

## Jika autentikasi gagal

Server menjawab 401 `unauthenticated` dengan `WWW-Authenticate: Bearer` jika token atau key tidak valid, expired, atau tidak dikirim. Server tidak membuat baris request untuk kasus ini dan tidak memotong quota. Lihat [Error code](/kode-error#unauthenticated).
