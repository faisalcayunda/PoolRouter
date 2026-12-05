---
title: Webhook
sidebar_position: 5
---

Untuk permintaan asinkron, PoolRouter dapat mengirim status akhir ke `webhook_url` Anda (HTTPS) bila Anda punya webhook aktif. Satu pengiriman per permintaan yang mencapai `done`, `failed`, `expired`, atau `cancelled`. Spesifikasi event: [`requestTerminal`](/api/request-terminal).

## Body

Bentuknya sama dengan respons [`getRequest`](/api/get-request): `queue_id`, `status`, dan sesuai status `hasil`, `failure_reason`, atau `cancel_reason`. Tidak ada data input dan tidak ada NIK.

## Header

Pengiriman mengikuti Standard Webhooks.

| Header | Isi | Ikut ditandatangani |
|---|---|---|
| `webhook-id` | `request_id` (sama dengan `queue_id`) | Ya |
| `webhook-timestamp` | Detik Unix | Ya |
| `webhook-signature` | `v1,<base64(HMAC-SHA256(kunci, "{webhook-id}.{webhook-timestamp}.{body}"))>` | |
| `poolrouter-secret-versi` | Versi secret yang dipakai (integer); informatif | Tidak |

## Verifikasi tanda tangan

1. Susun string `{webhook-id}.{webhook-timestamp}.{body}` memakai body mentah persis seperti diterima.
2. Kunci adalah hasil decode base64 dari bagian secret setelah prefiks `whsec_` (secret berbentuk `whsec_` diikuti base64 dari 32 byte). Prefiks `whsec_` tidak ikut di-decode.
3. Hitung HMAC-SHA256 dari string itu dengan kunci tersebut, lalu encode base64 dan beri prefiks `v1,`.
4. Bandingkan dengan `webhook-signature` memakai pembanding waktu-konstan.
5. Tolak bila selisih `webhook-timestamp` dengan waktu Anda lebih dari 5 menit.
6. Buang duplikat berdasarkan `webhook-id`.

## Respons dari server Anda

Balas dengan status 2xx. Selain itu (termasuk 3xx; redirect tidak diikuti) dianggap gagal, dan saat ini tidak ada pengiriman ulang. Karena itu, gunakan [`getRequest`](/api/get-request) bila Anda perlu memastikan status akhir.
