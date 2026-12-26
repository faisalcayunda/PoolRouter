---
title: Idempotency dan rate limit
sidebar_position: 7
---

## Idempotency-Key

Header `Idempotency-Key` hanya berlaku untuk [`enqueueAsync`](/api/enqueue-async). Isinya 1 sampai 128 karakter ASCII yang tampak, tanpa spasi (0x21 sampai 0x7E), dan tanpa data pribadi.

| Situasi | Hasil |
|---|---|
| Key baru | 202, request baru masuk queue |
| Key sama, fingerprint sama | 200 dengan `queue_id` dan status terkini, tanpa request baru |
| Key sama, fingerprint berbeda | 422 `idempotency_key_conflict`, request pertama tetap berjalan |
| Dikirim ke `/sync` | 400 `idempotency_key_unsupported` |

Fingerprint dihitung dari isi request dan endpoint tujuan (`endpoint_id` pada path). Jika menerima 422, pakai key baru atau lakukan retry dengan request yang persis sama.

## Rate limit (429)

Setiap response 429 membawa `Retry-After` (detik bulat, minimal 1). Tunggu selama itu sebelum retry.

| `code` | Penyebab |
|---|---|
| `token_rate_limited` | Rate limit `POST /v1/oauth/token` habis |
| `quota_exhausted` | Quota periode upstream pool terpakai |
| `sync_share_exhausted` | Porsi sync atau rate limit jam berjalan upstream pool habis. Hanya muncul pada `/sync` |
| `too_many_rejections` | Limiter rejection client aktif |

Pada `/async`, 429 hanya berupa `quota_exhausted` atau `too_many_rejections`.

Body `too_many_rejections` hanya berisi `status`, `title`, `code`, dan `detail`.

Arti lengkap tiap `code` ada di [Error code](/kode-error).
