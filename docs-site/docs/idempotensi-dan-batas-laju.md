---
title: Idempotensi dan batas laju
sidebar_position: 6
---

## Idempotency-Key

Header `Idempotency-Key` hanya berlaku untuk [`enqueueAsync`](/api/enqueue-async). Isinya 1 sampai 128 karakter ASCII yang dapat dicetak (0x20 sampai 0x7E), tanpa data pribadi.

| Situasi | Hasil |
|---|---|
| Kunci baru | 202, permintaan baru masuk antrean |
| Kunci sama, sidik sama | 200 dengan `queue_id` dan status terkini; tidak ada permintaan baru |
| Kunci sama, sidik berbeda | 422 `idempotency_key_konflik`; permintaan pertama tetap berjalan |
| Dikirim ke `/sync` | 400 `idempotency_key_tidak_didukung` |

Sidik adalah sidik idempotensi permintaan; selain isi permintaan, perhitungannya memakai endpoint tujuan (`endpoint_id` pada path). Pada 422, pakai kunci baru atau ulangi permintaan persis sama.

## Batas laju (429)

Setiap respons 429 membawa `Retry-After` (detik bulat, minimal 1). Tunggu sebanyak itu sebelum mencoba lagi.

| `kode` | Penyebab |
|---|---|
| `token_dibatasi` | Pembatas `POST /v1/oauth/token` habis |
| `kuota_habis` | Kuota periode upstream pool terpakai |
| `porsi_sync_habis` | Porsi sync atau rate limit jam berjalan upstream pool habis. Hanya muncul pada `/sync` |
| `penolakan_berlebih` | Pembatas penolakan client aktif |

Pada `/async`, 429 hanya berupa `kuota_habis` atau `penolakan_berlebih`.

Body `penolakan_berlebih` hanya berisi `type`, `title`, `status`, dan `kode`.

Arti lengkap tiap kode ada di [Kode error](/kode-error).
