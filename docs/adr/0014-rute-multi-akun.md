# ADR-0014: Rute multi akun per provider dengan pemilihan otomatis yang sadar kuota

**Ringkasan:** Owner memutuskan (2026-11-20) bahwa satu provider boleh punya beberapa akun, misalnya lima API key untuk layanan upstream yang sama, dan PoolRouter membagi request ke akun-akun itu secara otomatis, seperti fallback akun 9router tetapi sadar kuota. Satu akun adalah satu upstream pool di bawah provider yang sama. ADR ini memutuskan delapan hal. (1) Strategi dipilih per downstream pool: `urutan` (fallback berprioritas), `round_robin`, atau `berbobot`, dengan `prioritas_rute` dan `bobot` per baris `downstream_pool_rute`. (2) Setiap upstream pool boleh menimpa secret global yang dirujuk template provider; nilainya disegel seperti secret lain dengan AAD yang mengikat upstream pool. Target pertama (Google Maps `key=`, Mapbox `access_token=`) membawa kunci di query URL, jadi template header tetap di luar lingkup. (3) Status kesehatan akun disimpan di Redis: istirahat untuk 429 dan kuota provider habis, circuit breaker untuk 401/403 dan 5xx/timeout beruntun, dan satu probe half-open. Status itu ditegakkan di eksekusi Lua yang sama dengan pemberian token. (4) Sync dan async memakai satu pemilih rute murni. Bila semua akun sync tidak sehat, jawabannya 503 `layanan_tidak_tersedia` dengan `Retry-After` = waktu pulih tercepat; bila semua habis kuota, 429 `kuota_habis`. (5) Dispatcher memilih akun per request, tidak lagi menguras rute pertama. (6) Kolom booking antrean `request.antre_upstream_pool_id` memperbaiki inkonsistensi intake dan dispatch async yang sudah ada secara laten di kode. (7) Retry: sync pindah akun paling banyak sekali, dan hanya setelah provider menolak secara eksplisit; async pindah akun lewat antrean. (8) Menonaktifkan satu akun (K-20) tidak menutup request yang percobaan terakhirnya di akun itu selama downstream pool-nya masih punya akun aktif lain: request itu pindah. Penegakan alokasi F1 untuk multi rute ditunda; downstream pool multi rute dengan alokasi ditolak 422. Bukti M-02 tetap per upstream pool (I-2): setiap percobaan memegang token dari tepat satu akun, yaitu akun yang dipanggil. Downstream pool dengan satu rute aktif menjalankan jalur F0 apa adanya. Risiko suspensi akun atau pelanggaran ToS provider sengaja di luar lingkup, sesuai keputusan owner.

- **Pemilik:** owner PoolRouter
- **Tanggal:** 2026-11-20
- **Status:** Diterima (owner, 2026-11-20). Jawaban owner atas pertanyaan rev 1 ada di §9. Belum ada kode. Rencana implementasi: `docs/superpowers/plans/2026-11-20-rute-multi-akun.md`.
- **Hubungan dengan ADR lain:** mengisi "strategi multi rute tetap F2" di ADR-0006 §4 (`docs/adr/0006-delta-arsitektur-f1.md` baris 89) dan menerapkan ADR-0006 §4 butir 13 (baris 118). Mengubah pemilihan kandidat dispatcher ADR-0001 §4 menjadi per request (D7). Mengubah tabel retry ADR-0001 §5a.3 secara bersyarat (D8 butir 4). Mengubah ADR-0001 §3a untuk penonaktifan upstream pool: aksi massal, gerbang §3a.4, dan pratinjau §3a.7 (D14); §3a.10 tetap berlaku bila tidak ada akun aktif lain. Mengubah satu deskripsi kontrak downstream: `Retry-After` pada 503 `layanan_tidak_tersedia` tidak lagi selalu 5 detik (D6 butir 2). Menambah dua operasi ke daftar step-up ADR-0011 butir 6. Menggantikan asumsi CW4 "satu rute per downstream pool" (`backend/crates/core/src/kuota/sumber_pg.rs` baris 54-56). Teks ADR-0005 tidak tersedia (§10).
- **Nomor:** 0014, nomor bebas berikutnya di `docs/adr/`, dikonfirmasi owner 2026-11-20. ADR-0011 baris 9 mencatat bahwa nomor 0005, 0008, 0009, dan 0010 dipakai di repo KB internal.
- **Acuan:** ADR-0001 rev 15 §3a, §4, §5a.1-§5a.3, §5a.7; ADR-0006 rev 3 §4; ADR-0007 §1 (F-2, F-6), §2 (I-1 sampai I-5), D1 butir 2, F3-6; ADR-0011 butir 6; ADR-0013; commit `5a59724` (satu login basis data); kode pada HEAD `2e76358`.

**Catatan sitasi.** Nomor baris merujuk HEAD `2e76358` (2026-11-20). Perubahan TLS yang tidak terkait sudah di-commit di `2e76358`, jadi tidak ada lagi berkas dengan tanda `@HEAD`. Path tanpa awalan berada di bawah `backend/crates/`.

## 1. Konteks

Sampai sekarang setiap downstream pool dilayani tepat satu upstream pool. Model datanya sudah N:M (`downstream_pool_rute` ber-PK `(downstream_pool_id, upstream_pool_id)`, `backend/migrations/20261103000001_config.sql` baris 173-177), dan ADR-0006 menyimpan atribut alokasi per baris rute "karena di F2 satu downstream pool bisa punya beberapa rute" (ADR-0006 baris 93). Admin API tetap memaksa satu rute, dan runtime ditulis dengan asumsi rute pertama.

Owner ingin satu provider punya beberapa akun dan PoolRouter memilih akun secara otomatis. Sebuah akun dilewati bila:

- kuota atau rate limit yang dilacak PoolRouter untuk akun itu habis;
- provider menjawab 429 (akun diistirahatkan selama `Retry-After`, atau selama nilai bawaan, lalu request pindah ke akun lain);
- provider menjawab 401/403, atau 5xx dan timeout terjadi beruntun (circuit breaker, dengan probe half-open untuk pulih);
- admin menonaktifkannya.

Semua aturan ini berlaku untuk sync dan async. Target pertama adalah API publik yang membawa kunci di query URL (Google Maps `key=`, Mapbox `access_token=`).

## 2. Fakta kode saat ini

| Ref | Fakta | Bukti |
|---|---|---|
| F-1 | Rute tidak punya kolom aktif, prioritas, atau bobot. Atribut alokasi F1 ada per baris rute. Komentar F1 menyatakan "rute aktif" = kedua pool aktif | `migrations/20261103000001_config.sql` 173-177; `migrations/20261104000001_f1_antrean_alokasi_retry.sql` 99-114 |
| F-2 | Admin API memaksa tepat satu rute: validasi `upstream_pool_ids.len() != 1` → 422, `tulis_rute` menghapus semua rute lalu menulis satu. Skema OpenAPI `max_items = 1`, "Exactly one in F0". Konsol mengirim satu | `webserver/src/admin/pool.rs` 874-876, 944-969; `webserver/src/api/admin.rs` 909-911; `admin-api.yaml` 4491-4496; `frontend/src/features/pool/downstreamForm.ts` 131 |
| F-3 | Panduan konsol menyebut "API menerima beberapa upstream pool per downstream pool". Ini bertentangan dengan F-2 | `docs/panduan-konsol/pool.md` 6, 60 |
| F-4 | Nama upstream pool tidak ada di API. Kolom `nama` diisi otomatis `upstream-{id}`, dan konsol mengenali upstream pool dari nama provider-nya. Lima akun satu provider tidak bisa dibedakan | `webserver/src/admin/pool.rs` 431-432; `webserver/src/api/admin.rs` 850-893; `docs/panduan-konsol/pool.md` 12 |
| F-5 | Sync memuat rute aktif urut `upstream_pool_id`. Kuota intake mencoba rute berurutan dan rute pertama yang lolos dipakai. Token hanya diminta di rute itu; bila token ditolak, request ditolak tanpa mencoba rute berikutnya. Sync selalu satu percobaan (`nomor_percobaan: 1`, `attempt_no` 1) | `webserver/src/downstream/permintaan.rs` 469-511, 836; `webserver/src/api/downstream_sesi.rs` 441-464, 907-913, 1040-1076 |
| F-6 | Intake async memakai fungsi yang sama, tetapi rute yang lolos dibuang (`Ok(_) => {}`). Skrip intake menaikkan `pr:antre:{<pool>}` milik rute yang lolos. Baris `queued` ditulis tanpa `upstream_pool_id` | `webserver/src/api/downstream_sesi.rs` 703-710; `core/src/kuota/lua/potongan/intake.lua` 70; `webserver/src/downstream/permintaan.rs` 645-652 |
| F-7 | Dispatcher berputar per upstream pool. Request baru hanya diambil dari downstream pool yang rute aktif pertamanya (`SQL_RUTE_PERTAMA`) adalah pool itu. Request yang menunggu retry dipaku ke pool percobaan sebelumnya. Semua penolakan token selain retry budget menghentikan pool itu untuk putaran berjalan | `controller/src/dispatcher.rs` 245-284, 311-408, 134-140, 370-377; `core/src/kuota/sumber_pg.rs` 57-62 |
| F-8 | Worker membaca konfigurasi `r.upstream_pool_id`, klaim slot mengurangi `antre` pool itu, dan retry menaikkan `antre` pool itu lagi | `worker/src/handler.rs` 104-124, 378-381, 593-595; `core/src/kuota/lua/slot_klaim.lua` 66-69 |
| F-9 | Rebuild, penyapu, dan metrik antrean mengatribusikan `antre` ke `COALESCE(upstream_pool_id, rute pertama)`. Reconciler menambah satu ke `upstream_pool_id`. Rebuild hanya membangun pool aktif | `core/src/kuota/sumber_pg.rs` 64-70, 189-196, 437; `controller/src/penyapu.rs` 153, 247; `controller/src/metrik_platform.rs` 64; `controller/src/reconciler.rs` 220 |
| F-10 | **Inkonsistensi intake/dispatch async: terkonfirmasi, laten.** Bila rute 1 penuh dan rute 2 lolos intake, `antre` rute 2 naik (F-6), tetapi request hanya bisa dikuras rute 1 (F-7), dan klaim worker mengurangi `antre` rute 1 (F-8). Akibatnya: (a) kapasitas rute 2 tidak pernah dipakai async; request menunggu kuota rute 1 atau berakhir `expired`; (b) `antre` rute 2 tetap tinggi sampai rebuild, dan karena intake sync menolak saat `terpakai + antre >= Q` (`potongan/intake.lua` 52-53), sync di rute 2 ikut ditolak; (c) `antre` rute 1 terhitung kurang, jadi rute 1 menerima berlebih; (d) rebuild menulis ulang semuanya ke rute 1 (F-9). Kondisi ini hanya bisa dicapai lewat SQL atau seed karena F-2 | baris di atas |
| F-11 | **Alokasi F1 belum ditegakkan di runtime.** `alokasi.rs` menyebut dirinya prefactor; penegakan menunggu ARC-109/ARC-114. Metode `intake_alokasi`, `ambil_token_alokasi`, dan `tambah_attempts_alokasi` hanya dipanggil dari `core/tests` dan `worker/tests`. Dispatcher dan webserver memakai skrip F0. `AnggaranHabis` diperlakukan sebagai `Berhenti`, bukan "lewati pool ini" seperti ADR-0006 §4 butir 8 | `core/src/kuota/alokasi.rs` 21-27; `controller/src/dispatcher.rs` 352, 519-528; `webserver/src/downstream/kuota_gerbang.rs` 111-141; grep `_alokasi(` di `backend/crates` |
| F-12 | Secret provider global per nama sejak F4, dibuka hanya berdasarkan nama. AAD envelope adalah nama saja. Sejak commit `5a59724` semua komponen memakai satu login basis data; tidak ada lagi grant per peran | `migrations/20261105000003_f4_secret_global.sql` 33-42; `worker/src/handler.rs` 657-689; `webserver/src/downstream/pemanggil.rs` 381; `core/src/secret.rs` 172-185, 205-230; `git show 5a59724` |
| F-13 | Placeholder `{{secret.*}}` hanya dipindai di `base_url` dan `body_template`. Dokumen provider tidak punya template header, dan `kirim` hanya memasang `content-type`. Kunci di query URL tidak sampai ke log: `log_url` dirender dengan penanda secret, dan galat reqwest dicatat tanpa URL. Allowlist egress diturunkan dari `base_url`, lalu URL hasil render diperiksa lagi | `adapter-provider/src/dokumen.rs` 57-67, 316-327, 373-392; `worker/src/handler.rs` 326; `adapter-provider/src/client.rs` 393-412, 405-407, 466-469; `webserver/src/downstream/pemanggil.rs` 123, 261, 270 |
| F-14 | Respons provider hanya membawa status dan body, sehingga `Retry-After` tidak terbaca. Pemetaan HTTP: 401/403 → `AuthDitolak`, 429 → `RateLimit`, 5xx → `HttpServer`. `auth_ditolak` dan `kuota_provider_habis` bersifat final (tidak di-retry) | `adapter-provider/src/hasil.rs` 21-24; `adapter-provider/src/client.rs` 409-411; `adapter-provider/src/error.rs` 66-74; `core/src/retry.rs` 71-82, 187-188 |
| F-15 | Retry budget berlaku untuk setiap percobaan `nomor > 1`, dihitung per upstream pool | `core/src/kuota/lua/potongan/ambil_token.lua` 78-106 |
| F-16 | Akun yang melayani setiap percobaan sudah tercatat: `transaction_log.upstream_pool_id` NOT NULL dan dibekukan R-03. Baris log sync tidak mengisi `downstream_pool_id`, sedangkan worker mengisinya | `migrations/20261103000002_request_log.sql` 208, 269-281; `migrations/20261104000001_f1_antrean_alokasi_retry.sql` 186-200; `webserver/src/downstream/permintaan.rs` 833-836; `worker/src/handler.rs` 139-143 |
| F-17 | K-20 menonaktifkan upstream pool: request `queued`/`dispatched` yang `upstream_pool_id`-nya pool itu ditutup (`cancelled` bila belum pernah dicoba, `failed`/`objek_nonaktif` bila sudah). Gerbang yang sama dipakai CAS worker dan penyapu, dan pratinjau hanya menghitung dua angka itu. Request baru yang belum di-dispatch tidak tersentuh (§3a.10) | `migrations/20261103000003_functions.sql` 46-70, 214-251, 286-300; `worker/src/handler.rs` 128-132, 145-167; `controller/src/penyapu.rs` 146-175; ADR-0001 baris 220-236 |
| F-18 | Metrik dan dasbor sudah per `upstream_pool_id`; dasbor membaca `upstream_pool.nama` | `core/src/upstream_metrik.rs` 1-15, 56; `webserver/src/admin/dasbor.rs` 66-67, 86-91, 404 |
| F-19 | Worker menemukan upstream pool baru secara berkala dan membuka satu consumer per antrean `pr.jobs.upstream.<id>`. Akun baru tidak butuh perubahan topologi | `worker/src/main.rs` 173-191; `core/src/queue.rs` 36-38 |
| F-20 | Tidak ada validasi bahwa upstream pool rute dan endpoint yang memakai downstream pool berada di provider yang sama | `webserver/src/admin/pool.rs` 994-1150 dan `webserver/src/admin/endpoint.rs` tidak memeriksanya; grep tanpa hasil |
| F-21 | Tidak ada aturan basis data yang memaku `request.upstream_pool_id` sesudah dispatch atau membatasi `attempt_count` sync pada 1. Trigger transisi hanya membekukan kolom identitas dan hasil terminal; `chk_attempt` hanya mensyaratkan `>= 1` untuk `in_flight`/`done`/`failed`; yang dibekukan per baris adalah identitas `transaction_log`. Intake blend F3 baru ada sebagai skema; tidak ada kode Rust yang menyisipkan anak blend | `migrations/20261103000002_request_log.sql` 68-71, 146-157; `migrations/20261104000001_f1_antrean_alokasi_retry.sql` 186-200; grep `upstream_pool_id\|attempt_count\|attempt_no` di `backend/migrations`; grep `blend` di `backend/crates/*/src` hanya mengenai `worker/src/handler.rs` |
| F-22 | 503 `layanan_tidak_tersedia` saat ini hanya untuk Redis fail-closed, tanpa baris `request`, dengan `Retry-After` tetap 5 detik di kode dan di kontrak downstream | `webserver/src/downstream/layers.rs` 82-88, 201-205; `backend/openapi/downstream-api.yaml` 173-185, 486-498; ADR-0001 baris 341 |

## 3. Invarian

Setiap keputusan di bawah diuji terhadap invarian ini. Keputusan yang melanggar salah satunya ditolak.

| Ref | Invarian | Sumber |
|---|---|---|
| I-2 | Jaminan M-02 ada di pemberian token per upstream pool. Di sini: setiap percobaan memegang tepat satu token, dari akun yang dipanggil, dan dihitung di counter akun itu | ADR-0005 lewat ADR-0006 baris 118 dan ADR-0007 baris 69 |
| I-4 | Body log dibuat secara konstruksi, bukan dengan mencari dan mengganti secret | ADR-0007 baris 39 |
| EN-04 | `request.upstream_pool_id` baru terisi saat dispatch | ADR-0006 baris 17; `functions.sql` 62 |
| R-1 | Downstream pool dengan satu rute aktif berperilaku persis seperti HEAD: skrip Redis, urutan panggilan, jawaban, dan baris yang ditulis sama | baru |
| R-2 | Status kesehatan hanya bisa menolak. Ia tidak pernah memberi token yang ditolak gerbang F0, sama seperti tahap anggaran F1 | baru; pola ADR-0006 baris 107 |
| R-3 | Tidak ada kode masalah downstream baru, dan tidak ada nilai `status`, `reject_reason`, `failure_reason`, `cancel_reason`, atau `alasan` history baru. Satu-satunya perubahan kontrak downstream adalah deskripsi nilai `Retry-After` pada 503 `layanan_tidak_tersedia` (D6 butir 2) | `migrations/20261103000002_request_log.sql` 22-27; F-22 |

## 4. Keputusan

### D1. Model data

Satu migrasi aditif `backend/migrations/20261126000001_f2_rute_multi_akun.sql` dengan berkas rollback.

1. `downstream_pool.strategi_rute text NOT NULL DEFAULT 'urutan' CHECK (strategi_rute IN ('urutan', 'round_robin', 'berbobot'))`.
2. `downstream_pool_rute.prioritas_rute smallint NOT NULL DEFAULT 1 CHECK (prioritas_rute BETWEEN 1 AND 100)`, dengan 1 = dicoba paling dulu. Kolom ini sengaja tidak diberi nama `prioritas`, karena `downstream_pool.prioritas` sudah berarti prioritas antrean (`config.sql` 167).
3. `downstream_pool_rute.bobot smallint NOT NULL DEFAULT 1 CHECK (bobot BETWEEN 1 AND 1000)`. Hanya dibaca bila strategi `berbobot`.
4. `downstream_pool_rute.aktif boolean NOT NULL DEFAULT true`: penonaktifan lunak, yaitu "keluarkan akun ini dari rotasi downstream pool ini". Ini bukan entitas K-20, jadi tidak menutup atau memindahkan request dan tidak memakai dialog K-20. Rute aktif sekarang berarti `r.aktif AND u.aktif` (komentar F1 baris 99 diperbarui). `fn_alokasi_kelebihan` tidak diubah: rute nonaktif tetap dihitung dalam Σ alokasi, jadi mengaktifkan lagi tidak pernah melampaui Q.
5. Paling banyak 10 rute per downstream pool, ditegakkan admin API **[asumsi, dikonfirmasi owner sebagai asumsi]**.
6. **Satu provider untuk downstream pool multi rute** (keputusan owner). Constraint trigger `tg_rute_satu_provider` (DEFERRABLE INITIALLY DEFERRED) pada `downstream_pool_rute` (INSERT/UPDATE), `upstream_pool` (UPDATE OF `provider_id`), dan `downstream_endpoint` (INSERT/UPDATE OF `provider_id`, `downstream_pool_id`) menolak keadaan di mana downstream pool dengan **dua rute atau lebih** punya rute ke upstream pool dari provider yang berbeda dengan provider endpoint yang memakainya (F-20). Downstream pool satu rute tidak diperiksa, supaya data dan suntingan yang sah hari ini tetap sah (R-1). Migrasi tidak berhenti karena data lama; ia mencatat pelanggaran yang ada dengan `RAISE NOTICE`. Rute lintas provider tetap di luar lingkup (ADR-0007 baris 258).
7. `request.antre_upstream_pool_id uuid NULL REFERENCES upstream_pool`: akun yang counter `antre`-nya memegang request async yang belum pernah di-dispatch (D7). CHECK `mode = 'async' OR antre_upstream_pool_id IS NULL` dan `status <> 'rejected' OR antre_upstream_pool_id IS NULL`. Indeks parsial `WHERE status IN ('queued', 'dispatched')`. Kolom ini tidak tampil di API downstream. Baris F0 tetap NULL, dan tidak ada baris `request` yang di-UPDATE oleh migrasi.
8. Data lama: rute yang ada mendapat nilai bawaan, sehingga downstream pool satu rute memenuhi R-1. Downstream pool multi rute yang dibuat di luar API (seed atau SQL) mendapat strategi `urutan` dengan prioritas sama, sehingga diurutkan berdasarkan `upstream_pool_id`, sama dengan urutan sync di HEAD (`permintaan.rs` 478).

### D2. Override secret per upstream pool

1. Tabel `upstream_pool_secret (upstream_pool_id uuid REFERENCES upstream_pool, nama_secret text REFERENCES provider_secret (nama_secret) ON DELETE RESTRICT, secret_versi, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_at, diubah_oleh, PRIMARY KEY (upstream_pool_id, nama_secret))`. Kolom envelope dan CHECK panjangnya disalin dari `f4_secret_global.sql` 33-42.
2. Override hanya boleh untuk nama yang ada di `provider_secret` (FK). Dengan begitu validasi template provider (`{{secret.X}}` harus ada) tidak berubah, dan setiap akun tanpa override tetap punya nilai. `deleteSecret` menjawab 409 juga bila nama itu masih ditimpa sebuah upstream pool.
3. **AAD mengikat baris.** AAD override adalah `upstream_pool:<upstream_pool_id>:<nama_secret>`. Nama secret tidak boleh memuat `:` (regex `f4_secret_global.sql` 34), jadi ruang AAD-nya tidak bertabrakan dengan secret global, yang AAD-nya nama saja (`secret.rs` 172-185). Ciphertext yang dipindah ke akun lain atau ke tabel global gagal dibuka. Kegagalan itu adalah galat konfigurasi sebelum efek samping apa pun, seperti secret yang hilang (`handler.rs` 685-687): tanpa panggilan, tanpa baris log.
4. **Resolusi.** Satu kueri untuk nama yang dirujuk template: override `(upstream_pool_id, nama)` bila ada, selain itu global `(nama)`. Fungsi bersama ini menggantikan dua kueri berbasis nama di worker (`handler.rs` 662-664) dan webserver (`pemanggil.rs` 381). Yang dipakai adalah upstream pool percobaan itu.
5. **Penyamaran.** `payload_respons` (`dokumen.rs` 415) menerima peta secret hasil gabungan, sehingga nilai override yang digemakan provider ikut disamarkan (`handler.rs` 503-508; `pemanggil.rs` 289). Body dan URL log permintaan tetap dibuat secara konstruksi (I-4; `dokumen.rs` 373-392).
6. **Egress tidak berubah.** Allowlist tetap diturunkan dari `base_url` dokumen provider, dan URL hasil render tetap diperiksa (F-13). Override tidak bisa mengarahkan panggilan ke host lain.
7. **Perlindungan.** Sejak `5a59724` tidak ada grant per peran yang bisa ditulis. Perlindungannya adalah envelope KEK, AAD yang mengikat baris, dan jalur kode: admin API hanya menulis dan menghapus, tidak pernah membaca nilai.
8. **Audit.** `audit_konfigurasi.entitas_jenis` ditambah `upstream_pool_secret` (CHECK terakhir di `f4_secret_global.sql` 50-53). `nilai_baru` berisi `{nama_secret, secret_versi}`, tidak pernah nilainya.
9. Menulis atau menghapus override menghapus kunci kesehatan akun itu (D3), karena kunci baru berarti breaker dimulai dari awal.
10. **Kunci di query URL, tanpa template header** (keputusan owner). Target pertama membawa kunci di query (`?key={{secret.GMAPS_KEY}}`, `?access_token={{secret.MAPBOX_TOKEN}}`), dan itu sudah didukung `base_url` (F-13). Template header tetap di luar lingkup. Karena kunci ada di URL, tiga jalur sudah dipastikan tidak membocorkannya: `log_url` memakai penanda secret, galat reqwest dicatat lewat `without_url()`, dan `Debug` `Rakitan` menyamarkan URL kabel (F-13). Kode baru wajib mengikuti aturan yang sama: `kabel_url` tidak pernah masuk `tracing`, galat, metrik, atau Redis.

### D3. Status kesehatan akun

1. **Lokasi: Redis**, hash `pr:sehat:{<upstream_pool_id>}`. Kunci ini memakai hash tag yang sama dengan kunci kuota pool itu, sehingga eksekusi token bisa membacanya (D1.7 ADR-0001). PostgreSQL tidak dipakai, karena status ini sementara, dibaca di jalur panas, dan butuh TTL. PostgreSQL hanya menyimpan konfigurasi. Bila kunci hilang karena failover atau flush, semua akun dianggap `tertutup`; dalam kasus terburuk, setiap akun yang rusak menerima satu panggilan buruk lagi lalu terbuka kembali. Kuota tetap fail-closed seperti sekarang.
2. **Medan hash:** `k` keadaan (`tertutup` | `istirahat` | `terbuka` | `setengah_terbuka`), `s` sampai (mikrodetik), `g` gagal beruntun, `b` jumlah buka beruntun, `a` alasan terakhir (`rate_limit` | `kuota_provider` | `auth` | `gagal_sementara`), `p` member probe (`<request_id>:<n>`). Tidak ada secret atau NIK di hash ini.
3. **Masukan dari hasil panggilan** (pemetaan murni `kelas_sehat`):

| Hasil percobaan | Masukan | Efek |
|---|---|---|
| `berhasil` | `ok` | `tertutup`: `g = 0`. `setengah_terbuka` dengan `p` = member ini: kunci dihapus (pulih). Di `istirahat` atau `terbuka`: tidak berubah; hasil terlambat dari sebelum breaker terbuka tidak menutupnya |
| `rate_limit_provider` (429) | `rate_limit` | `istirahat`, `s = now + clamp(Retry-After atau bawaan, 1 s, maks)`. Bila `s` yang sudah ada lebih lambat, `s` itu dipertahankan. Probe yang dijawab 429 juga masuk `istirahat` dan mengembalikan `b = 0` dengan sengaja: akun menjawab dan hidup, jadi penggandaan durasi buka mulai dari awal |
| `kuota_provider_habis` | `kuota_provider` | `istirahat`, `s = now + istirahat_kuota_provider` |
| `auth_ditolak` (401/403) | `auth` | Langsung `terbuka`, `b += 1`, `s = now + min(maks, buka_auth × 2^(b-1)) × jitter` |
| `timeout`, `koneksi`, `tls`, `provider_sementara` (5xx) | `gagal_sementara` | `tertutup`: `g += 1`; bila `g >= ambang` maka `terbuka`, `b = 1`, `g = 0`, `s = now + buka_dasar × jitter`. Probe yang gagal: `terbuka`, `b += 1`, durasi digandakan sampai `maks` |
| `respons_tidak_valid`, `lainnya` | `netral` | Tidak berubah. Bila dari probe: pulih, karena akun menjawab dan lolos autentikasi |

4. **Nilai bawaan** di `konfigurasi_platform`, dengan trigger rentang sendiri (pola `tg_konfigurasi_f1`). Semuanya **[asumsi]**, dan owner menyetujui tetap sebagai asumsi: `akun_istirahat_bawaan_detik` 30 (1-3.600), `akun_istirahat_maks_detik` 3.600 (60-86.400), `akun_istirahat_kuota_provider_detik` 3.600 (60-86.400), `akun_ambang_gagal_beruntun` 5 (1-100), `akun_buka_dasar_detik` 30 (5-3.600), `akun_buka_auth_detik` 300 (30-86.400), `akun_buka_maks_detik` 1.800 (60-86.400).
5. **TTL kunci:** `(s - now) + 1 jam` untuk `istirahat` dan `terbuka`; 1 jam untuk `tertutup` dengan `g > 0` (gagal beruntun lupa setelah 1 jam tenang). Kunci dihapus saat kembali `tertutup` dengan `g = 0`.
6. **Jitter** ±20% pada durasi buka, diambil dari CSPRNG di Rust dan dikirim sebagai ARGV (Lua tidak punya sumber acak yang aman). Tujuannya supaya akun-akun yang terbuka bersamaan saat provider padam tidak half-open serentak.
7. Hanya percobaan yang kembali (ada respons atau galat transport) yang menjadi masukan, sama dengan aturan `poolrouter_upstream_attempts_total` (`upstream_metrik.rs` 4-11). Percobaan yang ditutup reconciler (`tidak_diketahui`) tidak menjadi masukan.
8. Pencatatan dilakukan oleh worker dan oleh task sync webserver, sesudah panggilan dan sebelum penulisan basis data, dengan skrip atomik `sehat_catat.lua`, best-effort dengan batas 250 ms (§5a.4). Pencatatan selalu berjalan, juga untuk akun di downstream pool satu rute. Pencatatan hanya mengubah Redis; perilaku downstream pool satu rute tidak berubah karena status itu tidak pernah dibaca di jalurnya (D4 butir 5).

### D4. Penegakan di eksekusi Lua token

1. Dua skrip baru, `kuota_ambil_token_rute.lua` dan `kuota_intake_rute.lua`. Nama kedua dipakai ADR-0005 (dirujuk ADR-0007 baris 69). Keduanya dirakit dari `kerangka` (`potongan/kerangka.lua` 9-19) ditambah potongan `potongan/sehat.lua`: hook `gerbang_sehat` sebelum gerbang F0 dan hook `catat_probe` di tahap tulis. Skrip F0 dan F1 tidak diubah.
2. **Gerbang token:** tanpa kunci atau `tertutup`: lanjut ke gerbang F0. `istirahat` dengan `now < s`: tolak `akun_istirahat`, `tunggu = s - now`; selain itu lanjut. `terbuka` dengan `now < s`: tolak `akun_istirahat`; selain itu lanjut sebagai calon probe. `setengah_terbuka`: bila slot member `p` masih hidup di `pr:slot:{<pool>}`, tolak `akun_istirahat` dengan `tunggu` = sisa umur slot itu; selain itu lanjut sebagai calon probe. Bila semua gerbang F0 lolos dan request ini calon probe, skrip menulis `k = setengah_terbuka`, `p = member` di eksekusi yang sama dengan `ZADD` slot.
3. **Probe tunggal.** Karena probe hanya ditetapkan bersama pemberian token dalam satu EVAL, dua pemanggil (beberapa replika webserver dan dispatcher) tidak bisa sama-sama menjadi probe. Umur probe sama dengan umur slot-nya (`timeout + 60 s`, `sumber_pg.rs` 35-38). Worker yang mati membebaskan probe tanpa TTL tambahan.
4. Jawaban baru `akun_istirahat` (dengan `tunggu_mikro`) menjadi varian `HasilToken::AkunIstirahat`. `kuota_intake_rute.lua` menjawab `akun_terbuka` (dengan `tunggu_mikro`) hanya untuk `terbuka` dengan `now < s`, bukan untuk `istirahat`, dan tanpa `INCR antre`. Sync memperlakukannya sebagai penolakan kesehatan (D6); async hanya sebagai preferensi booking, bukan penolakan (D7 butir 1).
5. Skrip `_rute` dipakai hanya bila downstream pool request itu punya minimal dua rute aktif. Downstream pool satu rute tetap memakai skrip F0 (R-1). Akibatnya, akun yang juga menjadi satu-satunya rute downstream pool lain tetap melayani downstream pool itu walaupun breaker-nya terbuka bagi downstream pool multi rute (§7).
6. Tahap anggaran F1 tidak dirakit ke `kuota_ambil_token_rute.lua` sekarang. Ia ditambahkan bersama penegakan alokasi multi rute yang ditunda (D12).

### D5. Pemilih rute

1. Fungsi murni di `core`: `urutkan_rute(strategi, rute_aktif, kursor, acak, hindari) -> Vec<Uuid>`. Hasilnya urutan lengkap akun yang akan dicoba. Pemanggil meminta token berurutan, dan token pertama yang diberikan menang.
2. `urutan`: `(prioritas_rute, upstream_pool_id)`. Prioritas yang sama diurutkan berdasarkan id, jadi deterministik.
3. `round_robin`: urut id, lalu diputar sebanyak `kursor mod n`. Kursor adalah penghitung per proses per downstream pool. Setiap replika webserver punya kursornya sendiri; sebaran total tetap kira-kira rata, dan kursor dispatcher mulai dari nol saat leader berganti. Keadilan round robin bukan properti kebenaran.
4. `berbobot`: permutasi acak berbobot Efraimidis-Spirakis (`kunci_i = u_i^(1/bobot_i)`, urut menurun) dengan CSPRNG. Tanpa keadaan, sehingga aman untuk banyak replika. Sumber acak disuntikkan supaya uji deterministik.
5. **Anti-afinitas retry:** untuk percobaan ke-2 dan seterusnya, akun percobaan sebelumnya (`request.upstream_pool_id`) dipindah ke ujung urutan bila ada akun lain.
6. **Isi lalu limpahkan.** Urutan adalah preferensi. Akun berikutnya hanya dipakai bila token akun sebelumnya ditolak saat itu (kuota, rate, konkurensi, porsi sync, istirahat). Pada `urutan`, beban di atas kapasitas akun prioritas 1 melimpah ke akun prioritas 2. Pada `berbobot`, bobot berlaku selama tidak ada akun yang menolak.

### D6. Sync

1. **Sebelum panggilan.** Request mengikuti urutan pemilih. Untuk setiap akun: intake (sekali per akun per request; hasilnya disimpan untuk putaran berikutnya), lalu token (`sync = 1`, `nomor = 1`). Token pertama yang diberikan menang. Penolakan dicatat per akun dalam tiga kelas:
   - **kuota:** intake `kuota_habis` atau `antrean_penuh`, atau token `KuotaHabis`. Akun final untuk request ini; waktu pulihnya dari `retry_after_kuota`.
   - **kesehatan:** intake `akun_terbuka` atau token `AkunIstirahat`. Akun final untuk request ini; waktu pulihnya `s - now`.
   - **laju:** token `RateLimit`, `PorsiSyncHabis`, `KonkurensiPenuh`, `RetryBudgetHabis`, atau `AnggaranHabis`. Waktu pulihnya `tunggu`.
   Setelah satu putaran tanpa token, webserver tidur selama `tunggu` laju terkecil bila masih muat dalam `tunggu_token_sync` (default 200 ms, `downstream_sesi.rs` 926), lalu mengulang putaran untuk akun kelas laju. `SlotGanda` dan galat Redis menjadi 503 dengan `Retry-After` 5 detik seperti sekarang.
2. **Jawaban tanpa akun** (keputusan owner untuk dua kasus murni, dan aturan yang sama untuk kasus campuran). Kodenya ditentukan urutan tetap; `Retry-After` selalu waktu pulih tercepat di antara semua akun yang menolak, minimal 1 detik:
   1. semua akun berkelas kuota → 429 `kuota_habis`;
   2. selain itu, ada akun berkelas laju → 429 `porsi_sync_habis`, sama dengan pemetaan penolakan berbentuk rate saat ini (`downstream_sesi.rs` 945-954);
   3. selain itu, yaitu setiap akun yang tidak habis kuota sedang istirahat atau terbuka → 503 `layanan_tidak_tersedia`.
   Alasan urutan ini: kuota hanya dilaporkan bila tidak ada jalan lain hari ini; batas laju PoolRouter pulih dalam hitungan detik, jadi 429 yang biasa paling tepat; sisanya adalah ketidaktersediaan provider. Kombinasi kuota dan kesehatan menjadi 503, karena akun yang sakit adalah yang akan kembali lebih dulu dalam praktik. 503 kesehatan, seperti 503 Redis, tidak menulis baris `request` (ADR-0001 baris 341) dan tidak memakai token limiter penolakan. Kejadiannya dihitung metrik (D10). Kode baru `ApiError::unavailable_setelah(detik)`; `ApiError::unavailable()` dengan 5 detik tetap untuk Redis. Deskripsi header di `downstream-api.yaml` 185 dan 498 diubah dari "selalu 5 detik" menjadi "5 detik untuk Redis fail-closed; waktu pulih tercepat bila semua akun tidak sehat". Tidak ada kode masalah baru (R-3).
3. Dengan satu rute, langkah 1 dan 2 sama persis dengan `ambil_kuota_intake` dan `ambil_token_sync` sekarang: satu intake, token dengan loop tunggu, jawaban yang sama. Kelas kesehatan tidak pernah muncul karena skrip F0 dipakai (R-1).
4. **Sesudah panggilan:** paling banyak satu kali pindah akun (D8 butir 2).

### D7. Async

1. **Intake dan booking.** Intake mengikuti urutan pemilih tanpa anti-afinitas. Untuk downstream pool multi rute, putaran pertama memakai `kuota_intake_rute.lua`: akun pertama yang lolos dicatat di `request.antre_upstream_pool_id`, dan `antre`-nya yang naik (skrip yang sama). Bila tidak ada yang lolos tetapi ada akun yang menjawab `akun_terbuka`, putaran kedua memakai `kuota_intake.lua` (F0) pada akun-akun itu, dan yang pertama lolos menjadi booking. Request itu menunggu di antrean sampai akun pulih atau TTL lewat. Intake async tidak pernah menolak karena kesehatan, karena antrean memang menyerap gangguan provider, sama seperti downstream pool satu rute hari ini. Bila semua akun menolak karena kuota, jawabannya 429 `kuota_habis` dengan `Retry-After` terkecil. Untuk satu rute, kolom itu berisi rute itu, dan sisanya sama dengan HEAD.
2. **Dispatcher memilih akun per request.** Loop per upstream pool (F-7) diganti loop per request:
   - Kandidat: request `queued` async terbaik `(prioritas_efektif, dispatch_key)` di seluruh downstream pool yang punya rute aktif dan tidak diblokir di putaran ini. Request baru dan request yang menunggu retry diambil bersama lewat `LATERAL ... LIMIT` per downstream pool pada `request_dispatch_idx`, lalu `FOR UPDATE SKIP LOCKED LIMIT 1`, sama dengan bentuk ARC-229 (`dispatcher.rs` 228-242). `SQL_RUTE_PERTAMA` tidak dipakai lagi dan retry tidak dipaku ke akun lama.
   - Akun: dari pemilih (D5), dengan anti-afinitas untuk retry. Token diminta berurutan dengan skrip `_rute` (multi rute) atau F0 (satu rute).
   - Pemblokiran per putaran: penolakan seluas akun (`KuotaHabis`, `RateLimit`, `KonkurensiPenuh`, `PorsiSyncHabis`, `AkunIstirahat`, `SlotGanda`, `AnggaranHabis`, dan batas `batas_per_pool` tercapai) memblokir akun itu. `AnggaranHabis` tidak dihasilkan skrip mana pun yang dipakai di sini (D12); ia tetap memblokir akun, sama dengan `Berhenti` di HEAD. Downstream pool yang semua akunnya terblokir ikut terblokir. `RetryBudgetHabis` di semua akun melewati request itu saja, sama dengan arti `Lewati` sekarang (`dispatcher.rs` 134-140).
   - Token diberikan: compare-and-set `queued → dispatched` mengisi `upstream_pool_id` = akun itu (EN-04), commit, pindahkan booking (butir 3), publish ke `pr.jobs.upstream.<akun>`, lalu tidur jeda acak K-05 akun itu.
   - Prioritas antar-downstream pool tetap global, termasuk saat beberapa downstream pool berbagi satu akun (N:M F1).
3. **Pindah booking.** Bila akun dispatch berbeda dari akun yang memegang `antre` request (`COALESCE(upstream_pool_id, antre_upstream_pool_id)`), dispatcher menjalankan `ubah_antre(lama, -1)` dan `ubah_antre(baru, +1)` sesudah commit dan **sebelum publish**, supaya klaim worker selalu mengurangi counter yang benar. Kedua perintah best-effort dengan batas 250 ms, sama seperti koreksi `antre_naik` worker (`handler.rs` 691-706). Drift dibetulkan rebuild.
4. **Satu fragmen atribusi.** `sql_pool_antre()` menjadi `COALESCE(r.upstream_pool_id, r.antre_upstream_pool_id, <rute aktif pertama>)` dan tetap satu-satunya fragmen untuk rebuild, penyapu, dan metrik antrean (F-9). Bagian rute pertama hanya tersisa untuk baris F0 tanpa booking.
5. **Perbaikan F-10.** Setelah butir 1-4, akun yang menaikkan `antre` adalah akun yang tercatat, dispatcher bisa melayani request dari akun mana pun di rutenya, counter dipindah ke akun dispatch sebelum worker menguranginya, dan rebuild membaca fakta yang sama dari PostgreSQL.
6. **Tidak macet selama ada akun sehat.** Request hanya menunggu bila tidak ada akun rutenya yang bisa memberi token. Dispatcher tidur `tunggu` terkecil yang dijepit 10 ms sampai 1 s (`dispatcher.rs` 471-474), jadi probe dicoba sesaat setelah `s` lewat. Bila tidak ada yang pulih sebelum TTL, request berakhir `expired` seperti §3a.10.

### D8. Semantik retry

1. **Dilewati sebelum panggilan** (token ditolak) tidak membuat baris log, tidak memakai kuota, dan tidak menaikkan `attempt_count`. **Gagal sesudah panggilan** adalah percobaan nyata: baris log, `attempt_count + 1`, dan satu hit di kuota akun itu (kuota dihitung per hit, ADR-0001 rev 8).
2. **Sync: satu kali pindah akun, hanya setelah penolakan eksplisit.** Bila percobaan 1 di akun A gagal dengan `rate_limit_provider`, `auth_ditolak`, atau `kuota_provider_habis`, downstream pool punya akun lain, dan tenggat masih tersisa, webserver meminta token di akun berikutnya dalam urutan yang sama (tanpa A, tanpa tidur) dengan `nomor = 2`. Lalu, dalam satu transaksi, ia melengkapi log 1, menulis log 2 (`attempt_no = 2`, `upstream_pool_id = B`), dan mengubah `request` menjadi `attempt_count = 2`, `upstream_pool_id = B` dengan predikat `status = 'in_flight' AND attempt_count = 1`. Baru sesudah itu slot A dilepas. Urutan ini menjaga aturan "slot dilepas setelah log dilengkapi" (`downstream_sesi.rs` 1168, §5a.1 butir 5). Selama jeda singkat itu kedua slot hidup, tetapi milik dua percobaan berbeda (`<request_id>:1` di A, `<request_id>:2` di B), jadi I-2 tetap utuh. Bila B tidak memberi token, request diselesaikan dengan hasil percobaan 1 seperti sekarang. Tenggat total adalah timeout total upstream akun pertama, jadi ambang reconciler (timeout + 60 s) tetap berlaku. Tidak ada pindah akun sesudah `timeout`, `koneksi`, `tls`, atau 5xx: hasilnya tidak diketahui, dan latensi client akan berlipat. Jawaban sync mengikuti percobaan terakhir.
3. **Async: lewat antrean.** `status_final` mengembalikan request ke `queued` dengan backoff full jitter yang sudah ada, dan dispatcher memilih akun dengan status kesehatan dan anti-afinitas. `attempt_count` dan `batas_percobaan` menghitung setiap percobaan di akun mana pun. Batas dan parameter backoff dibaca dari akun percobaan terakhir (`handler.rs` 107, 347-351), jadi akun satu provider sebaiknya diberi nilai yang sama (ditulis di panduan).
4. **Tabel retry bersyarat.** `auth_ditolak` dan `kuota_provider_habis` dijadwalkan ulang hanya bila `ada_rute_lain`, yaitu downstream pool request punya rute aktif lain. Ini dibaca dari konfigurasi, bukan dari status kesehatan, supaya keputusan worker deterministik. Tanpa rute lain, keduanya tetap final seperti `retry.rs` 71-82 (R-1). `rate_limit_provider`, `provider_sementara`, `timeout`, dan `koneksi` sudah bisa di-retry.
5. **Retry budget.** Pindah akun adalah retry (`nomor > 1`), jadi memakai retry budget akun tujuan (F-15). Ini disengaja: akun yang rusak hanya bisa melimpahkan percobaan yang sudah gagal sebelum breaker-nya terbuka. Request baru berikutnya tidak lagi memilih akun itu, jadi mereka percobaan pertama di akun lain dan tidak terkena budget. `retry_rasio` tetap berarti batas porsi retry yang dilayani satu akun.

### D9. Idempotensi, log, dan audit

1. `Idempotency-Key` tetap per request (`request_log.sql` 87-89, 109). Pilihan akun tidak memengaruhi deduplikasi.
2. Sync pindah akun hanya setelah provider menolak secara eksplisit, jadi tidak ada efek ganda di provider. Retry async untuk hasil yang tidak diketahui sudah ada di F0; bedanya sekarang retry itu bisa berjalan di akun lain.
3. "Akun mana yang melayani tiap percobaan" sudah terjawab oleh `transaction_log.upstream_pool_id` per percobaan, yang tidak bisa diubah (F-16). `kode_transaksi` tetap satu per panggilan (K-25). `request.upstream_pool_id` = akun dispatch atau percobaan terakhir. `request.antre_upstream_pool_id` = booking intake.
4. History tidak mendapat nilai `alasan` baru. Requeue async tetap mencatat `error_class` (`handler.rs` 579). Pemindahan karena K-20 memakai `alasan = 'pool_nonaktif'` dengan `objek_pemicu_id` = akun itu (D14).
5. Perubahan rute dan strategi diaudit sebagai entitas `downstream_pool`, dengan `nilai_lama` dan `nilai_baru` memuat `strategi_rute` dan `rute[]`. Override diaudit sebagai `upstream_pool_secret` (D2 butir 8). Penonaktifan akun mencatat `jumlah_dipindah` (D14).

### D10. Metrik dan dasbor

1. Metrik per `upstream_pool_id` yang ada tetap berlaku, karena satu akun adalah satu upstream pool (F-18).
2. Baru:
   - `poolrouter_akun_keadaan{upstream_pool_id, keadaan}`: gauge 0/1, diisi job `metrik_platform` controller dari `pr:sehat:*` setiap siklus 10 s, digabung dengan `poolrouter_controller_leader == 1` seperti gauge job lain.
   - `poolrouter_akun_transisi_total{upstream_pool_id, ke, sebab}`: counter dari webserver dan worker saat `sehat_catat.lua` melaporkan transisi. `sebab` ∈ `rate_limit`, `kuota_provider`, `auth`, `gagal_beruntun`, `probe_gagal`, `probe_berhasil`.
   - `poolrouter_rute_pilih_total{downstream_pool_id, upstream_pool_id, peran}`: counter saat token diberikan di jalur multi rute. `peran` ∈ `utama` (akun pertama dalam urutan), `limpahan`, `probe`.
   - `poolrouter_rute_akun_tersedia{downstream_pool_id}`: gauge job, jumlah rute aktif yang akunnya bisa menerima request sekarang. **Aturan ketersediaan (diubah di implementasi, mengikuti gerbang token D4 butir 2):** `tertutup` dan `setengah_terbuka` dihitung; `istirahat` dan `terbuka` dihitung setelah `sampai` lewat (istirahat selesai, atau request berikutnya menjadi probe). Keadaan tersimpan tidak dibersihkan oleh waktu, hanya oleh lalu lintas atau TTL kunci, jadi tanpa aturan ini downstream pool yang sepi terbaca 0 sampai satu jam sesudah pulih. Rute aktif berarti `r.aktif AND u.aktif` dan downstream pool aktif. Gauge hanya terbit untuk downstream pool dengan dua rute aktif atau lebih, karena jalur satu rute memakai skrip F0 yang tidak membaca kesehatan (D4 butir 5); untuk pool lain, atau bila ada akun yang tidak terbaca dari Redis, nilainya `NaN`, dan `NaN` tidak lolos `== 0`.
   - `poolrouter_akun_keadaan` dan `keadaan` di panel dasbor menampilkan **keadaan tersimpan** apa adanya (kunci hilang = `tertutup`), bukan keadaan efektif menurut gerbang: akun `istirahat` yang masa istirahatnya sudah lewat tetap tampil `istirahat` sampai lalu lintas atau TTL mengubahnya, sementara `poolrouter_rute_akun_tersedia` sudah menghitungnya tersedia.
   - `poolrouter_sync_tanpa_akun_total{downstream_pool_id, kode}`: counter webserver untuk keputusan routing D6 butir 2, dengan `kode` memakai nama kode kawat downstream (`quota_exhausted`, `sync_share_exhausted`, `service_unavailable`), karena 503 kesehatan tidak punya baris `request`. Counter ini menghitung keputusan routing, bukan respons yang diterima client: bila limiter penolakan ikut menjawab `too_many_rejections` untuk 429 yang sama, client melihat kode itu sementara counter tetap mencatat keputusan routing-nya.
3. Alert `PoolRouterSemuaAkunTerbuka`: `poolrouter_rute_akun_tersedia == 0` selama 5 menit. Karena gauge kembali tersedia begitu masa istirahat atau jeda buka lewat, alert hanya menyala bila semua akun tetap di luar rotasi selama 5 menit tanpa putus: untuk 5xx dan timeout jeda buka tumbuh berlipat (30 detik, 60, 120, 240, ...), jadi penundaan nyala biasanya sekitar 10 sampai 15 menit sejak gangguan mulai; untuk 401/403 (jeda buka dasar 300 detik) lebih singkat.
4. Dasbor admin mendapat panel status akun dan porsi pemilihan rute, dengan nama dari `upstream_pool.nama` (D11). Katalog metrik di `backend/openapi/DESIGN.md` diperbarui.

### D11. Admin API dan konsol

1. `DownstreamPoolConfig` ditambah `strategi_rute` (opsional, bawaan `urutan`) dan `rute[]` (opsional, 1 sampai 10 entri: `upstream_pool_id`, `prioritas_rute`, `bobot`, `aktif`, dan `alokasi_jenis`, `alokasi_nilai`, `sifat`, `boleh_pinjam` per rute). `upstream_pool_ids` beserta field alokasi datar tetap diterima sebagai bentuk lama (tepat satu id). Mengirim keduanya → 422 `tidak_diizinkan`. `upstream_pool_ids` menjadi opsional di skema; perubahan request ini aditif menurut oasdiff.
2. Validasi 422: id unik, upstream pool ada, satu provider untuk dua rute atau lebih (`provider_berbeda`, D1 butir 6), rentang `prioritas_rute` dan `bobot`, minimal satu rute aktif, alokasi per rute sesuai `chk_alokasi_*`, dan Σ alokasi per upstream pool (U-64, tidak berubah). Alokasi pada downstream pool dengan dua rute atau lebih ditolak `alokasi_multi_rute_belum_didukung` (D12).
3. Respons `DownstreamPool` ditambah `strategi_rute` dan `rute[]`. `upstream_pool_ids` tetap ada, diturunkan dari semua rute. Field alokasi datar diisi dari rute itu bila tepat satu rute. Dengan dua rute atau lebih, `alokasi_jenis`, `alokasi_nilai`, dan `sifat` bernilai null dan `boleh_pinjam` bernilai true. Ini sama dengan rute tanpa alokasi (`chk_alokasi_tanpa_alokasi_boleh_pinjam`), satu-satunya bentuk yang boleh untuk multi rute (D12). Nilai per rute ada di `rute[]`. `DOWNSTREAM_WAJIB` (`pool.rs` 109) tidak lagi memuat `upstream_pool_ids`.
4. `UpstreamPoolConfig` dan `UpstreamPool` ditambah `nama` (1-200 karakter, unik). Saat create, bila kosong, bawaannya tetap `upstream-{id}`. Saat update, bila tidak dikirim, nilai lama dipertahankan (pengecualian terhadap aturan PUT penggantian penuh, karena bawaan akan menimpa nama).
5. Operasi baru: `listUpstreamPoolSecrets` (nama yang ditimpa, versi, waktu ubah, dan nama yang dirujuk template provider aktif; tanpa nilai), `putUpstreamPoolSecret`, `deleteUpstreamPoolSecret` (platform admin), dan `getUpstreamPoolKesehatan` (platform admin dan operator; membaca Redis). `putUpstreamPoolSecret` dan `deleteUpstreamPoolSecret` masuk daftar step-up ADR-0011 butir 6. Perubahan rute lewat `updateDownstreamPool` tidak menentukan ke mana secret dikirim, jadi tidak ditambahkan. Respons `pratinjauNonaktifkanUpstreamPool` dan `nonaktifkanUpstreamPool` ditambah `jumlah_dipindah` (D14).
6. Konsol: form downstream pool mendapat pilihan strategi dan tabel rute (tambah atau hapus akun, prioritas atau bobot sesuai strategi, sakelar aktif, alokasi hanya untuk satu rute). Form upstream pool mendapat `nama` dan tab "Secret akun" (daftar nama yang dirujuk template, ganti atau hapus override, nilai tidak pernah tampil). Daftar upstream pool mendapat lencana status kesehatan. Dialog nonaktifkan upstream pool menampilkan tiga angka: dibatalkan, digagalkan, dan dipindah ke akun lain.
7. Panduan: `docs/panduan-konsol/pool.md` (perbaiki baris 6 dan 60 dari F-3; strategi; beda sakelar rute dengan nonaktifkan K-20; angka dipindah), `docs/panduan-konsol/provider-dan-secret.md` (override; kunci di query URL), dan `docs/panduan-konsol/pemantauan.md` (panel status akun).

### D12. Alokasi F1 pada multi rute: ditunda (keputusan owner)

1. Model tidak berubah: anggaran tetap per (downstream pool, upstream pool), satu baris rute.
2. Runtime belum menegakkannya di HEAD (F-11), dan owner memutuskan penegakan untuk multi rute **tidak** dikerjakan sekarang.
3. Admin API menolak alokasi pada downstream pool dengan dua rute atau lebih (422 `alokasi_multi_rute_belum_didukung`, D11 butir 2), dan konsol menonaktifkan input alokasi saat ada dua rute atau lebih. Tidak ada konfigurasi baru yang tampak menjamin anggaran padahal tidak ditegakkan. Downstream pool satu rute tetap seperti HEAD.
4. **Backlog.** Saat penegakan disambung: tahap anggaran dirakit ke `kuota_ambil_token_rute.lua` (`alokasi_anggaran.lua`), pemilih memperlakukan `anggaran_habis` sebagai "coba kandidat berikutnya" (ADR-0006 baris 118), dispatcher hanya memblokir pasangan (downstream pool, akun) (baris 113), worker memakai `tambah_attempts_alokasi`, dan guard 422 dicabut.

### D13. Kompatibilitas mundur dan urutan rilis

1. Semua perubahan skema aditif, dengan rollback. Downstream pool yang ada memenuhi R-1, dan suite uji yang ada harus tetap lulus tanpa diubah, kecuali uji K-20 yang memang berubah karena D14 dan uji `Retry-After` 503 yang tetap berlaku untuk Redis.
2. Konfigurasi multi rute hanya boleh ada setelah controller, worker, dan webserver baru berjalan. Controller lama masih menguras rute pertama saja (F-10). Urutan rilis: Job migrasi, lalu controller dan worker, lalu webserver (admin API). Di Kubernetes, platform produksi (ADR-0001 baris 10), komponen bergulir sendiri-sendiri, jadi urutan ini harus dinyatakan di manifest rilis. Di kode, admin API baru membuka `rute[]` lebih dari satu sesudah semua perubahan runtime masuk (urutan tugas di rencana).

### D14. Menonaktifkan satu akun (K-20) memindahkan request (keputusan owner)

1. **Aturan.** Saat upstream pool A dinonaktifkan lewat K-20, setiap request `queued` atau `dispatched` dengan `upstream_pool_id = A` diperiksa terhadap downstream pool-nya. Bila downstream pool itu masih punya rute aktif lain (`r.aktif AND u.aktif AND u.upstream_pool_id <> A`), request **tidak ditutup**:
   - `dispatched` dikembalikan ke `queued` di transaksi aksi massal yang sama, dengan baris history (`status_dari = 'dispatched'`, `status_ke = 'queued'`, `alasan = 'pool_nonaktif'`, `objek_pemicu_id = A`, aktor = admin);
   - `queued` dibiarkan; dispatcher tidak memilih A lagi (D7 butir 2) dan memindahkan booking ke akun dispatch berikutnya (D7 butir 3);
   - keduanya dihitung sebagai `jumlah_dipindah`.
   Bila tidak ada rute aktif lain, perilaku sekarang berlaku apa adanya: `cancelled` bila `attempt_count = 0`, `failed`/`objek_nonaktif` bila sudah dicoba (F-17), dan request baru yang belum di-dispatch tetap mengikuti §3a.10.
2. **Arti "akun sehat lain" adalah "rute aktif lain".** Keputusan diambil di satu transaksi PostgreSQL dan harus sama dengan angka pratinjau (EN-08), sedangkan status kesehatan ada di Redis dan berubah tiap detik. Karena itu yang dihitung adalah rute aktif, bukan breaker. Request yang dipindah ke akun yang breaker-nya terbuka tidak hilang; ia menunggu probe atau akun lain (D7 butir 6), dan tidak pernah ditutup K-20 selama ada rute aktif lain.
3. **Gerbang.** Fungsi baru `fn_upstream_bisa_pindah(request_id)` bernilai true bila upstream pool `r.upstream_pool_id` nonaktif dan downstream pool request itu punya rute aktif lain. `fn_entitas_nonaktif_pertama` langkah 5 (upstream pool, `functions.sql` 62-64) hanya berlaku bila fungsi itu false. Penyapu (`penyapu.rs` 146-175) dan gerbang worker otomatis mengikutinya. CAS worker `dispatched → in_flight` (`handler.rs` 128-132) mendapat predikat tambahan "upstream pool `r.upstream_pool_id` aktif", supaya akun yang dinonaktifkan tidak pernah dipanggil. Bila CAS gagal dan `fn_upstream_bisa_pindah` true, worker mengembalikan request ke `queued` (aktor `worker`, `alasan = 'pool_nonaktif'`, `objek_pemicu_id = A`), menaikkan `antre` A lagi (klaim sudah menguranginya), lalu melepas slot. Ini menutup balapan antara klaim worker dan aksi massal. CAS worker juga terikat ke akun yang dibaca pesannya (`upstream_pool_id` = akun langkah 1): sesudah K-20 mengembalikan request ke `queued`, dispatcher boleh mengirimnya ke B dengan `attempt_count` yang sama, dan worker yang masih memegang pesan A harus kalah di CAS, bukan mengklaim slot A lalu memanggil akun yang dinonaktifkan dengan secret-nya. Bila CAS kalah karena aksi massal sudah memindahkan request (status `queued`, percobaan dan akun sama, baris history terbaru `dispatched → queued` dengan `pool_nonaktif` oleh admin), worker menaikkan `antre` A (klaimnya sudah menguranginya untuk request yang masih menunggu di A) dan melepas slot, lalu menjawab `KalahCas`.
4. **Pratinjau dan audit.** `fn_pratinjau_nonaktif` (`functions.sql` 286-300) dibuat ulang dengan kolom ketiga `akan_dipindah` (0 untuk entitas selain upstream pool). `fn_nonaktifkan_entitas` mengembalikan `jumlah_dipindah`, dan `audit_konfigurasi` mendapat kolom `jumlah_dipindah integer NULL` (CHECK: hanya terisi untuk `entitas_jenis = 'upstream_pool'`). Peringatan "upstream pool aktif terakhir" (`webserver/src/admin/k20_entitas.rs` 175-201) tetap ada untuk downstream pool yang tidak punya rute aktif lain.
5. **Kuota dan antrean.** Pemindahan tidak membuat percobaan baru dan tidak mengembalikan kuota (§3a.9 tetap). Request yang dipindah tetap diatribusikan ke A lewat `COALESCE(upstream_pool_id, ...)` sampai di-dispatch ke akun lain. Aksi massal tidak menyentuh Redis: request `dispatched` yang dikembalikan ke `queued` tetap dihitung di `antre` A, dan klaim worker yang kalah (butir 3) mengembalikan pengurangan yang sudah terjadi. Dispatcher memindahkan booking ke akun dispatch seperti biasa (D7 butir 3). Rebuild hanya membangun pool aktif (F-9), jadi counter A tidak berpengaruh selama A nonaktif. Bila A diaktifkan lagi sebelum request itu dikirim, atribusi dan counter A tetap cocok.
6. In-flight tidak berubah: percobaan yang sedang berjalan di A diselesaikan seperti sekarang. Bila hasilnya retry, request kembali `queued` dan berlaku butir 1.
7. Ini mengubah ADR-0001 §3a untuk upstream pool (aksi massal, gerbang §3a.4, pratinjau §3a.7) dan butir EN data contract yang memuatnya; pemilik data contract perlu memuat delta ini. Sakelar rute (D1 butir 4) tetap ada untuk mengeluarkan akun dari rotasi satu downstream pool tanpa K-20.

## 5. Alternatif

| Opsi | Kelebihan | Kekurangan | Keputusan |
|---|---|---|---|
| A. Akun ditetapkan saat intake (`upstream_pool_id` diisi di intake) | Dispatcher sederhana | Melanggar EN-04 dan §3a.10: K-20 pada akun akan membatalkan antrean yang belum dikirim; request yang sudah dibooking tidak bisa pindah saat akunnya rusak | Ditolak |
| B. Pertahankan loop per upstream pool, dengan predikat "akun ini pilihan sekarang untuk downstream pool itu" | Perubahan `sql_calon` kecil | Bobot dan limpahan butuh keadaan per request yang tidak bisa dinyatakan di SQL; fallback tertunda sampai satu putaran; `Berhenti` per pool memutus limpahan | Ditolak |
| C. `antre` hanya per downstream pool | Tanpa kolom booking | Merusak model N:M F1 (satu akun melayani beberapa downstream pool) dan cek intake per akun `terpakai + antre < Q` | Ditolak |
| D. Status kesehatan di PostgreSQL | Tahan lama, mudah diaudit | Satu tulis per panggilan di jalur panas; tidak atomik dengan token; probe tunggal butuh kunci baris lintas webserver dan controller | Ditolak |
| E. Cek kesehatan dibaca terpisah sebelum token | Skrip token tidak berubah | Probe tidak atomik: banyak pemanggil melihat half-open bersamaan (thundering herd); satu round trip tambahan | Ditolak |
| F. Strategi "sisa kuota terbanyak" | Kuota terbagi rata | Tidak diminta owner; harus membaca semua akun per request | Ditunda |
| G. Sync pindah akun untuk semua kelas galat | Peluang sukses terbesar | Panggilan ganda pada hasil yang tidak diketahui; latensi melewati timeout | Ditolak |
| H. Satu provider per akun | Tanpa model baru | Template diduplikasi per akun; endpoint terikat satu provider; bertentangan dengan "provider yang sama" (ADR-0007 F3-6) | Ditolak |
| J. Semua akun tidak sehat dijawab 429 `porsi_sync_habis` | Tanpa perubahan kontrak | Menyiratkan batas porsi sync, padahal provider yang tidak tersedia | Ditolak owner (D6 butir 2) |
| K. K-20 pada akun tetap menutup request percobaan terakhirnya | Kontrak K-20 tidak berubah | Menggagalkan request yang bisa dilayani akun lain | Ditolak owner (D14) |
| L. K-20 memakai status kesehatan Redis untuk memutuskan pindah atau tutup | Mengikuti kata "sehat" secara harfiah | Tidak atomik dengan transaksi aksi massal; angka pratinjau tidak bisa dijamin sama | Ditolak (D14 butir 2) |
| M. Template header untuk kunci | Mendukung API yang mewajibkan header | Tidak dibutuhkan target pertama | Di luar lingkup (owner) |
| **I. Pemilih bersama per request, kesehatan di EVAL token, kolom booking** | Atomik untuk sync dan async; I-2 utuh; satu rute = jalur F0; inkonsistensi F-10 tertutup | Dispatcher ditulis ulang; satu kolom `request` baru; dua skrip Lua baru | **Dipilih** |

## 6. Konsekuensi

- **Lebih mudah:** menambah kapasitas cukup dengan menambah akun di bawah provider yang sama; akun yang kena 429 atau dicabut kuncinya keluar dari rotasi tanpa campur tangan; menonaktifkan satu akun tidak menggagalkan request selama akun lain aktif; setiap percobaan tetap bisa dilacak ke akunnya.
- **Lebih sulit atau perlu dikerjakan:** migrasi F2 (termasuk fungsi K-20 yang dibuat ulang), dua skrip Lua dan satu skrip pencatat, dispatcher per request, operasi admin baru, form konsol, dan katalog metrik. Delta data contract: `request.antre_upstream_pool_id`, `audit_konfigurasi.jumlah_dipindah`, dan aturan pindah K-20 (pemilik data contract). Delta kontrak downstream: deskripsi `Retry-After` pada 503. Uji regresi untuk satu rute wajib di setiap tugas yang menyentuh jalur panas.
- **Dokumen yang ikut berubah:** `backend/openapi/DESIGN.md` (katalog metrik, operasi baru), `backend/openapi/downstream-api.yaml` (deskripsi 503), panduan konsol (D11 butir 7), ADR-0006 §4 (catatan bahwa "strategi multi rute" diputuskan di sini), ADR-0001 §3a (catatan rujukan ke D14), dan komentar CW4 di `sumber_pg.rs`.
- **Pengguna yang sudah ada:** tidak ada perubahan perilaku untuk downstream pool satu rute. Upstream pool yang ada tetap bernama `upstream-{id}` sampai diganti admin. Client sync bisa menerima 503 dengan `Retry-After` selain 5 detik.
- **Biaya infrastruktur:** tidak ada komponen baru. Redis mendapat paling banyak satu hash kecil per akun.

## 7. Risiko sisa yang diterima

- Status kesehatan hilang saat Redis failover. Setiap akun yang rusak menerima satu panggilan buruk lagi sebelum terbuka kembali.
- Bobot hanya mendekati target saat ada limpahan.
- Pada `round_robin` dan `berbobot`, intake dan dispatcher mengundi akun secara terpisah, jadi pindah booking (D7 butir 3) adalah kasus biasa, bukan pengecualian. Biayanya dua perintah Redis per dispatch. Drift antara dua perintah itu dibetulkan rebuild, sama seperti koreksi `antre` yang sudah ada.
- Satu jendela `antre` di sekitar K-20 tetap ada: bila dispatcher sudah mengirim ulang request yang dipindah ke akun B sebelum worker yang memegang pesan A sampai di CAS-nya, klaim worker itu dan koreksi booking dispatcher sama-sama mengurangi `antre` A (nilainya tidak pernah di bawah 0), sehingga A terhitung kurang satu sampai rebuild berikutnya; pesan ganda yang sama-sama kalah bisa menaikkan lebih dari satu kali. Rebuild memperbaikinya dan tidak ada request yang salah dikirim atau dipanggil ke akun nonaktif.
- Akun yang juga menjadi satu-satunya rute downstream pool lain tetap dipakai downstream pool itu walaupun breaker-nya terbuka (konsekuensi R-1).
- Saat provider padam, semua akun terbuka. Request async diterima dan menunggu sampai probe pulih atau TTL lewat; sync menjawab 503 dengan waktu pulih tercepat. Hasilnya sama dengan sekarang, tetapi tanpa percobaan yang terbuang.
- 503 kesehatan tidak punya baris `request`, sama dengan 503 Redis; jejaknya hanya metrik dan log.
- 503 kesehatan tidak dibatasi limiter penolakan. Saat provider padam, setiap request sync dapat menghabiskan sampai 2N perintah EVAL (intake dan token per akun, N akun) tanpa baris `request` dan tanpa token limiter; jumlahnya dibatasi laju request client dan tunggu token sync, bukan oleh limiter.
- Request yang dipindah K-20 ke akun yang breaker-nya terbuka menunggu, dan bisa berakhir `expired` bila tidak ada akun yang pulih sebelum TTL.
- Rilis campuran versi dengan konfigurasi multi rute membuka kembali F-10 (D13 butir 2).
- Risiko suspensi akun dan ToS provider tidak dinilai, sesuai keputusan owner.

## 8. Rencana

Tugas, antarmuka, uji gagal pertama, dan pemeriksaannya ada di `docs/superpowers/plans/2026-11-20-rute-multi-akun.md`.

## 9. Jawaban owner (2026-11-20)

| Pertanyaan rev 1 | Jawaban | Dimuat di |
|---|---|---|
| Teks ADR-0005 dan nomor 0014 | Salinan ADR-0005 tidak tersedia; nomor 0014 dipakai | Metadata, §10 |
| Kunci di header | Bukan prasyarat; target pertama (Google Maps `key=`, Mapbox `access_token=`) membawa kunci di query URL; template header di luar lingkup | D2 butir 10 |
| Penegakan alokasi F1 untuk multi rute | Tidak sekarang; multi rute dengan alokasi ditolak 422; jadi catatan backlog | D12 |
| Jawaban sync saat semua akun tidak tersedia | Semua tidak sehat: 503 `layanan_tidak_tersedia` dengan `Retry-After` waktu pulih tercepat; semua habis kuota: 429 `kuota_habis`; campuran diputuskan konsisten | D6 butir 2 |
| K-20 pada satu akun | Request percobaan terakhirnya pindah ke akun lain selama masih ada akun aktif lain; perilaku lama hanya bila tidak ada | D14 |
| Nilai bawaan kesehatan dan batas 10 rute | Tetap sebagai asumsi | D1 butir 5, D3 butir 4 |
| Kecocokan provider | Hanya untuk downstream pool dengan dua rute atau lebih | D1 butir 6 |

**Interpretasi yang perlu dikoreksi owner bila salah:** "akun sehat lain" di jawaban K-20 dibaca sebagai "rute aktif lain" (D14 butir 2), karena keputusan K-20 harus atomik di PostgreSQL dan sama dengan angka pratinjau.

## 10. Jejak ADR-0005

ADR-0005 (ADR delta F2, SHAA-298, rev 2 errata SHAA-301) tidak ada di `docs/adr/`, dan `git log --all -- 'docs/adr/0005*'` tidak menemukan apa pun. Owner mengonfirmasi (2026-11-20) bahwa salinannya tidak tersedia, jadi teksnya tetap hilang. Isinya hanya terlihat lewat rujukan di ADR lain:

| Bagian ADR-0005 | Isi yang tersirat | Dirujuk di |
|---|---|---|
| §1 | Skrip Lua kuota menerima kunci sebagai argumen | ADR-0007 baris 27 |
| §2, I-1 sampai I-5 | Invarian; I-2 = M-02 dijamin di pemberian token per pool; I-4 = body log dibuat secara konstruksi (D2) | ADR-0007 baris 32, 39; ADR-0006 baris 118 |
| D1 | Pemilih rute: load balance dan fallback antar-upstream pool | ADR-0007 baris 23, 239; ADR-0006 baris 93 |
| D1 butir 7 | Intake sebagai penjaga lunak per pool, tidak atomik lintas pool | ADR-0007 baris 69 |
| D1 butir 8 | Kunci `antre:dp:{downstream_pool_id}` | ADR-0006 baris 112 |
| D1 butir 11, §7 | Urutan "filter alokasi F1 → pemilih rute F2 → token F0", dikoreksi ADR-0006 menjadi tahap di dalam skrip token | ADR-0006 baris 118 |
| D2 | Isolasi adapter: plugin tidak membuka koneksi atau memegang kredensial | ADR-0007 baris 171 |
| §8 | Nama skrip dan blok bersama `bersama.lua`; ada skrip F2 `kuota_intake_rute.lua` | ADR-0006 baris 17; ADR-0007 baris 69 |
| rev 2 | Rute lintas provider di luar lingkup | ADR-0007 baris 258 |

Yang tidak bisa ditemukan: teks D1 (algoritma pemilih, strategi, penanganan galat provider, retry lintas rute), §7, §9, dan apakah ADR-0005 sudah memutuskan sesuatu tentang status kesehatan atau secret per upstream pool. ADR ini memutuskan hal-hal itu sendiri dan konsisten dengan jejak di atas, dan menjadi acuan implementasi di repo. Ada juga tabrakan nomor: ADR-0005 dipakai pula oleh draf hosting PostgreSQL PoC SHAA-211 (ADR-0007 baris 230).

## Catatan implementasi

Konsol (tugas 17): form downstream pool selalu mengirim `rute[]` dan `strategi_rute`, tidak pernah `upstream_pool_ids`; input alokasi hanya untuk satu rute dan hilang dari body pada dua rute atau lebih. Daftar dan form upstream pool memakai `nama` akun, membaca kesehatan lewat `getUpstreamPoolKesehatan` per baris (gagal dibaca hanya menandai baris itu), dan tab "Secret akun" memakai step-up MFA ADR-0011. Dasbor menampilkan `keadaan` dan `rute_dipilih`. Panduan: `docs/panduan-konsol/pool.md` dan `provider-dan-secret.md`; metrik dan alert: `docs/runbook/pemantauan.md`.

## Riwayat revisi

| Rev | Tanggal | Perubahan |
|---|---|---|
| 1 | 2026-11-20 | Versi pertama, diusulkan. Keputusan arah owner 2026-11-20; rincian D1-D13 dari pembacaan kode HEAD `c667c57`. |
| 2 | 2026-11-20 | Diterima owner. Jawaban owner dimuat: 503 untuk semua akun tidak sehat dan aturan campuran (D6), alokasi multi rute ditunda ke backlog (D12), K-20 memindahkan request (D14 baru), kunci di query URL tanpa template header (D2 butir 10), kecocokan provider hanya untuk dua rute atau lebih (D1 butir 6). Intake async tidak menolak karena kesehatan (D7 butir 1). Sitasi diperbarui ke HEAD `2e76358`. |
| 3 | 2026-11-21 | Tindak lanjut tinjauan tugas 15-16: aturan ketersediaan gauge `poolrouter_rute_akun_tersedia` mengikuti gerbang token (istirahat dan buka yang sudah lewat dihitung tersedia), gauge hanya untuk dua rute aktif atau lebih, `poolrouter_akun_keadaan` dan `keadaan` dasbor menampilkan keadaan tersimpan, dan catatan penundaan nyala alert (D10). |
