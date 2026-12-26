---
title: Panduan integrasi
sidebar_position: 3
---

Panduan ini membawa tim aplikasi klien dari nol sampai berjalan di production: menerima credential, mengambil token, memanggil API sync dan async, menerima webhook, menangani error, lalu menjalankan checklist sebelum go-live. Setiap langkah menaut ke halaman yang menjelaskan detailnya, jadi panduan ini tidak mengulang isi halaman itu.

Semua contoh memakai data sintetis: `https://<host-poolrouter>` sebagai base URL, NIK palsu `0000000000000001`, dan UUID contoh yang sama dengan [referensi API](/api/poolrouter-downstream-api). Ganti dengan nilai yang Anda terima.

## Gambaran alur

1. Terima credential, `endpoint_id`, dan (untuk async dengan webhook) secret webhook dari administrator PoolRouter.
2. Ambil token dengan [`issueToken`](/api/issue-token) dan simpan sampai hampir expired.
3. Ambil contract endpoint dengan [`getEndpointContract`](/api/get-endpoint-contract) agar `input` dan `metadata` Anda sesuai.
4. Kirim request lewat `/sync` ([`submitSync`](/api/submit-sync)) atau `/async` ([`enqueueAsync`](/api/enqueue-async)).
5. Untuk async, ambil hasilnya lewat polling [`getRequest`](/api/get-request) atau webhook [`requestTerminal`](/api/request-terminal).
6. Tangani error dan retry sesuai kode di [Error code](/kode-error).

## 1. Yang Anda terima dari administrator

Pendaftaran client dan penerbitan credential dikerjakan administrator PoolRouter. Anda menerima:

| Item | Kegunaan |
|---|---|
| Base URL | Alamat PoolRouter untuk environment yang Anda tuju. |
| `client_id` dan `client_secret` | Credential OAuth untuk `POST /v1/oauth/token`. `client_id` berupa UUID. |
| API key | Alternatif credential, berbentuk `pr_<credential_id>_<secret>`, dikirim di header `X-API-Key`. `credential_id` di dalam key berupa 32 karakter hex huruf kecil tanpa tanda hubung. Bentuk ber-hubung atau huruf besar ditolak. Token OAuth adalah pilihan pertama. |
| `endpoint_id` | UUID endpoint yang ditugaskan ke client Anda. Mode sync atau async dipilih lewat path, bukan lewat `endpoint_id`. |
| URL webhook dan secret webhook | Hanya jika Anda memakai webhook. Secret berbentuk `whsec_` diikuti base64 dari 32 byte. |

Beberapa hal yang perlu Anda ketahui sebelum mulai:

- `client_secret`, API key, dan secret webhook hanya ditampilkan satu kali saat dibuat. Simpan langsung di secret manager atau environment variable, bukan di kode, repository, URL, atau log.
- Setiap credential punya masa berlaku. Saat dibuat, default dan maksimumnya 365 hari. Satu client dapat memiliki dua credential aktif sekaligus, sehingga Anda bisa memasang credential baru sebelum yang lama dicabut. Minta administrator untuk membuatnya sebelum masa berlaku habis.
- URL webhook harus `https://`, dan host-nya harus sudah didaftarkan administrator ke allowlist. Alamat yang resolve ke IP loopback atau privat ditolak. Lihat [Webhook](/webhook).
- Tanyakan juga apakah endpoint Anda dipakai untuk sync, async, atau keduanya.

## 2. Ambil token

```bash
curl -X POST https://<host-poolrouter>/v1/oauth/token \
  -d grant_type=client_credentials \
  -d client_id="${CLIENT_ID}" \
  -d client_secret="${CLIENT_SECRET}"
```

Credential juga boleh dikirim lewat HTTP Basic (`Authorization: Basic base64(client_id:client_secret)`) tanpa `client_id` dan `client_secret` di body. Response 200:

```json
{
  "access_token": "<jwt>",
  "token_type": "Bearer",
  "expires_in": 900
}
```

Beberapa konsekuensi untuk implementasi Anda:

- Token berlaku 900 detik dan tidak ada `refresh_token`. Setelah expired, panggil `issueToken` lagi.
- Cache token di memori dan pakai ulang untuk banyak request. Endpoint token punya rate limit 60 request per menit per `client_id` (burst 10) dan 120 per menit per IP, jadi mengambil token untuk setiap request akan cepat terkena 429 `token_rate_limited`.
- Perbarui token sedikit sebelum 900 detik habis (misalnya setelah 800 detik), dan tetap siapkan penanganan untuk 401 di tengah jalan: ambil token baru satu kali, lalu ulangi request. Jika 401 muncul lagi dengan token yang baru, credential Anda salah atau sudah tidak aktif, dan mengulang tidak akan membantu.
- Kirim token sebagai `Authorization: Bearer <access_token>`. Nilai `access_token` tidak memuat prefix `Bearer`.

Detail skema ada di [Autentikasi](/autentikasi).

## 3. Ambil contract endpoint

Sebelum mengirim data, baca field apa yang diterima endpoint Anda:

```bash
curl https://<host-poolrouter>/v1/endpoints/${ENDPOINT_ID}/contract \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

Contoh response 200:

```json
{
  "endpoint_config_version": 1,
  "endpoint_id": "0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e10",
  "input_fields": [
    { "name": "NIK", "type": "string", "required": true },
    { "name": "NAMA_LGKP", "type": "string", "required": true }
  ],
  "metadata_fields": [
    {
      "name": "status_penerima_manfaat",
      "type": "enum",
      "required": true,
      "description": "Status penerima manfaat",
      "allowed_values": ["sesuai", "tidak_sesuai"],
      "version": 1
    }
  ]
}
```

`input_fields` dan `metadata_fields` adalah daftar yang boleh Anda kirim. Field yang tidak ada di daftar ditolak dengan 422, dan nilai yang Anda kirim tidak pernah dikembalikan di body error. Untuk `metadata_fields` yang punya `allowed_values`, kirim salah satu nilai dari daftar itu. Jika `endpoint_config_version` berubah, ambil contract ulang.

Anda tidak perlu mengirim semua elemen di `input_fields`:

- Elemen dengan `"required": true` harus ada dan berisi nilai. Jika hilang, `null`, atau kosong, jawabannya 422 dengan satu item `errors[]` berbentuk `{ "loc": ["input", "<nama>"], "type": "missing", "msg": "<nama> is required" }`. NIK biasanya wajib.
- Elemen dengan `"required": false` boleh dihilangkan atau dikirim kosong. PoolRouter meneruskannya ke provider sebagai string kosong, dan elemen itu tidak muncul di `result`.
- Elemen yang Anda isi diperiksa dengan aturan elemen itu di sisi provider. Jika melanggar, jawabannya 422 dengan `loc` berisi `["input", "<nama>"]` dan `type` berupa `string_pattern_mismatch`, `date_format`, `enum`, `string_too_short`, atau `string_too_long`. Item itu membawa `ctx` hanya dengan nilai konfigurasi: `format` untuk `date_format`, `expected` (nilai yang diizinkan) untuk `enum`, `min_length` atau `max_length` untuk dua yang terakhir. `msg` adalah satu kalimat Inggris tanpa nilai yang Anda kirim dan tanpa pola regex. Elemen opsional yang kosong tidak diperiksa.

Pemeriksaan ini jalan sebelum quota dipakai, jadi request yang ditolak 422 tidak memotong quota, baik di sync maupun async.

## 4. Panggilan sync pertama

Kirim satu request ke `/sync`. Body selalu berbentuk `{ "input": {...}, "metadata": {...} }`, dan kedua field itu wajib.

```bash
curl -X POST https://<host-poolrouter>/v1/endpoints/${ENDPOINT_ID}/sync \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "input": { "NAMA_LGKP": "Budi Santoso", "NIK": "0000000000000001" },
    "metadata": { "status_penerima_manfaat": "sesuai" }
  }'
```

Response 200 (`SyncResult`):

```json
{
  "request_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f",
  "status": "done",
  "result": {
    "NAMA_LGKP": { "score": 90, "status": "match" }
  }
}
```

`result` berisi satu entri untuk setiap elemen yang Anda kirim dengan nilai, dengan nama elemen sebagai key. Elemen yang tidak dikirim atau kosong tidak muncul. `status` per elemen bernilai `match` atau `mismatch`, dan `score` berupa angka 0 sampai 100 atau `null` jika provider tidak memberi skor. Response tidak memuat NIK.

Hal yang perlu diperhatikan pada sync:

- Jangan kirim `Idempotency-Key`. Header itu dijawab 400 `idempotency_key_unsupported`.
- Jika panggilan melewati batas waktu, jawabannya 504 `sync_timeout`. Kegagalan provider dijawab 502 `retries_exhausted` atau `provider_error`. Kedua jenis error itu membawa `request_id`, jadi simpan nilainya di log Anda.
- Karena sync tidak punya idempotency key, retry setelah 504 atau 502 membuat request baru ke provider. Jika Anda tidak boleh memproses data yang sama dua kali, pakai jalur async.

Perbandingan lengkap sync dan async ada di [Sync dan async](/sync-vs-async).

## 5. Panggilan async dan polling

Kirim body yang sama ke `/async`. Sertakan `Idempotency-Key` (lihat bagian 7).

```bash
curl -X POST https://<host-poolrouter>/v1/endpoints/${ENDPOINT_ID}/async \
  -H "Authorization: Bearer ${ACCESS_TOKEN}" \
  -H "Idempotency-Key: ${IDEMPOTENCY_KEY}" \
  -H "Content-Type: application/json" \
  -d '{
    "input": { "NAMA_LGKP": "Budi Santoso", "NIK": "0000000000000001" },
    "metadata": { "status_penerima_manfaat": "sesuai" }
  }'
```

Response 202:

```json
{
  "queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f",
  "status": "queued"
}
```

Simpan `queue_id` bersama data bisnis Anda. Cek statusnya dengan `getRequest`. Polling tidak memotong quota.

```bash
curl https://<host-poolrouter>/v1/requests/${QUEUE_ID} \
  -H "Authorization: Bearer ${ACCESS_TOKEN}"
```

`status` mengikuti enum `ApiStatus` dan tidak pernah mundur:

| `status` | Arti | Field tambahan |
|---|---|---|
| `queued` | Masih menunggu di queue. | Tidak ada |
| `processing` | Sedang dikirim ke provider. | Tidak ada |
| `done` | Selesai. | `result`, bentuknya sama dengan response sync |
| `failed` | Gagal setelah request diterima. | `failure_reason`: `retries_exhausted` (kegagalan sementara, termasuk timeout pada request async, sampai retry habis), `provider_error`, `sync_timeout` (hanya untuk request sync, tidak muncul pada async), atau `object_inactive` (pool atau provider dinonaktifkan setelah request diterima) |
| `expired` | Expired sebelum diproses. | Tidak ada |
| `cancelled` | Dibatalkan. | `cancel_reason`: `cancelled_by_client`, `client_inactive`, `credential_inactive`, `endpoint_inactive`, `pool_inactive`, atau `provider_inactive` |

Status terminal adalah `done`, `failed`, `expired`, dan `cancelled`. Hentikan polling begitu salah satunya muncul.

Saran untuk polling: mulai dengan jeda pendek, lalu naikkan bertahap (misalnya 2, 4, 8 detik sampai batas atas yang masuk akal untuk kasus Anda), dan beri batas waktu total. Jika Anda sudah memakai webhook, polling cukup menjadi jaring pengaman. Hasil `done` tetap dapat dibaca sedikitnya selama TTL pool downstream sejak `completed_at`, jadi simpan hasilnya di sisi Anda begitu diterima.

Untuk membatalkan request yang belum diproses, panggil [`cancelRequest`](/api/cancel-request). Pembatalan hanya berhasil saat status masih `queued`. Jika sudah `processing` atau terminal, jawabannya 409 `cannot_cancel` dengan `current_status` terkini di body.

## 6. Terima webhook

Webhook menghemat polling untuk request async. PoolRouter mengirim satu `POST` ke URL webhook Anda untuk setiap request yang mencapai status terminal. Body-nya sama dengan response `getRequest` dan tidak memuat data input maupun NIK:

```json
{
  "queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f",
  "status": "done",
  "result": { "NAMA_LGKP": { "score": 90, "status": "match" } }
}
```

Setiap pengiriman membawa header `webhook-id`, `webhook-timestamp`, `webhook-signature`, dan `poolrouter-secret-version`. Skema signature (Standard Webhooks, HMAC-SHA256) dan aturan retry dijelaskan di [Webhook](/webhook). Berikut implementasi verifikasinya dalam Python:

```python
import base64
import hashlib
import hmac
import time

TOLERANSI_DETIK = 300


def verifikasi(secret: str, headers: dict, raw_body: bytes) -> bool:
    """Kembalikan True jika webhook sah. raw_body harus byte persis seperti diterima."""
    # Key HMAC adalah hasil decode base64 setelah prefix "whsec_".
    kunci = base64.b64decode(secret.removeprefix("whsec_"))

    h = {k.lower(): v for k, v in headers.items()}
    webhook_id = h.get("webhook-id")
    timestamp = h.get("webhook-timestamp")
    signature = h.get("webhook-signature")
    if not (webhook_id and timestamp and signature):
        return False
    try:
        if abs(time.time() - int(timestamp)) > TOLERANSI_DETIK:
            return False
    except ValueError:
        return False

    pesan = f"{webhook_id}.{timestamp}.".encode() + raw_body
    harapan = "v1," + base64.b64encode(
        hmac.new(kunci, pesan, hashlib.sha256).digest()
    ).decode()
    return hmac.compare_digest(harapan, signature)
```

Untuk memastikan implementasi Anda benar, uji dengan vektor berikut. Semua nilainya sintetis.

```text
secret             whsec_MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=
webhook-id         0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f
webhook-timestamp  1762387200
body               {"queue_id":"0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f","status":"done","result":{"NAMA_LGKP":{"score":90,"status":"match"}}}
webhook-signature  v1,b3+qYqFp/qMwtLuxfXQBQ1VPso8AGOo9kG2WIYLSrsQ=
```

Pada vektor ini selisih waktu akan melewati toleransi 5 menit, jadi uji bagian HMAC secara terpisah dari pengecekan timestamp.

Urutan di handler Anda:

1. Baca body mentah sebelum di-parse sebagai JSON. Parse ulang lalu serialisasi lagi akan mengubah byte-nya dan merusak signature.
2. Verifikasi signature dan timestamp. Jika gagal, balas 4xx (misalnya 400). Karena 4xx selain 408 dan 429 dianggap final, PoolRouter tidak melakukan retry. Artinya, jika verifikasi gagal karena secret di sisi Anda belum diperbarui, event itu tidak datang lagi dan harus dipulihkan lewat `getRequest`.
3. Buang duplikat berdasarkan `webhook-id`. Satu terminal status bisa tiba lebih dari sekali. Nilai `webhook-id` tetap sama pada setiap retry, sedangkan `webhook-timestamp` dibuat ulang pada setiap pengiriman.
4. Simpan event, balas 2xx secepatnya, dan kerjakan sisanya di luar request. PoolRouter menunggu paling lama 5 detik untuk koneksi dan 10 detik untuk seluruh pengiriman, dan tidak mengikuti redirect.
5. Pilih secret berdasarkan `poolrouter-secret-version` jika Anda menyimpan lebih dari satu. Header itu tidak ikut di-sign, jadi hanya pakai untuk memilih secret, lalu tetap verifikasi signature.

Setelah administrator merotasi secret webhook, pengiriman berikutnya memakai secret baru. Pasang secret baru di handler Anda segera setelah Anda menerimanya.

Webhook bukan satu-satunya sumber kebenaran. Secara bawaan PoolRouter mencoba sampai 6 kali, lalu berhenti. Untuk request yang statusnya belum terminal setelah waktu yang wajar menurut proses bisnis Anda, panggil `getRequest`.

Untuk pengujian di mesin lokal: alamat loopback dan IP privat ditolak sebagai tujuan webhook, jadi `localhost` tidak bisa dipakai. Gunakan polling saat pengembangan, atau minta administrator mendaftarkan host uji yang dapat dijangkau dari internet dengan HTTPS.

## 7. Idempotency key dan rate limit

Untuk `/async`, buat `Idempotency-Key` yang stabil per operasi bisnis, bukan per percobaan kirim. Contohnya UUID yang Anda simpan di baris data Anda sebelum request pertama. Dengan begitu, retry setelah timeout jaringan tidak membuat request ganda.

Aturannya, ringkas (tabel lengkap di [Idempotency dan rate limit](/idempotensi-dan-batas-laju)):

- Key baru: 202 dan request baru masuk queue.
- Key sama dan isi request sama: 200 dengan `queue_id` dan status terkini, tanpa request baru. Status pada response ini bisa sudah `done`.
- Key sama tetapi isi atau endpoint berbeda: 422 `idempotency_key_conflict`. Request pertama tetap berjalan.
- Format key: 1 sampai 128 karakter ASCII yang tampak (0x21 sampai 0x7E), tanpa spasi dan tanpa data pribadi.

Konsekuensinya untuk request yang `failed` atau `expired`: memakai key yang sama hanya mengembalikan status terkini request lama. Jika bisnis Anda memang ingin mengulang operasi itu, kirim sebagai operasi baru dengan key baru.

Setiap response 429 membawa `Retry-After` dalam detik bulat (minimal 1). Tunggu selama itu sebelum mengirim lagi.

| `code` | Muncul di | Artinya |
|---|---|---|
| `token_rate_limited` | `issueToken` | Rate limit token habis. |
| `quota_exhausted` | `/sync` dan `/async` | Quota periode habis. `Retry-After` bisa panjang, mengikuti window quota. |
| `sync_share_exhausted` | `/sync` saja | Porsi sync atau rate limit jam berjalan habis. |
| `too_many_rejections` | `/sync` dan `/async` | Limiter rejection untuk client Anda aktif. Body hanya berisi `status`, `title`, `code`, dan `detail`. |

Karena `Retry-After` untuk `quota_exhausted` bisa berjam-jam, jangan menahan thread atau koneksi sampai waktunya habis. Jadwalkan ulang pekerjaan itu. Untuk `sync_share_exhausted`, pindah ke `/async` adalah pilihan yang masuk akal jika kasus Anda mengizinkan. Untuk `too_many_rejections`, periksa dulu apakah client Anda mengirim request yang terus ditolak dengan 4xx, lalu perbaiki penyebabnya sebelum retry.

## 8. Error handling dan retry

Semua error berbentuk `application/problem+json`. Field `code` berasal dari daftar tertutup dan itulah yang sebaiknya dipakai logika program Anda, bukan teks `title`, `detail`, atau `msg`. Body tidak memuat `type` di tingkat atas; `type` hanya ada di tiap item `errors[]`. `detail` dan `msg` tidak pernah memuat nilai input, NIK, atau secret.

```json
{
  "status": 422,
  "title": "Unprocessable Entity",
  "code": "validation_error",
  "detail": "The request has 1 validation error.",
  "errors": [
    {
      "loc": ["input", "NAMA_LGKAP"],
      "type": "extra_forbidden",
      "msg": "NAMA_LGKAP is not an input element of this endpoint"
    }
  ]
}
```

Panduan retry berdasarkan status dan `code`:

| Status dan `code` | Retry? | Yang dilakukan |
|---|---|---|
| 400 `validation_error` | Tidak | Body bukan JSON yang sah. Perbaiki di sisi Anda. |
| 400 `idempotency_key_unsupported` | Tidak | Hapus `Idempotency-Key` dari panggilan `/sync`. |
| 401 `unauthenticated` | Satu kali | Ambil token baru lalu ulangi. Jika tetap 401, hentikan dan hubungi administrator. |
| 403 `object_inactive` | Tidak | Endpoint dinonaktifkan. Tidak ada `Retry-After`. Hubungi administrator. |
| 404 `not_found` | Tidak | `endpoint_id` atau `queue_id` salah atau bukan milik client Anda. Keduanya tidak dibedakan. |
| 409 `cannot_cancel` | Tidak | Baca `current_status` di body. |
| 422 `validation_error`, `invalid_metadata` | Tidak | Periksa `errors[]` dan cocokkan dengan contract endpoint. |
| 422 `idempotency_key_conflict` | Tidak | Pakai key baru, atau kirim request yang persis sama dengan yang pertama. |
| 429 | Ya, setelah `Retry-After` | Lihat tabel di bagian 7. |
| 502 `retries_exhausted` | Dengan hati-hati | Kegagalan sementara. Pada sync, retry membuat request baru. |
| 502 `provider_error` | Tidak | Kelas kegagalan yang tidak diulang oleh PoolRouter. Hubungi administrator dengan `request_id`. |
| 503 `service_unavailable` | Ya, setelah `Retry-After` | Selalu dengan `Retry-After` dalam detik bulat. Nilainya 5 bila layanan pendukung sedang tidak tersedia, atau waktu pemulihan tercepat bila semua akun provider yang melayani pool itu sedang istirahat atau bermasalah (request `/sync` saja). |
| 503 `object_inactive` | Tidak | Pool atau provider nonaktif, request ditolak dan tidak masuk queue. Tidak ada `Retry-After`. |
| 504 `sync_timeout` | Dengan hati-hati | Hasil request tidak diketahui. Catat `request_id`. |

Kerangka retry yang cukup untuk kebanyakan klien:

```python
import time


def kirim(request_fn, maks_percobaan=5):
    token_diperbarui = False
    for percobaan in range(1, maks_percobaan + 1):
        res = request_fn()
        if res.status_code < 400:
            return res
        try:
            body = res.json()
        except ValueError:
            body = {}
        kode = body.get("code")
        if res.status_code == 401 and not token_diperbarui:
            token_diperbarui = True
            perbarui_token()
            continue
        if res.status_code in (408, 429) or kode in ("service_unavailable", "retries_exhausted"):
            # retries_exhausted pada sync: retry membuat request baru, lihat tabel di atas.
            tunggu = int(res.headers.get("Retry-After", min(2 ** percobaan, 30)))
            time.sleep(tunggu)  # untuk jeda panjang, jadwalkan ulang di luar thread request
            continue
        raise ErrorApi(res.status_code, kode, body)
    raise ErrorApi.habis()
```

Untuk async, ada satu lapisan lagi: request yang sudah diterima (202) bisa berakhir `failed` atau `cancelled`. `failure_reason` dan `cancel_reason` ada di tabel bagian 5. Jangan memperlakukan status itu sebagai error HTTP, tetapi sebagai hasil bisnis yang perlu Anda tangani.

Catat selalu `request_id` (sync), `queue_id` (async), `code`, dan status HTTP di log Anda. Jangan mencatat NIK, token, `client_secret`, atau secret webhook. Daftar lengkap `code` ada di [Error code](/kode-error).

## 9. Checklist uji dan production

Gunakan environment uji dulu. Minta administrator menyiapkan base URL, credential, `endpoint_id`, dan (jika perlu) secret webhook terpisah untuk uji dan production. Jangan memakai ulang credential di keduanya.

Sebelum uji selesai:

- Token diambil, di-cache, dan diperbarui sebelum 900 detik. Test 401 dengan token yang sengaja diubah.
- Contract endpoint dibaca dan field yang dikirim sesuai. Test 422 dengan field yang tidak dikenal.
- Panggilan sync sukses dan error 502 dan 504 ditangani tanpa memproses data dua kali secara tidak sengaja.
- Panggilan async: 202, polling sampai `done`, dan satu kasus `cancelled` lewat `cancelRequest`.
- `Idempotency-Key` diuji: kirim dua kali dengan isi sama (200) dan dengan isi berbeda (422).
- Handler 429 menghormati `Retry-After` dan tidak menahan thread.
- Verifikasi webhook lolos pada vektor uji di bagian 6, menolak signature yang salah dan timestamp yang terlalu lama, serta membuang `webhook-id` duplikat.
- Handler webhook membalas 2xx dalam beberapa detik dan tidak mencatat body secara mentah ke log umum.

Sebelum go-live ke production:

- Base URL, `client_id`, `client_secret` (atau API key), `endpoint_id`, URL webhook, dan secret webhook diganti ke nilai production, dan semuanya berasal dari secret manager, bukan dari kode.
- Host webhook production sudah didaftarkan administrator ke allowlist dan dapat dijangkau lewat HTTPS dari luar.
- Jadwal rotasi credential sudah ada: masa berlaku maksimum 365 hari, dan Anda tahu siapa yang meminta credential baru kepada administrator.
- Alert di sisi Anda untuk 401 berulang, 429 `quota_exhausted`, 502, dan 503, serta untuk request async yang tidak terminal setelah batas waktu bisnis Anda.
- Log memuat `request_id` atau `queue_id` untuk setiap panggilan yang gagal, sehingga administrator dapat menelusurinya.
- Semua response diperlakukan sebagai `Cache-Control: no-store`: jangan simpan di cache perantara atau CDN.
