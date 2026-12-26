# Kode masalah PoolRouter

Dokumen ini adalah daftar rujukan untuk field `code` pada body
`application/problem+json`. Setiap judul (`# <nilai>`) berpasangan 1:1 dengan
satu nilai `code`. Semua nilai berbahasa Inggris (snake_case) di kedua API.

Bentuk body sama di API downstream dan API admin (keputusan owner 2026-11-20;
tanpa dukungan nama lama):

- `status`, `title` (reason phrase HTTP dari `status`), `code`, dan `detail`
  (satu kalimat Inggris tanpa nilai input). Tidak ada anggota `type`; tiadanya
  berarti `about:blank` (RFC 9457 section 4.2.1).
- Anggota ekstensi bila relevan: `request_id`, `errors`, `current_status`,
  `object_kind` dan `withheld_name_count` (API downstream; di API admin namanya
  tetap `jenis_objek` dan `jumlah_nama_tidak_cocok`); token endpoint menambah
  `error` (RFC 6749).
- Tiap item `errors[]` berbentuk `loc` (lokasi sebagai array, mis.
  `["input", "NIK"]`), `type` (jenis galat), `msg` (kalimat Inggris), dan
  opsional `ctx` (nilai konfigurasi yang aman: `min_length`, `max_length`,
  `expected`, `format`, `limit`). Bentuknya mengikuti galat Pydantic v2 tanpa
  `input`: nilai yang dikirim tidak pernah dikembalikan, juga bukan pola regex.

Berkas ini hanya daftar rujukan arti tiap `code`. Judul baru hanya boleh
ditambahkan bersama nilai `code` yang baru.

Dokumen ini dipakai dua API: API downstream (diserahkan ke BGN) dan API admin
(internal). Kode yang hanya berlaku di API admin ditandai "Admin saja".

Contoh di dokumen ini tidak memuat nilai input, NIK, atau secret.

# unauthenticated

401. Kredensial tidak valid, kedaluwarsa, atau tidak dikirim. Penyebab tidak
dibedakan di body; rincian alasan hanya ada di metrik internal. Downstream:
`WWW-Authenticate: Bearer`. Tidak ada baris request dan tidak memotong kuota.

# token_rate_limited

429 khusus `POST /v1/oauth/token`. Limiter GCRA per `client_id` (60/menit,
burst 10) atau per IP (120/menit) habis. Selalu dengan `Retry-After`; tanpa
field `error` RFC 6749.

# validation_error

400 (body bukan JSON yang sah / `unsupported_grant_type` pada token) atau 422
(elemen tidak memenuhi aturan). 422 memuat `errors[]` per elemen dan `detail`
yang menyebut jumlahnya. Nama elemen yang bentuknya tidak wajar (bukan
`^[A-Za-z0-9_]{1,64}$`) tidak dikembalikan; jumlahnya dilaporkan di
`withheld_name_count` (integer, minimal 1; `jumlah_nama_tidak_cocok` di API admin)
dan anggota itu tidak muncul saat nilainya nol. Nama seperti `TRESHOLD` bukan elemen kontrak, sehingga ditolak
sebagai `extra_forbidden`, bukan sebagai nilai di bawah minimum.

Jenis galat (`errors[].type`) untuk elemen `input`:

- `missing`: elemen yang diwajibkan provider hilang, `null`, atau kosong.
- `extra_forbidden`: bukan elemen kontrak endpoint.
- `string_type`, `float_type`, `int_type`, `bool_type`: tipe JSON salah.
- Untuk nilai yang terisi: `string_pattern_mismatch` (tidak cocok dengan pola
  regex; pola tidak ditampilkan), `date_format` (`ctx.format` memuat tata
  letak tanggal), `enum` (`ctx.expected` memuat nilai yang diizinkan),
  `string_too_short` (`ctx.min_length`), `string_too_long` (`ctx.max_length`),
  dan `value_error` untuk penolakan lain.

Elemen opsional yang hilang, `null`, atau kosong diterima dan aturannya tidak
diperiksa. `msg` adalah teks bawaan, atau teks yang diatur administrator pada
aturan parameter (`message`) untuk pelanggaran aturan itu; yang diatur
administrator menggantikan teks bawaan dan tidak dipakai untuk `missing`,
tipe JSON, dan `extra_forbidden`. Pemeriksaan ini terjadi sebelum kuota, untuk
sync dan async.

# invalid_metadata

422. Kunci atau nilai `metadata` tidak ada di kontrak endpoint
(`metadata_fields` versi terkini). `errors[]` menunjuk field metadata; nilai
tidak dikembalikan.

# idempotency_key_unsupported

400. Header `Idempotency-Key` dikirim ke path sinkron (`/sync`). Header hanya
berlaku pada path asinkron.

# idempotency_key_conflict

422. Kunci `Idempotency-Key` yang sama dikirim ulang dengan sidik idempoten
yang berbeda. Request pertama tetap berjalan; klien harus memakai kunci baru
atau mengulang persis.

# quota_exhausted

429. Kuota periode upstream pool (`bergulir_24j` atau `kalender` setelah
margin) sudah terpakai. Selalu dengan `Retry-After`: sisa waktu sampai ember
tertua keluar dari jendela (`bergulir_24j`) atau sampai `reset_kuota`
berikutnya (`kalender`), dalam detik bulat minimal 1.

# sync_share_exhausted

429. Porsi sync atau rate limit jam berjalan upstream pool habis. Satu kode
untuk keduanya. Selalu dengan `Retry-After` menuju token limiter berikutnya.

# too_many_rejections

429. Limiter penolakan client aktif (GCRA; burst dan isi ulang per detik dari
konfigurasi client). Body hanya `status`, `title`, `code`, dan `detail`.
Selalu dengan `Retry-After`.

# object_inactive

403 atau 503, hanya untuk request baru saat submit. 403 =
downstream endpoint nonaktif (`object_kind: endpoint`). 503 = downstream pool,
upstream pool, atau provider di rute itu nonaktif (`object_kind`:
`downstream_pool`, `upstream_pool`, atau `provider`); request ditolak dan tidak
masuk antrean. Tanpa `Retry-After`.

Request yang sudah diterima tidak pernah dijawab 503; status akhirnya terlihat
lewat polling atau webhook (`cancelled` + `cancel_reason`, atau `failed` +
`failure_reason` `object_inactive`).

# cannot_cancel

409. `POST /v1/requests/{queue_id}/cancel` pada request berstatus `processing`
atau sudah terminal (`done`, `failed`, `expired`, `cancelled`). Body memuat
`current_status` (status API saat ini).

# service_unavailable

503. Komponen tidak siap (Redis fail-closed atau ketergantungan lain). Selalu
dengan `Retry-After: 5`.

Admin saja: `getDashboard` menjawab kode ini bila Prometheus tidak
dikonfigurasi, tidak terjangkau, atau lebih lambat dari 2 detik, dan tidak pernah
mengganti angka dengan nol. `listAlertThresholds` dan `updateAlertThreshold`
menjawabnya bila database gagal dibaca atau ditulis.

# retries_exhausted

502. Jendela retry habis; saat ini hanya ada satu percobaan efektif, jadi jendela
ini langsung berakhir. Body memuat `request_id`; tanpa `Retry-After`.

# provider_error

502. Kelas kegagalan provider tidak diulang (auth, kuota provider, kode tidak
dipetakan, respons tidak valid, TLS). Body memuat `request_id`; tanpa
`Retry-After`.

Bila provider menjawab HTTP 2xx dengan `RESPONSE_CODE` yang dipetakan ke
`provider_ditolak` di `respons_skema.kode_respons` (mis. Dukcapil `"08"`), body
juga memuat `provider_code` (kode mentah provider) dan, bila aman dikirim,
`provider_message` (teks `RESPONSE_DESC` yang sudah dipangkas dan dibuang bila
memuat deret angka yang mungkin NIK). Keduanya hanya muncul pada `provider_error`.

# sync_timeout

504. Panggilan sinkron tidak selesai dalam batas waktu (jeda maksimum + batas
waktu per percobaan). Body memuat `request_id`.

# not_found

404. Objek tidak dikenal. Pada endpoint downstream, resource milik client lain
dan yang tidak ada tidak dibedakan; penolakan tercatat di log akses.

# invalid_credentials

401 pada `POST /admin/v1/auth/login`. Admin saja. Username atau password salah;
keduanya tidak dibedakan.

# login_rate_limited

429 pada login, langkah kode, dan panggilan MFA mandiri. Admin saja. Satu bucket
per username, 5 pemeriksaan per 15 menit; satu slot dicadangkan sebelum password
atau kode diperiksa, sehingga 429 bisa datang sebelum verifikasi apa pun. Login
sendiri memakai satu slot. Hanya keberhasilan penuh (sesi terbit, kode diterima,
panggilan mandiri selesai) yang mengosongkan bucket; password benar yang masih
menunggu kode tidak. Selalu dengan `Retry-After`.

# invalid_origin

403 pada operasi tulis admin. Header `Origin` tidak ada atau bukan origin yang
disetujui.

# forbidden

403. Admin saja. Peran pengguna tidak termasuk kolom `Peran` operasi. Penolakan
tercatat di `audit_akses`.

# reauthentication_failed

403. Admin saja. Password atau kode (TOTP atau kode pemulihan) yang dikirim
ulang di dalam sesi aktif salah, pada `mulaiDaftarMfaMandiri`,
`konfirmasiDaftarMfaMandiri`, `nonaktifkanMfaMandiri`, `gantiKodePemulihan`,
`verifikasiMfaSesi`, `tautkanSsoMandiri`, `lepasSsoMandiri` atau
`gantiPasswordMandiri` (kata sandi lama salah). Di dalam sesi kegagalan ini tidak pernah 401, supaya
Web UI tidak mengira sesinya berakhir. Slot pembatas login (bucket yang sama
dengan login) sudah dicadangkan sebelum pemeriksaan dan tetap terpakai, dan
penolakan dicatat di `audit_akses`. Klien meminta pengguna mengetik ulang; bila
bucket sudah penuh, jawabannya `login_rate_limited` (429) tanpa memeriksa apa pun.

# mfa_required

403. Admin saja. Operasi sensitif (`searchLogByNik`, `openPayload`,
`exportLogAuditor`, `createCredential`, `aktifkanCredential`, `putSecret`,
`deleteSecret`, `rotateWebhookSecret`, `putWebhookAllowlistEntry`,
`deleteWebhookAllowlistEntry`, `createProvider`, `updateProvider`,
`createEndpoint`, `updateEndpoint`, `setClientEndpoints`, `putWebhookConfig`, `tautkanSsoMandiri`,
delapan operasi tulis pengelolaan pengguna: `createUser`, `resetUserPassword`,
`grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`,
`resetUserMfa`, `unlinkUserSso`, dan satu operasi restore arsip, `createArsipRestore`;
26 operasi; `listArsipRestore` hanya membaca permintaan milik sendiri dan tidak termasuk) butuh verifikasi TOTP dalam 15 menit terakhir,
dan penggunanya punya TOTP aktif. Pengguna tanpa TOTP tidak kena aturan ini.
Klien memanggil `verifikasiMfaSesi` dengan kode, lalu mengulang operasinya.

# mfa_state_conflict

409. Admin saja. Permintaan MFA mandiri tidak cocok dengan keadaan MFA
pengguna saat ini: TOTP sudah aktif saat mendaftar, tidak ada pendaftaran yang
tertunda saat konfirmasi, pendaftaran tertunda berumur lebih dari 10 menit, atau
TOTP belum aktif saat melepas, mengganti kode pemulihan, atau memverifikasi. Slot pembatas
yang dicadangkan untuk panggilan ini dikembalikan karena bukan tebakan. Klien
memulai lagi dari `mulaiDaftarMfaMandiri` atau menyegarkan status lewat `getMe`.

# sso_state_conflict

409. Admin saja. Permintaan SSO mandiri tidak cocok dengan keadaan SSO akun:
`errors[0].type` bernilai `sso_disabled` (issuer OIDC tidak dikonfigurasi),
`already_linked` (akun sudah punya satu tautan saat `tautkanSsoMandiri`),
`not_linked` (tidak ada tautan untuk dilepas), atau `password_login_disabled`
(`POOLROUTER_ADMIN_LOGIN_PASSWORD` membuat kata sandi tidak bisa memasukkan akun
itu kembali, jadi melepas tautan akan mengunci pengguna). Bukan tebakan: tidak
memakai slot pembatas. Klien menyegarkan status lewat `getMe` (`sso.tertaut`).

# password_change_required

403. Admin saja. Akun masih memegang kata sandi sementara (dibuat atau direset
oleh platform admin), jadi semua operasi ditolak kecuali `gantiPasswordMandiri`.
`getMe`, `getSesi`, `perpanjangSesi`, `updatePreferensi` dan `logout` tetap
berjalan supaya layar ganti kata sandi bisa tampil. Klien membaca
`Me.ganti_password_wajib`, menampilkan layar itu, dan memanggil
`gantiPasswordMandiri`; sesudahnya flag turun dan semua operasi terbuka lagi.
Tidak memakai slot pembatas dan tidak menulis baris audit.

# user_state_conflict

409. Admin saja, operasi pengguna. Permintaan tidak cocok dengan keadaan
pengguna sasaran: pengguna sudah aktif atau sudah nonaktif, peran sudah dipegang
atau tidak dipegang, tidak ada MFA untuk direset, atau tidak ada tautan SSO
untuk dilepas. Tidak ada yang berubah dan tidak ada baris audit. Klien memuat
ulang pengguna lewat `getUser`.

`errors[0].type` memuat satu jenis tetap: `already_active`, `already_inactive`,
`role_already_held`, `role_not_held`, `no_mfa`, `no_sso_link`, dan dua jenis lain:

- `password_login_disabled`: `createUser`, `resetUserPassword`, dan `unlinkUserSso`.
  Login kata sandi dimatikan untuk pengguna sasaran
  (`POOLROUTER_ADMIN_LOGIN_PASSWORD=mati`, atau `platform_admin` dan sasaran tidak
  memegang peran itu). Kata sandi sementara tidak akan bisa dipakai, dan melepas
  SSO tidak menyisakan jalan masuk. `createUser` selalu ditolak dalam mode
  `platform_admin` karena pengguna baru belum punya peran. Tidak ada yang berubah.
- `password_changed`: `gantiPasswordMandiri`. Kata sandi akun berubah (misalnya
  reset oleh admin) di antara pemeriksaan kata sandi lama dan penulisan kata
  sandi baru. Kata sandi baru tidak ditulis dan flag `ganti_password_wajib`
  tidak berubah. Klien menampilkan pesan bahwa kata sandi baru saja diganti
  admin dan meminta pengguna masuk ulang.

# self_action_forbidden

409. Admin saja, operasi pengguna. Admin tidak boleh melakukan aksi ini pada
akunnya sendiri lewat jalur admin: menonaktifkan diri, mencabut peran
`platform_admin` sendiri, mereset kata sandi, MFA, atau tautan SSO sendiri.
Pengaturan akun sendiri ada di `/auth/me` (kata sandi, MFA, SSO). Tidak ada
yang berubah dan tidak ada baris audit.

# last_admin

409. Admin saja, operasi pengguna. Perubahan akan meninggalkan sistem tanpa
`platform_admin` aktif. Angkat platform admin lain lebih dulu. Penjaga ini
bekerja di bawah kunci basis data, jadi dua perubahan bersamaan tidak bisa sama-sama
lolos.

# hmac_key_unavailable

409. Admin saja, `createArsipRestore` dengan NIK. Sebuah objek arsip dalam rentang
ditulis dengan versi kunci HMAC NIK yang tidak dipegang server ini, jadi NIK tidak bisa
dicocokkan dengan isinya. Permintaan ditolak, bukan dijawab dengan hasil yang diam-diam
kurang lengkap. `detail` menyebut versi kuncinya, tidak pernah nilai apa pun. Persempit
rentang ke tanggal yang kuncinya masih dipegang, atau minta Platform & SRE memasang versi
kunci yang hilang (runbook `docs/runbook/arsip-branch-shaal.md`, bagian restore).

# active_restore_limit_reached

409. Auditor saja, `createArsipRestore`. Auditor itu sudah punya jumlah maksimum
permintaan restore yang `antre`, `berjalan`, atau `siap` (5 bawaan; setelan platform
`restore_aktif_maks_per_auditor`). Setiap permintaan menyalin baris arsip (Rahasia) ke
`arsip_pulih` selama 14 hari, jadi permintaan baru menunggu sampai salah satu `gagal`
atau `kedaluwarsa`. Tidak ada yang berubah dan tidak ada baris audit `minta_restore`.
Batas ditegakkan basis data per auditor, jadi permintaan serentak tidak bisa
melewatinya. `detail` tidak memuat id pengguna.

# nik_search_forbidden

403. Admin saja. Parameter pencarian log memuat NIK atau potongan NIK. Pencarian
berbasis NIK hanya melalui `searchLogByNik` (auditor, NIK persis 16 digit) dan
selalu tercatat di `audit_akses`.

# secret_in_use

409. Admin saja. Secret masih direferensikan provider aktif; detail mencantumkan
daftar provider tersebut.

# credential_revoked

409. Admin saja, saat mengaktifkan lagi kredensial yang sudah dicabut: pencabutan
bersifat permanen. Buat kredensial baru untuk mengganti.

# credential_limit_reached

409. Admin saja. Klien sudah memiliki dua kredensial aktif, yaitu batas untuk
`createCredential`.

# webhook_domain_not_allowed

422. Admin saja. Host URL webhook tidak ada di allowlist; diperiksa saat
menyimpan konfigurasi dengan `aktif` true dan saat pengiriman.

# webhook_not_https

422. Admin saja. Skema URL webhook bukan `http://` atau `https://` (atau tanpa
skema). Sejak keputusan owner 2026-11-24, `http://` diterima di semua lingkungan;
kode lama dipertahankan agar kontrak tidak berubah.

# required_metadata_missing

422. Admin saja. Endpoint Dukcapil disimpan tanpa field metadata wajib
`status_penerima_manfaat`.

# export_too_large

422. Admin saja. Ekspor log auditor di atas 10.000 baris; berkas tidak dibuat dan
baris `audit_akses` berstatus `ditolak` tetap tercatat.
