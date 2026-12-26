---
title: Sync dan async
sidebar_position: 5
---

Path menentukan mode, bukan field di body. Path `/sync` memilih mode sync dan path `/async` memilih mode async.

| | Sync | Async |
|---|---|---|
| Operasi | [`submitSync`](/api/submit-sync) | [`enqueueAsync`](/api/enqueue-async) |
| Path | `POST /v1/endpoints/{endpoint_id}/sync` | `POST /v1/endpoints/{endpoint_id}/async` |
| Sukses | 200 `SyncResult` dengan `request_id`, `status: done`, `result` | 202 `EnqueueResponse` dengan `queue_id`, `status: queued` |
| Hasil | Pada response yang sama | Polling `getRequest` atau webhook |
| `Idempotency-Key` | Ditolak 400 | Opsional |

## Sync

Response memuat hasil provider. Jika panggilan tidak selesai dalam batas timeout, server menjawab 504 `sync_timeout` dengan `request_id` di body. Jika provider gagal, jawabannya 502 `retries_exhausted` atau `provider_error`, juga dengan `request_id`.

## Async

1. Kirim request ke `/async`. Jawaban 202 berisi `queue_id`.
2. Cek status dengan [`getRequest`](/api/get-request) (`GET /v1/requests/{queue_id}`), atau terima [webhook](/webhook). Polling tidak memakai quota.
3. Status memakai enum `ApiStatus`: `queued`, `processing`, `done`, `failed`, `expired`, `cancelled`. Status tidak pernah mundur.
4. `result` hanya ada saat `done`, `failure_reason` hanya saat `failed`, dan `cancel_reason` hanya saat `cancelled`.

Anda bisa membaca hasil `done` sedikitnya selama TTL pool downstream sejak `completed_at`.

### Cancel

[`cancelRequest`](/api/cancel-request) (`POST /v1/requests/{queue_id}/cancel`) hanya berhasil untuk request yang masih `queued`. Server menjawab 200 dengan `status: cancelled` dan `cancel_reason: cancelled_by_client`. Jika request sudah `processing` atau berstatus terminal, jawabannya 409 `cannot_cancel` dengan status terkini di body.

## Retry request dengan aman

Untuk jalur async, baca [Idempotency dan rate limit](/idempotensi-dan-batas-laju).
