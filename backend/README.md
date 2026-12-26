# Backend PoolRouter

Workspace Rust untuk webserver, controller, worker, dan `backend-cli`. Gate dan toolchain dijalankan
lewat `make` di container (lihat `Makefile`); tidak ada instalasi Rust native.

## Urutan run pertama dan upgrade (Compose)

`make compose-up` menjalankan semuanya berurutan: infra, `db-bootstrap` (satu login database dan kepemilikan database; hanya `bundled-infra`; superuser; mengatur ulang password login itu ke nilai file env), `migrate` (skema), lalu service aplikasi hanya bila `migrate` exit 0. `migrate` juga membuat platform admin pertama bila `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` terisi dan tabel `admin_user` masih kosong (ADR-0013); `scripts/dev-env.sh gen` mengisinya untuk dev (pasangan itu boleh tetap ada di file env dev lokal, di staging dan prod dihapus sesudah login pertama). Tidak ada lagi langkah manual di volume baru maupun upgrade; `make compose-bootstrap` dan `make compose-migrate` menjalankan satu job saja (database managed: Infrastruktur membuat satu login dan satu database, lihat runbook). Webserver, controller, dan worker juga menolak start bila basis data belum memuat migrasi terbaru di image (`crates/core/src/skema.rs`, hak baca `_sqlx_migrations` dari migrasi `20261122000001`). Rinciannya di `docs/runbook/deploy.md`.

## `backend-cli`: pengguna dan peran admin

Pengguna dan peran admin dikelola dari konsol (`/admin/v1/users`, platform admin saja; kontraknya di
`openapi/DESIGN.md` §3.1a) dan dari CLI. Keduanya memakai satu layanan
(`poolrouter_core::admin::kelola_pengguna`) dan menulis baris audit yang sama; bedanya, baris
`audit_akses` dari konsol membawa IP dan sesi yang sebenarnya, dan konsol melarang admin menonaktifkan
atau menurunkan dirinya sendiri serta mereset kata sandi, MFA, atau tautan SSO miliknya. CLI tetap jalur
darurat: tanpa larangan itu, dengan penjaga platform admin aktif terakhir. Binary `backend-cli`
ada di image backend dan dijalankan lewat service Compose `backend-cli` (`<awalan compose> --profile cli run --rm backend-cli <perintah> [opsi]`, bentuk lengkapnya di `docs/runbook/deploy.md`) atau, bila container itu memang disiapkan untuknya, di container backend lingkungan target:

```sh
podman exec -it <container-backend> backend-cli <perintah> [opsi]
```

`exec` ke container **webserver, controller, atau worker** tidak jalan: container itu memegang secret yang tidak boleh dilihat CLI (`POOLROUTER_NIK_HMAC_KEY` di webserver dan worker, secret klien OIDC di webserver), dan `backend-cli` menolak start bila melihatnya, dalam bentuk nilai maupun `_FILE`. Pakai service `backend-cli`: konfigurasinya paling sempit.

Semua komponen (migrate, webserver, controller, worker, CLI) memakai **satu** akun basis data, bukan superuser
(ADR-0001 §7.2, amandemen 2026-11-19), dan membaca konfigurasi yang sama: `POOLROUTER_ENV`, `POOLROUTER_DB_HOST`,
`POOLROUTER_DB_PORT`, `POOLROUTER_DB_NAME`, `POOLROUTER_DB_SSLMODE`, `POOLROUTER_DB_USER`, dan
`POOLROUTER_DB_PASSWORD`. Secret
berupa variabel environment biasa (`<NAMA>`); `<NAMA>_FILE` (path ke berkas) tetap diterima sebagai
cadangan. Mengisi keduanya sekaligus membuat start ditolak (ADR-0013).

Aturan yang berlaku untuk semua perintah tulis:

- `--oleh` (username platform admin yang aktif) dan `--alasan` (10–500 karakter) wajib. Untuk peran
  auditor dan operator, isi alasan dengan rujukan SPTJM atau NDA (C-07). Perintah baca `daftar`
  tidak memakainya; `bootstrap` memakai `--alasan` saja (belum ada pelaku).
- Password tidak pernah lewat argumen. Opsi `--password` tidak dikenal. Password dibaca dari TTY
  tanpa echo (diminta dua kali) atau, bila stdin bukan TTY, satu baris dari stdin. Minimal 15
  karakter dan tidak boleh password umum (R-11).
- Setiap perubahan tercatat. Buat, nonaktifkan, dan aktifkan pengguna menulis `audit_konfigurasi`
  (`entitas_jenis = admin_user`). Beri peran, cabut peran, nonaktifkan, dan aktifkan juga menulis
  satu baris `audit_akses` `ubah_peran` dan mencabut semua sesi target, dalam transaksi yang sama.
  Di `audit_akses`, `sumber_ip` dan `sesi_id` berisi `cli`. Target dan perubahannya ada di
  `filter_kueri`.
- Pelaku di CLI dinyatakan, tidak dibuktikan. Akses `exec` ke container dibatasi untuk petugas
  infrastruktur (risiko sisa ADR-0003 §3.6c). Konsol membuktikan pelakunya lewat sesi dan, bagi admin
  ber-TOTP, verifikasi MFA 15 menit untuk setiap tulis; jalur harian sebaiknya lewat konsol.

Opsi ditulis `--nama nilai` atau `--nama=nilai`. Nilai yang diawali `--` hanya diterima dalam
bentuk `--nama=nilai`.

| Perintah | Keterangan |
|---|---|
| `bootstrap --username <u> --alasan <teks>` | Platform admin pertama. Hanya berhasil saat tabel pengguna kosong. |
| `pengguna buat --username <u> --oleh <admin> --alasan <teks> [--client <uuid>]` | Pengguna baru tanpa peran. `--client` wajib untuk calon client owner. |
| `pengguna reset-password --username <u> --oleh <admin> --alasan <teks>` | Mengganti kata sandi akun dengan yang dibaca dari TTY atau stdin (aturan password di atas). Akun wajib menggantinya lagi saat masuk (`ganti_password_wajib`) dan semua sesinya dihapus. Menulis `audit_konfigurasi` `ubah {password: direset}`, tanpa kata sandi atau hash. Pada `pengguna buat` kata sandi yang diketik admin tidak ditandai sementara (admin memang mengetahuinya); konsol selalu menandainya. |
| `pengguna nonaktifkan --username <u> --oleh <admin> --alasan <teks>` | Pengguna tidak bisa login; semua sesinya dicabut. Pelaku tidak bisa menonaktifkan dirinya sendiri. |
| `pengguna aktifkan --username <u> --oleh <admin> --alasan <teks>` | Mengaktifkan kembali pengguna. |
| `peran beri --username <u> --peran <peran> --oleh <admin> --alasan <teks> [--berlaku-sampai <tanggal>]` | Peran: `platform_admin`, `client_owner`, `operator`, `auditor`. |
| `peran cabut --username <u> --peran <peran> --oleh <admin> --alasan <teks>` | Mencabut satu peran. |
| `pengguna tautkan-sso --username <u> --subjek <sub> --oleh <admin> --alasan <teks>` | Menautkan akun ke satu identitas SSO: `sub` di issuer `POOLROUTER_OIDC_ISSUER` (harus terisi di lingkungan CLI). `--subjek -` membaca subjek dari satu baris stdin (tidak muncul di daftar proses atau riwayat shell); `--subjek <sub>` tetap jalan. Satu identitas hanya untuk satu akun dan satu akun hanya punya satu tautan; pelanggarannya galat yang jelas dan tidak mengubah apa pun. Menulis `audit_akses` `tautkan_sso` (target = akun itu, alasan, `sumber_ip` dan `sesi_id` `cli`); subjek tidak ikut ke audit. Jalankan lewat service Compose `backend-cli` (hanya menerima `POOLROUTER_OIDC_ISSUER`), bukan `exec` di container webserver: container itu memegang secret klien OIDC dan `backend-cli` menolak start bila melihatnya. |
| `pengguna lepas-sso --username <u> --oleh <admin> --alasan <teks>` | Melepas tautan. Menulis `lepas_sso`. Semua sesi akun itu ikut dicabut. |
| `mfa reset --username <target> --oleh <admin lain> --alasan <teks>` | Menghapus baris MFA (aktif atau tertunda), kode pemulihan, dan semua sesi target dalam satu transaksi, dan mencatat `reset_mfa` dengan alasan. Pelaku platform admin aktif dan bukan targetnya. Tidak menerbitkan kode apa pun: target masuk dengan kata sandi lalu mendaftar ulang dari pengaturan akun (ADR-0011). Menggantikan `mfa kode-daftar`, yang sudah dihapus bersama tabel `kode_daftar_mfa` (migrasi `20261123000003`). |
| `daftar` | Username, status aktif, peran yang berlaku, dan client. Tanpa hash password. |
| `seed pengguna` | Pengguna sintetis per peran, hanya untuk `dev` dan `ci`. |
| `seed dukcapil` | Provider, upstream pool, downstream pool, dan endpoint sintetis, hanya untuk `dev` dan `ci`. Jalankan sesudah `seed pengguna`. |

Aturan peran (ADR-0012, menggantikan A-02):

- Satu platform admin aktif boleh memberi peran apa pun, juga kepada dirinya sendiri, tanpa penyetuju.
  Tidak ada opsi penyetuju: opsi penyetuju versi lama ditolak sebagai opsi yang tidak dikenal. `--alasan` tetap
  wajib; untuk auditor dan operator, rujukan SPTJM atau NDA di `--alasan` membuktikan penanggung
  jawab organisasi, tetapi sistem tidak memeriksa orang kedua. Setiap pemberian menulis `audit_akses`
  `ubah_peran` dan `audit_konfigurasi`, dan mencabut semua sesi penerima.
- `client_owner` hanya untuk pengguna yang dibuat dengan `--client`.
- Di `POOLROUTER_ENV=poc`, peran auditor wajib `--berlaku-sampai` (kontrol kompensasi R-12).
  Format `YYYY-MM-DD` berarti sampai akhir hari itu WIB; format RFC 3339 juga diterima.

Kode keluar: `0` berhasil, `2` argumen atau konfigurasi salah, `1` ditolak atau gagal. Saat ditolak,
tidak ada perubahan yang tersimpan.

### Contoh

```sh
# CT = container yang menjalankan backend-cli (service `backend-cli`, bukan container webserver atau worker).
# Platform admin pertama di basis data baru.
podman exec -it "$CT" backend-cli bootstrap \
  --username admin-bgn --alasan "Bootstrap lingkungan PoC, BA-2026-001"

# Pengguna baru lalu peran auditor.
podman exec -it "$CT" backend-cli pengguna buat \
  --username auditor-satu --oleh admin-bgn --alasan "Penugasan auditor, SPTJM-2026-014"
podman exec -it "$CT" backend-cli peran beri \
  --username auditor-satu --peran auditor --oleh admin-bgn \
  --berlaku-sampai 2026-12-31 --alasan "Penugasan auditor, SPTJM-2026-014"

# Password dari stdin (mis. dari pengelola secret), tanpa TTY.
printf '%s\n' "$PASSWORD_BARU" | podman exec -i "$CT" backend-cli pengguna buat \
  --username operator-satu --oleh admin-bgn --alasan "Penugasan operator, NDA-2026-007"

podman exec "$CT" backend-cli daftar
```

### Seed pengguna (dev dan ci)

`seed pengguna` hanya berjalan bila `POOLROUTER_ENV` adalah `dev` atau `ci`. Di lingkungan lain
perintah keluar non-nol tanpa perubahan. Password semua pengguna seed dibaca dari
`POOLROUTER_SEED_PASSWORD` atau `POOLROUTER_SEED_PASSWORD_FILE` (konfigurasi menolak keduanya di luar
`dev`/`ci`).

Pengguna yang dibuat, semuanya sintetis:

| Username | Peran |
|---|---|
| `seed-platform-admin` | `platform_admin` (pelaku pemberian semua peran seed) |
| `seed-penyetuju` | `platform_admin` (admin kedua, dipakai uji yang butuh dua admin) |
| `seed-operator` | `operator` |
| `seed-auditor` | `auditor` |
| `seed-client-owner` | `client_owner`, terikat client `Client Sintetis Seed` |
| `seed-admin-auditor` | `platform_admin` dan `auditor` |

Seed idempoten: menjalankannya lagi tidak membuat baris baru. Bila salah satu pengguna seed sudah ada
tetapi nonaktif, seed ditolak tanpa perubahan (keluar non-nol) dan tidak mengaktifkannya kembali;
aktifkan lewat `pengguna aktifkan`.

### Seed dukcapil (dev dan ci)

`seed dukcapil` membuat satu rantai konfigurasi sintetis supaya jalur sync dan async bisa dicoba
tanpa mengisi konfigurasi lewat UI. Aturannya sama dengan `seed pengguna`: hanya `dev` dan `ci`,
idempoten, dan setiap objek baru tercatat di `audit_konfigurasi` atas nama `seed-platform-admin`,
sehingga `seed pengguna` harus dijalankan lebih dulu (kalau belum, perintah keluar non-nol).

| Objek | Nama |
|---|---|
| provider (versi 1 aktif) | `seed-dukcapil-provider` |
| upstream pool (kuota harian 1000) | `seed-dukcapil-upstream` |
| downstream pool, rute ke upstream di atas | `seed-dukcapil-downstream` |
| downstream endpoint (versi 1 aktif) | `seed-dukcapil-endpoint` |

Batasan: template provider tidak memakai `{{secret.*}}` (CLI tidak punya KEK), `base_url`-nya
`https://dukcapil-sintetis.example.test/api` (admin API mewajibkan https; arahkan ke mock lewat
`updateProvider` bila perlu), dan data balikan tidak diaktifkan (keputusan D-08 masih terbuka).

Di Compose dev: `make compose-seed ENV=dev` menjalankan kedua seed berurutan lewat profil `cli`.

## SSO (OIDC)

Login admin UI juga bisa lewat SSO BGN (Ory Hydra) dengan authorization code, PKCE, dan sesi PoolRouter sendiri (ADR-0011, desain `docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md`). Akun dibuat dan diberi peran di PoolRouter lebih dulu, lalu ditautkan ke `sub` di IdP; peran tidak pernah datang dari klaim IdP, dan tidak ada pembuatan atau penautan akun otomatis. Login kata sandi tetap ada sebagai jalur darurat. Kontrak operasi dan tujuan redirect: `openapi/DESIGN.md` §3.1.

### Konfigurasi

Hanya webserver yang membaca semuanya. `POOLROUTER_OIDC_ISSUER` kosong berarti SSO mati dan variabel lain diabaikan. Webserver tidak menghubungi IdP saat start dan `/readyz` tidak bergantung padanya.

| Variabel | Arti |
|---|---|
| `POOLROUTER_OIDC_ISSUER` | Persis seperti `issuer` di dokumen discovery (garis miring penutup ikut dihitung: klaim `iss` dibandingkan byte demi byte). `https` wajib; `http` hanya di `POOLROUTER_ENV` `dev` dan `ci`. Tanpa kredensial, query, atau fragment, maksimal 512 karakter. Dibaca juga oleh `backend-cli` (hanya variabel ini) untuk `pengguna tautkan-sso`. |
| `POOLROUTER_OIDC_CLIENT_ID` | Wajib bila issuer terisi. |
| `POOLROUTER_OIDC_CLIENT_SECRET` | Wajib untuk `client_secret_post` dan `client_secret_basic`. Secret seperti yang lain (ADR-0013): nilai dulu, `POOLROUTER_OIDC_CLIENT_SECRET_FILE` sebagai cadangan, keduanya sekaligus ditolak, nilai `GANTI-…` ditolak. Komponen selain webserver (termasuk `backend-cli`) menolak start bila melihatnya. |
| `POOLROUTER_OIDC_AUTH_METHOD` | `client_secret_post` (bawaan), `client_secret_basic`, atau `private_key_jwt`. Metode adalah pilihan per client yang didaftarkan di IdP; sesuaikan dengan pendaftarannya. |
| `POOLROUTER_OIDC_CLIENT_KEY` | Untuk `private_key_jwt`: kunci privat RSA atau P-256 (PKCS#8) sebagai PEM mentah atau base64 dari PEM tanpa spasi (`base64 \| tr -d '\n'`), format yang sama dengan kunci JWT (`core::pem`). Secret, dengan `_FILE` sebagai cadangan, dan hanya webserver. `POOLROUTER_OIDC_CLIENT_KEY_ID` (opsional) mengisi `kid` assertion bila IdP butuh. |
| `POOLROUTER_OIDC_SCOPE` | Bawaan `openid`; harus memuat `openid`. |
| `POOLROUTER_OIDC_SUBJECT_CLAIM` | Klaim yang mengenali akun, bawaan `sub`. Harus berupa string 1 sampai 255 karakter. Klaim ini kunci akun, jadi harus immutable (tidak bisa diubah pengguna maupun admin IdP): webserver menolak start bila diisi `email`, `preferred_username`, `name`, `nickname`, atau `phone_number` (tanpa membedakan huruf besar-kecil), karena orang yang bisa mengubahnya bisa menjadi subjek akun lain. Subjek disimpan hanya di `admin_user_sso`; tidak pernah di log, audit, metrik, atau galat. |
| `POOLROUTER_OIDC_ID_TOKEN_ALGS` | Algoritma tanda tangan ID token yang diterima, dipisah koma: `RS256` (bawaan) dan atau `ES256`. `none` dan HMAC tidak bisa diatur. |
| `POOLROUTER_OIDC_MFA_CLAIM` | Aturan yang berarti "ID token membuktikan faktor kedua". Sintaks satu aturan: `<klaim> contains <nilai>` atau `<klaim> equals <nilai>`. `contains`: klaim berupa daftar dan salah satu elemen persis sama dengan nilai (klaim string dihitung daftar satu elemen). `equals`: klaim string yang persis sama. Peka huruf besar-kecil, tanpa wildcard, dan string yang berisi spasi tidak dipecah. Contoh: `amr contains otp`, `acr equals aal2`. Terpenuhi: sesi berstempel MFA dan langkah kode dilewati. Kosong (bawaan): IdP tidak pernah dipercaya soal MFA dan akun ber-TOTP tetap diminta kode. |
| `POOLROUTER_OIDC_CA_FILE` | Path berkas CA tambahan (PEM) di dalam container, untuk issuer dengan CA internal; ditambahkan ke akar kepercayaan bawaan. Compose tidak memasang berkasnya: pasang lewat file override. |

`POOLROUTER_ADMIN_LOGIN_PASSWORD=mati` sah hanya bila issuer terisi; tanpa issuer webserver menolak start.

### Alur

1. `GET /admin/v1/auth/oidc/mulai?kembali=<path>`: navigasi biasa, 256 bit `state` dan `nonce`, PKCE S256, catatan Redis `pr:oidc:<sha256(state)>` berisi hash pengikat, nonce, verifier, `kembali`, dan mode (TTL 600 detik), cookie pengikat `__Host-pr_oidc` (Lax, dipakai ulang antar tab). Verifier tidak pernah ada di cookie atau URL.
2. `GET /admin/v1/auth/oidc/callback`: catatan diambil dan dihapus dalam satu panggilan Redis (sekali pakai; tombstone membedakan tautan yang sudah dipakai dari yang kedaluwarsa), cookie pengikat dibandingkan dalam waktu tetap, kode ditukar (5 detik), ID token diverifikasi (JWKS dari `jwks_uri`, `iss`, `aud` berupa string atau larik string saja (larik berisi non-string ditolak), `azp`, `exp`, `nbf`, `iat`, `nonce`, subjek). Access token diabaikan.
3. Subjek dicari di `admin_user_sso`. Tidak dikenal atau akun nonaktif: baris `audit_login` gagal (`metode = sso`) dan `/login?sso=akun_tidak_terdaftar`. Selain itu keadaan login yang sama dengan jalur kata sandi: akun dengan TOTP aktif dan ID token tanpa bukti faktor kedua melewati langkah kode (`/login?langkah=mfa`); bukti faktor kedua memberi sesi berstempel; selain itu sesi tanpa stempel. Sesi dan baris audit membawa `metode = sso`.
4. Penautan dari halaman akun: `POST /admin/v1/auth/me/sso/tautkan` (kata sandi diketik ulang, pembatas login yang sama dengan MFA mandiri) menjawab URL otorisasi IdP untuk alur mode `tautkan`; callback menautkan identitas ke pemanggil (ditolak bila sudah milik akun lain) dan kembali ke `/keamanan?sso=tertaut`. `POST /admin/v1/auth/me/sso/lepas` melepasnya; ditolak bila kata sandi tidak bisa memasukkan akun itu lagi.

Cache: discovery 1 jam dengan stale-if-error 24 jam; JWKS menurut `Cache-Control: max-age` dibatasi 5 menit sampai 1 jam; `kid` yang tidak ada memicu satu pengambilan ulang paling sering sekali per 60 detik; pengambilan discovery atau JWKS yang gagal diingat 10 detik (jam yang sama dengan cache), supaya IdP yang mati tidak membuat tiap permintaan antre di belakang timeout 3 detik (salinan discovery lama tetap dipakai, cache JWKS yang masih berlaku tidak menunggu apa pun). Egress dari webserver ke host issuer (443) harus dibuka. Menonaktifkan pengguna di IdP tidak memutus sesi PoolRouter yang sudah terbit (sampai 8 jam): pakai `pengguna nonaktifkan`.

### IdP tiruan untuk uji lokal

Profil Compose `sso-mock` (hanya dev) menaikkan `mock-oidc`, mock server OAuth2/OIDC `navikt/mock-oauth2-server` yang di-pin dengan digest. Layar login-nya meminta username (menjadi `sub`) dan klaim JSON opsional, mis. `{"amr":["otp"]}`.

```sh
# 1. peramban dan container backend harus memakai nama issuer yang sama:
echo '127.0.0.1 mock-oidc' | sudo tee -a /etc/hosts
# 2. di file env dev (lihat contoh di deploy/compose/env/dev.env.example):
#    POOLROUTER_OIDC_ISSUER=http://mock-oidc:18082/default
#    POOLROUTER_OIDC_CLIENT_ID=poolrouter-admin
#    POOLROUTER_OIDC_CLIENT_SECRET=mock-oidc-secret-hanya-dev
#    POOLROUTER_OIDC_MFA_CLAIM=amr contains otp    # opsional
# 3. naikkan dan tautkan akun seed ke subjek yang akan diketik di layar login mock:
COMPOSE_PROFILES=bundled-infra,sso-mock make compose-up ENV=dev
<awalan compose> --profile cli run --rm backend-cli pengguna tautkan-sso \
  --username seed-platform-admin --subjek ani --oleh seed-platform-admin --alasan "uji SSO lokal"
```

Mock tidak memeriksa secret klien dan membuat kunci tanda tangan baru di setiap start. Itu hanya untuk dev: di CI uji memakai IdP dalam proses (`crates/webserver/tests/admin_oidc_pg.rs`).

## Arsip log (BE-4)

`transaction_log` hanya tinggal online selama jendela retensi (`retensi_online_hari`, **90 hari [asumsi Q-02]**, setelan platform dengan rentang 30 sampai 3650). Baris yang lebih tua diarsipkan per (provider, tanggal WIB) ke bucket S3-compatible sebagai objek Parquet (zstd) yang NIK dan payload-nya tersegel AES-256-GCM, lalu dihapus dari tabel online. Auditor mencarinya lewat restore sementara (ADR-0006 bagian 8, opsi A). Runbook operasi: `docs/runbook/arsip-log.md`.

Alurnya:

1. **Controller** (job `arsip_jadwal`, tiap 15 menit, hanya leader) menerbitkan `provider_id` ke antrean `pr.jobs.arsip` untuk provider yang punya satuan lewat jendela online. Ia hanya membaca `provider_id`, `requested_at`, `status_akses`, `archived_at` dan empat kolom manifest; tidak pernah NIK atau payload.
2. **Worker, jalur arsip** (pool sendiri, akun database yang sama): per tanggal tulis objek (kunci baru per percobaan, `harian-<id>.parquet`; port tidak pernah menimpa), manifest `ditulis`, baca ulang dan cocokkan (ukuran, SHA-256, jumlah baris, versi kunci) dan buka satu sel dengan KEK (N3), `terverifikasi`, tandai `archived_at` dan hitung dalam satu transaksi yang lebih dulu mengunci baris manifest (`FOR UPDATE`) dan menolak bila statusnya bukan `terverifikasi` untuk objek yang diperiksa (dibatalkan, unit `gagal_verifikasi`, bila jumlahnya tidak sama dengan manifest), lalu `fn_arsip_hapus_online` menghapus baris dan menetapkan `online_dihapus` dalam satu transaksi. Fungsi itu memeriksa ulang di dalam (manifest terverifikasi, tanggal lewat retensi, jumlah baris berarsip sama dengan manifest), jadi tidak ada baris yang hilang tanpa objek terverifikasi. Baris yang ditahan H-02 (`fn_ditahan_data_balikan`, dengan atau tanpa item) atau ditunjuk item di batch yang masih bisa dikirim tetap online (dan tetap ada di objek). Tahap kedua melepasnya sesudah tidak ditahan lagi: controller menerbitkan provider yang punya baris itu (`fn_arsip_lepas_kandidat`) ke pesan arsip yang sama, worker memeriksa objeknya (HEAD, ukuran sama dengan manifest) lalu memanggil `fn_arsip_lepas_ditahan` (jalur terjaga yang sama, satu transaksi, kunci advisory per unit, jumlahnya dicatat di `arsip_lepas_catatan`). Metrik: `poolrouter_arsip_job_total`, `poolrouter_restore_total`, `poolrouter_arsip_tertunda_hari` (lihat `docs/runbook/arsip-log.md`). Setiap langkah aman diulang setelah crash dan setiap pembaruan manifest bersyarat pada status yang diharapkan **dan** pada kunci objek dan SHA-256 objek yang ditulis atau diperiksa pekerja itu, jadi pekerja yang kehilangan kunci advisory-nya (atau yang manifestnya sudah ditulis ulang pekerja lain) berhenti tanpa menulis; manifest `online_dihapus` dibekukan trigger. Konsumer antrean memakai prefetch 1: satu unit di memori per proses worker.
3. **Worker, jalur restore** (pool sendiri, akun database yang sama, kredensial bucket sendiri yang hanya membaca, dan hanya trait baca `PembacaArsip` di kodenya, jadi tidak punya `put`) mengambil permintaan `antre` dari tabel (bukan dari broker, jadi NIK tidak pernah lewat pesan), menyalin baris yang cocok ke `arsip_pulih.transaction_log`, menulis baris audit `restore_arsip`, dan menandai `siap` dengan masa berlaku 14 hari (`restore_masa_berlaku_hari`). Hasil kedaluwarsa dihapus oleh loop yang sama dan juga oleh controller (job `restore_kedaluwarsa`, tiap 10 menit, tidak bergantung pada jalur arsip).
4. **Admin API**: `createArsipRestore` (auditor, MFA segar; paling banyak 5 permintaan aktif per auditor), `listArsipRestore` dan `listProvidersAuditor` (auditor, tanpa step-up) dan `searchLogByNik`, yang kini menggabungkan baris online dengan baris restore milik pemanggil dan menandainya `sumber: online|arsip`.

HMAC NIK: satu fungsi, `poolrouter_core::nik_hmac(kunci, versi, nik)`, `HMAC-SHA256` berkunci dan berversi dengan `POOLROUTER_NIK_HMAC_KEY`, dipakai baris audit (`audit_akses.nik_hmac` dengan `kunci_hmac_versi`), kolom `nik_hmac` objek arsip, dan permintaan restore. Baris audit sebelum BE-4 memuat SHA-256 tanpa kunci (temuan keamanan: ruang 16 digit bisa di-brute force) dan ditandai `kunci_hmac_versi IS NULL`; tidak ada pembacaan yang menyaring menurut `nik_hmac`, jadi tidak ada pencarian yang perlu melihat keduanya. Tanpa kunci di server, operasi NIK menjawab 503, tidak pernah jatuh ke digest polos. Sidik tiap versi kunci dicatat di `nik_hmac_kunci_sidik` saat start pertama dan dicocokkan di start berikutnya oleh webserver dan worker jalur arsip: kunci lain untuk versi yang sama membuat proses menolak start. Kunci ini ditolak controller, migrate, dan `backend-cli` (dalam bentuk nilai maupun `_FILE`). KEK arsip punya sidik serupa (`arsip_kek_sidik`, migrasi `20261123000002`): worker mendaftarkan `kek_id`-nya pada start pertama dan menolak start bila KEK lain datang kemudian.

### Konfigurasi worker

Jalur arsip **mati** selama semua variabel di bawah kosong. Begitu satu terisi, semuanya wajib (kecuali yang bertanda opsional), termasuk `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN=ya` dan `POOLROUTER_NIK_HMAC_KEY`, supaya setelan setengah jadi gagal saat start dengan menyebut nama variabelnya. Secret mengikuti ADR-0013 (nilai dulu, `_FILE` sebagai cadangan, keduanya sekaligus ditolak, nilai `GANTI-…` ditolak) dan ditolak komponen lain.

| Variabel | Arti |
|---|---|
| `POOLROUTER_ARSIP_BUCKET` | Nama bucket. |
| `POOLROUTER_ARSIP_ENDPOINT` | Opsional. Endpoint S3-compatible (RustFS, OBS Huawei); kosong berarti AWS. `https://` kecuali dev dan ci. |
| `POOLROUTER_ARSIP_REGION` | Opsional, bawaan `us-east-1`. |
| `POOLROUTER_ARSIP_ALLOW_HTTP` | Opsional, `true` atau `false`. `true` hanya sah di `POOLROUTER_ENV` `dev` dan `ci`; endpoint `http://` tanpa ini ditolak. |
| `POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID`, `POOLROUTER_ARSIP_JOB_SECRET_ACCESS_KEY` | Kredensial bucket jalur arsip (secret): `PutObject`, `GetObject`, `HeadObject` (dan `ListBucket`), tanpa `DeleteObject`. |
| `POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID`, `POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY` | Kredensial bucket jalur restore (secret): `GetObject` dan `HeadObject` saja (dan `ListBucket`). Access key id-nya harus berbeda dari pasangan JOB (ditolak bila sama). Gerbang produksi sebelum menyalakan jalur ini (versioning ON, tanpa `DeleteObject` untuk keduanya): `docs/runbook/arsip-log.md`. |
| `POOLROUTER_ARSIP_KEK` | Kunci yang membungkus kunci data tiap objek (secret; 64 hex, base64 32 byte, atau 32 byte mentah lewat `_FILE`). Satu KEK simetris untuk dua jalur. Kehilangannya membuat arsip tidak bisa dibuka; menggantinya sesudah start pertama ditolak (sidik KEK). |
| `POOLROUTER_NIK_HMAC_KEY` | Kunci HMAC NIK (secret, paling sedikit 32 byte); juga dibaca webserver. Tidak boleh diganti sesudah start pertama (sidiknya tercatat di basis data). Ditolak controller, migrate, dan `backend-cli`. |
| `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN` | Wajib `ya` agar jalur arsip mau start. Dengan satu akun database, hapus online tidak lagi dijaga hak DELETE satu role, jadi hanya dev dan ci; di staging dan prod jalur arsip harus tetap mati sampai guard hapus dirancang ulang. |

Dev: jalur arsip mati secara bawaan (grup di `dev.env.example` kosong). Profil compose `objstore` menaikkan RustFS, membuat bucket (versioning ON) dan dua pengguna dengan kebijakan per pengguna (JOB dan RESTORE, tanpa Delete), lalu memeriksa penegakannya (`COMPOSE_PROFILES=bundled-infra,objstore`), dan `sh scripts/dev-env.sh gen <out> --arsip` mengisi variabel di atas serta kunci root RustFS dev (`POOLROUTER_OBJSTORE_ROOT_*`, hanya dibaca compose). Image MinIO resmi tidak bisa ditarik lagi (registry menjawab unauthorized), jadi dev memakai RustFS; kode hanya memakai API S3.

## Uji

- Unit test CLI dan aturan pemberian peran berjalan di `make -C backend test-rust`.
- Uji PostgreSQL `crates/cli/tests/cli_bootstrap_pg.rs` dan `crates/cli/tests/cli_pg.rs` berjalan di
  `make -C backend uji-pg`. `cli_bootstrap_pg` sengaja dijalankan paling awal karena bootstrap hanya
  sah pada tabel pengguna kosong.
- Uji arsip dan restore (BE-4): `crates/worker/tests/arsip_pg.rs` (crash di tiap langkah, jalan ulang konvergen, tidak menimpa objek yang sudah menjadi arsip), `restore_pg.rs` (NIK sintetis ketemu dan tidak ketemu, kedaluwarsa 14 hari, permintaan yatim), `crates/controller/tests/arsip_jadwal_pg.rs`, `crates/webserver/tests/admin_arsip_pg.rs` dan perluasan `admin_log_pg.rs` berjalan di `make -C backend uji-pg` (semua jalur uji memakai satu akun yang sama; nama `POOLROUTER_TEST_DATABASE_URL_*` hanya label jalur); `make -C backend uji-pg-worker` menjalankan yang di worker. `db/test/57_f1_arsip_hapus.sql` dan `59_f1_arsip_baca.sql` menguji fungsi hapus online, jendela retensi, dan pencarian gabungan. Adapter S3 diuji terhadap penyimpanan objek sungguhan oleh `crates/worker/tests/arsip_s3.rs`, yang **dilewati dengan pesan** bila `POOLROUTER_TEST_S3_ENDPOINT` kosong (gate tidak menyalakan penyimpanan objek); cara menjalankannya ada di berkas itu. Dengan `POOLROUTER_TEST_S3_RESTORE_ACCESS_KEY` dan `_SECRET_KEY` ia juga membuktikan bahwa kredensial restore bisa membaca tetapi `put`-nya ditolak bucket.
