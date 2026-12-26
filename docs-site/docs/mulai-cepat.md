---
title: Mulai cepat
sidebar_position: 2
---

Ada dua langkah: ambil token, lalu kirim satu request sync. Simpan nilai secret di environment variable, jangan di kode atau URL.

## 1. Ambil token

```bash
curl -X POST https://<host-poolrouter>/v1/oauth/token \
  -d grant_type=client_credentials \
  -d client_id="${CLIENT_ID}" \
  -d client_secret="${CLIENT_SECRET}"
```

Response 200:

```json
{
  "access_token": "<jwt>",
  "token_type": "Bearer",
  "expires_in": 900
}
```

Token berlaku 900 detik dan tidak ada `refresh_token`. Detailnya ada di [Autentikasi](/autentikasi) dan [`issueToken`](/api/issue-token).

## 2. Kirim request sync

```bash
curl -X POST https://<host-poolrouter>/v1/endpoints/${ENDPOINT_ID}/sync \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "input": { "NAMA_LGKP": "Budi Santoso", "NIK": "0000000000000001" },
    "metadata": { "status_penerima_manfaat": "sesuai" }
  }'
```

Response 200 berisi `request_id`, `status` bernilai `done`, dan `result` untuk setiap elemen yang Anda kirim, tanpa NIK. Isi `input` dan `metadata` harus sesuai contract endpoint, yang bisa Anda ambil lewat [`getEndpointContract`](/api/get-endpoint-contract). Server menolak field yang tidak dikenal dengan 422.

Untuk pengiriman lewat queue, baca [Sync dan async](/sync-vs-async).
