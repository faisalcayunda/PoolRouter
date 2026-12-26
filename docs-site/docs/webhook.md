---
title: Webhook
sidebar_position: 6
---

Untuk request async, PoolRouter dapat mengirim terminal status ke `webhook_url` Anda (HTTPS) jika Anda punya webhook aktif. PoolRouter mengirim satu webhook untuk setiap request yang mencapai `done`, `failed`, `expired`, atau `cancelled`, dan mengulangnya jika pengiriman gagal (lihat bagian retry di bawah). Spec event: [`requestTerminal`](/api/request-terminal).

## Tujuan pengiriman

URL webhook harus `https://` dan host-nya harus ada di allowlist yang dikelola administrator PoolRouter. Host yang resolve ke IP loopback atau privat ditolak. PoolRouter menunggu koneksi paling lama 5 detik dan seluruh pengiriman paling lama 10 detik, jadi balas 2xx dengan cepat dan kerjakan sisanya di luar request.

## Body

Bentuknya sama dengan response [`getRequest`](/api/get-request): `queue_id`, `status`, dan, sesuai statusnya, `result`, `failure_reason`, atau `cancel_reason`. Body tidak memuat data input maupun NIK.

## Header

Pengiriman mengikuti Standard Webhooks.

| Header | Isi | Signed |
|---|---|---|
| `webhook-id` | `request_id` (sama dengan `queue_id`) | Ya |
| `webhook-timestamp` | Detik Unix | Ya |
| `webhook-signature` | `v1,<base64(HMAC-SHA256(kunci, "{webhook-id}.{webhook-timestamp}.{body}"))>` | |
| `poolrouter-secret-version` | Versi secret yang dipakai (integer), hanya sebagai informasi | Tidak |

## Verifikasi signature

1. Susun string `{webhook-id}.{webhook-timestamp}.{body}` dari body mentah, persis seperti yang Anda terima.
2. Ambil key dengan men-decode base64 bagian secret setelah prefix `whsec_`. Secret berbentuk `whsec_` diikuti base64 dari 32 byte, dan prefix `whsec_` tidak ikut di-decode.
3. Hitung HMAC-SHA256 dari string itu dengan key tersebut, encode hasilnya ke base64, lalu beri prefix `v1,`.
4. Bandingkan hasilnya dengan `webhook-signature` memakai pembanding constant-time.
5. Tolak request jika `webhook-timestamp` berselisih lebih dari 5 menit dari waktu Anda.
6. Buang duplikat berdasarkan `webhook-id`.

## Response dari server Anda

Balas dengan status 2xx. PoolRouter menganggap status lain gagal, termasuk 3xx (redirect tidak diikuti).

PoolRouter mengulang pengiriman (retry) hanya untuk status 408, 429, dan 5xx, serta untuk kegagalan jaringan. Status lain, termasuk 3xx dan 4xx selain 408 dan 429, dianggap final dan tidak diulang. Secara bawaan ada sampai 6 percobaan. Jeda dasarnya 30 detik dan naik empat kali lipat tiap percobaan sampai batas 7200 detik, dengan jitter. Header `Retry-After` dari server Anda dihormati, juga dibatasi 7200 detik.

`webhook-id` tetap sama pada setiap retry, sedangkan `webhook-timestamp` dibuat ulang pada setiap pengiriman. Karena ada retry, satu terminal status bisa tiba lebih dari sekali, jadi buang duplikat berdasarkan `webhook-id`. Jika Anda perlu memastikan terminal status, panggil [`getRequest`](/api/get-request).
