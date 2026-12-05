---
title: Mulai cepat
sidebar_position: 2
---

Dua langkah: ambil token, lalu kirim satu permintaan sinkron. Nilai rahasia ditulis sebagai variabel lingkungan; jangan menaruhnya di kode atau URL.

## 1. Ambil token

```bash
curl -X POST https://<host-poolrouter>/v1/oauth/token \
  -d grant_type=client_credentials \
  -d client_id="${CLIENT_ID}" \
  -d client_secret="${CLIENT_SECRET}"
```

Respons 200:

```json
{
  "access_token": "<jwt>",
  "token_type": "Bearer",
  "expires_in": 900
}
```

Token berlaku 900 detik dan tidak ada `refresh_token`. Detail ada di [Autentikasi](/autentikasi) dan [`issueToken`](/api/issue-token).

## 2. Kirim permintaan sinkron

```bash
curl -X POST https://<host-poolrouter>/v1/endpoints/${ENDPOINT_ID}/sync \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "input": { "NAMA_LGKP": "Budi Santoso", "NIK": "3201234567890001" },
    "metadata": { "status_penerima_manfaat": "sesuai" }
  }'
```

Respons 200 berisi `request_id`, `status` bernilai `done`, dan `hasil` per elemen yang Anda kirim, tanpa NIK. Field `input` dan `metadata` harus sesuai kontrak endpoint; ambil kontraknya lewat [`getEndpointKontrak`](/api/get-endpoint-kontrak). Field yang tidak dikenal ditolak 422.

Untuk pengiriman lewat antrean, lihat [Sinkron dan asinkron](/sync-vs-async).
