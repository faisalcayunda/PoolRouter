---
title: Sinkron dan asinkron
sidebar_position: 4
---

Mode ditentukan oleh path, bukan oleh field di body. Path `/sync` memilih mode sinkron dan path `/async` memilih mode asinkron.

| | Sinkron | Asinkron |
|---|---|---|
| Operasi | [`submitSync`](/api/submit-sync) | [`enqueueAsync`](/api/enqueue-async) |
| Path | `POST /v1/endpoints/{endpoint_id}/sync` | `POST /v1/endpoints/{endpoint_id}/async` |
| Sukses | 200 `SyncResult` dengan `request_id`, `status: done`, `hasil` | 202 `EnqueueResponse` dengan `queue_id`, `status: queued` |
| Hasil | Pada respons yang sama | Polling `getRequest` atau webhook |
| `Idempotency-Key` | Ditolak 400 | Opsional |

## Sinkron

Hasil provider dikembalikan pada respons yang sama. Bila panggilan tidak selesai dalam batas waktu, jawabannya 504 `timeout_sync` dengan `request_id` di body. Kegagalan provider dijawab 502 `retry_habis` atau `provider_error_permanen`, juga dengan `request_id`.

## Asinkron

1. Kirim permintaan ke `/async`. Jawaban 202 berisi `queue_id`.
2. Cek status dengan [`getRequest`](/api/get-request) (`GET /v1/requests/{queue_id}`), atau terima [webhook](/webhook). Polling tidak memakai kuota.
3. Status memakai enum `ApiStatus`: `queued`, `processing`, `done`, `failed`, `expired`, `cancelled`. Status tidak pernah mundur.
4. `hasil` hanya ada saat `done`, `failure_reason` hanya saat `failed`, `cancel_reason` hanya saat `cancelled`.

Hasil `done` bisa dibaca sedikitnya selama TTL pool downstream sejak `completed_at`.

### Membatalkan

[`cancelRequest`](/api/cancel-request) (`POST /v1/requests/{queue_id}/cancel`) hanya berhasil untuk permintaan yang masih `queued`; jawabannya 200 dengan `status: cancelled` dan `cancel_reason: dibatalkan_client`. Permintaan yang sudah `processing` atau berstatus akhir dijawab 409 `tidak_bisa_dibatalkan`, dengan status terkini di body.

## Mengulang permintaan dengan aman

Untuk jalur asinkron, lihat [Idempotensi dan batas laju](/idempotensi-dan-batas-laju).
