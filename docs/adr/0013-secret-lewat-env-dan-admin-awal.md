# ADR-0013: Secret lewat variabel environment dan platform admin pertama dari environment

**Ringkasan:** Owner memutuskan (2026-11-17) dua hal. Pertama, secret infrastruktur dan aplikasi datang sebagai variabel environment biasa, cara yang lazim dan dipakai portal-adpem-backend, bukan lagi hanya sebagai berkas `<NAMA>_FILE` di direktori secret. `<NAMA>_FILE` tetap diterima sebagai cadangan untuk mount berkas Kubernetes atau Vault Agent, dan mengisi keduanya sekaligus ditolak. Compose memberi tiap service hanya variabel miliknya dari satu file env (`--env-file`), tanpa blok `secrets:` dan tanpa `POOLROUTER_SECRETS_DIR`. Kedua, job `migrate` membuat platform admin pertama dari `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` bila belum ada akun admin, dan hanya mencetak WARN bila sudah ada. Risiko sisanya diterima: siapa pun yang punya akses engine atau host dapat membaca nilainya lewat `inspect` atau `/proc/<pid>/environ`.

- **Pemilik:** owner PoolRouter
- **Tanggal:** 2026-11-17 (keputusan), 2026-11-18 (penulisan)
- **Status:** Diimplementasikan (611abe3). Diputuskan owner 2026-11-17.
- **Hubungan dengan ADR lain:** menggantikan aturan "secret hanya sebagai `<NAMA>_FILE`" dan penolakan nilai secret langsung di pemuat konfigurasi, serta aturan 2 "Kontrak env v1" (`kontrak-env-backend-poolrouter-v1`, dirujuk di `deploy/compose/compose.yaml` baris 5; dokumennya tidak ada di repo ini). Selaras dengan ADR-0001 baris 620 yang sudah mengizinkan "environment variable, Kubernetes Secret, atau secret manager" untuk secret infrastruktur. Mengubah cara bootstrap platform admin pertama di ADR-0003 §3.6c (perintah `backend-cli bootstrap` tetap ada). Tidak mengubah ADR-0011 maupun ADR-0012.
- **Nomor:** 0013 dipakai karena 0011 dan 0012 sudah terisi di repo ini. Bahwa 0013 belum dipakai di repo KB internal belum diperiksa (lihat ADR-0011 §1).
- **Acuan:** ADR-0001 baris 605 dan 620 (secret provider dan secret infrastruktur), ADR-0001 §7.2 (role `poolrouter_owner` hanya untuk job migrasi), ADR-0003 §3.6c, rencana `docs/superpowers/specs/2026-11-18-env-secrets-bootstrap-admin-a02-plan.md` (D1 dan D2).

## 1. Konteks

Sebelum keputusan ini, tiap secret adalah berkas di direktori di luar repo (`POOLROUTER_SECRETS_DIR`, mode `0700`, berkas `0444`), dipasang Compose lewat blok `secrets: file:` ke `/run/secrets/<nama>`, dan biner backend hanya menerima `<NAMA>_FILE`. Pemuat konfigurasi menolak nilai secret yang diberikan langsung. Pola itu menuntut direktori terpisah per lingkungan dan mount tambahan untuk provider Compose di Podman (`POOLROUTER_EXTRA_MOUNTS`), sementara tim lain di BGN memakai variabel environment dari satu file env.

## 2. Keputusan

1. Secret dibaca dari variabel environment lebih dulu. Bila hanya `<NAMA>_FILE` yang terisi, isi berkas itu dipakai. Bila keduanya terisi, proses menolak start dengan pesan yang hanya menyebut nama variabel. CR dan LF di ujung dibuang dengan cara yang sama untuk kedua bentuk, sehingga kunci HMAC tidak berubah ketika operator berpindah bentuk (`backend/crates/core/src/config.rs` fungsi `lookup_secret`, baris 613-640).
2. Compose memakai satu file env (`--env-file`, di luar repo, mode `0600`) dan setiap service menerima hanya variabelnya sendiri lewat `environment: NAMA: ${NAMA:?...}`. Blok `secrets:` dan `POOLROUTER_SECRETS_DIR` dihapus. `compose-lint` menolak nilai secret yang ditulis literal di compose (`deploy/compose/compose.yaml` baris 7-14, komit 611abe3).
3. Service pihak ketiga menerima password tanpa lewat argv: Postgres lewat `POSTGRES_PASSWORD` (baris 43), Redis lewat `REDISCLI_AUTH` dengan config `requirepass` yang ditulis `printf` bawaan shell ke `/tmp/redis.conf` (baris 58-69), RabbitMQ lewat `RABBITMQ_DEFAULT_PASS` (baris 86-94), dan `db-bootstrap` lewat `PGPASSWORD` (baris 116-117).
4. Variabel password baru: `POSTGRES_PASSWORD` dan `POOLROUTER_DB_JOB_BALIKAN_PASSWORD`, `POOLROUTER_DB_JOB_ARSIP_PASSWORD`, `POOLROUTER_DB_RESTORE_PASSWORD`, `POOLROUTER_DB_BLEND_PASSWORD` (role `pr_job_balikan`, `pr_job_arsip`, `pr_restore`, `pr_blend`). Enam role lain sudah punya nama variabel (`POOLROUTER_DB_OWNER_PASSWORD`, `_API_`, `_ADMIN_API_`, `_CONTROLLER_`, `_WEBHOOK_`, `_WORKER_`). `backend/db/bootstrap.sh` membaca sepuluh variabel itu lebih dulu, dan hanya untuk role yang variabelnya kosong ia jatuh ke berkas bernama role di `POOLROUTER_SECRETS_DIR` (baris 13-14 dan 36-44), supaya `run.sh`, `uji-pg.sh` dan `k20-load.sh` tidak berubah. `backend/db/bootstrap.sql` membaca nilainya dengan `\getenv`.
5. Format nilai. Kunci JWT bisa berupa base64 dari PEM, satu token tanpa spasi (`openssl genpkey -algorithm ed25519 | base64 | tr -d '\n'`); PEM mentah tetap diterima, dan escape `\n` ditolak sengaja (`backend/crates/core/src/pem.rs` baris 1-6). KEK di environment berupa 64 karakter hex atau base64 dari 32 byte; bentuk 32 byte mentah hanya lewat `POOLROUTER_KEK_FILE` karena rawan NUL, `#`, `$` dan tanda kutip (`backend/crates/core/src/secret.rs` baris 110-115). Nilai di file env tidak boleh memuat `$` karena `--env-file` melakukan interpolasi; pembangkit memakai hex atau base64.
6. Platform admin pertama. Bila `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `_PASSWORD` diisi berpasangan, job `migrate` sesudah menerapkan skema membuat platform admin pertama dengan alasan audit `bootstrap platform_admin pertama dari POOLROUTER_BOOTSTRAP_ADMIN_* oleh job migrate (ADR-0013)`. Kata sandi harus lolos kebijakan F0 (minimal 15 karakter) dan username lolos CHECK `admin_user`, kalau tidak job berhenti sebelum menyentuh basis data (`config.rs` baris 520-570). Hanya komponen `migrate` yang membaca pasangan ini. Job `migrate` ikut setiap `up` Compose dan harus selesai sebelum service aplikasi dibuat, jadi pesan WARN pada butir 7 muncul di setiap `up` (log service `migrate`), bukan hanya pada `make compose-migrate` manual.
7. Bila sudah ada akun admin (aktif atau tidak), tidak ada yang dibuat dan job mencetak `WARN: admin accounts exist; remove POOLROUTER_BOOTSTRAP_ADMIN_* from the environment` dengan exit 0. Galat basis data menggagalkan job dengan exit 1 (`backend/crates/cli/src/bin/migrate.rs` baris 67-85). Dua job migrate bersamaan menghasilkan satu admin berkat advisory lock (`backend/crates/cli/src/migrasi.rs` fungsi `bootstrap_admin`). Setelah admin pertama ada, operator staging dan prod menghapus kedua variabel dari file env. Di file env dev lokal pasangan itu boleh tetap ada (`scripts/dev-env.sh gen` mengisinya dengan password acak); WARN pada setiap `up` di sana wajar.
8. `scripts/dev-env.sh` menyiapkan file env: `gen <out>` menulis nilai acak untuk lingkungan baru, `from-dir <secrets_dir> <out>` mengubah direktori secret lama menjadi file env dengan nilai yang sama persis (KEK mentah ditulis ulang sebagai base64 dari byte yang sama, kunci JWT sebagai base64 PEM). Skrip menolak menimpa file yang ada, membuat `<out>` dengan mode `0600`, dan menolak nilai yang tidak selamat melewati `--env-file` dengan menyebut nama kunci, tidak nilainya (`scripts/dev-env.sh` baris 1-16). `make dev-env` memanggil `gen` untuk `ENV=dev` (`Makefile` baris 37-41).
9. Dengan Vault atau secret manager, agen merender file env itu, atau berkas `<NAMA>_FILE` yang diterima sebagai cadangan.

## 3. Teks yang digantikan

| Teks lama | Status |
|---|---|
| Secret hanya sebagai `<NAMA>_FILE`; pemuat menolak nilai langsung (`reject_secrets_by_value`) | Digantikan butir 1 |
| Aturan 2 "Kontrak env v1" (dokumen di luar repo ini) | Digantikan butir 1 dan 2 |
| `secrets: file:` dan `POOLROUTER_SECRETS_DIR` di Compose, pola entrypoint Redis dan RabbitMQ yang membaca `/run/secrets` | Digantikan butir 2 dan 3 |
| Platform admin pertama hanya lewat `backend-cli bootstrap` di container | Ditambah butir 6 dan 7; perintah lama tetap bisa dipakai |

## 4. Mengapa `environment:` per service, bukan `env_file:`

Pola `env_file:` seperti di portal-adpem-backend cocok untuk satu identitas, tetapi di sini ia mengirim semua secret ke semua container. Akibatnya password `poolrouter_owner` sampai ke container yang tidak boleh memegangnya (melanggar aturan lint V1 bahwa hanya `migrate` dan `db-bootstrap` menerimanya), dan webserver dev menolak start karena `POOLROUTER_SEED_PASSWORD` bocor ke komponen selain CLI (`config.rs`, uji `seed_password_only_for_cli_in_dev_or_ci_in_either_form` baris 1011). Satu `--env-file` ditambah `environment: NAMA: ${NAMA:?}` per service menjaga pemisahan yang sudah ada. Untuk `docker inspect` kedua cara sama: nilai masuk `Config.Env`.

## 5. Alternatif

| Opsi | Alasan ditolak |
|---|---|
| Tetap `<NAMA>_FILE` saja | Ditolak owner; butuh direktori dan mount terpisah |
| `env_file:` per service | Lihat §4 |
| Nilai langsung saja, tanpa `_FILE` | Kubernetes dan Vault Agent memasang berkas; cadangan `_FILE` biayanya hampir nol |
| Nilai langsung dan `_FILE` sama-sama diterima, salah satu menang | Variabel basi bisa diam-diam menang; keduanya terisi ditolak |

## 6. Konsekuensi

- **Lebih mudah:** satu file env per lingkungan, tanpa direktori secret dan blok `secrets:`; provider Compose di Podman hanya perlu membaca direktori file env.
- **Perlu dikerjakan:** runbook dan contoh env (`deploy/compose/env/*.env.example`; `.env.example` di akar repo digantikan `example.env`, salinan `dev.env.example`) mengikuti nama variabel baru; file env mode `0600` di luar repo; rotasi password mengubah nilai di file env lalu mengubah password di sisi service.
- **Peringatan KEK:** `scripts/dev-env.sh gen` di volume yang sudah berisi data membuat KEK dan password role baru yang tidak cocok dengan volume itu. Mengganti KEK membuat secret provider, secret webhook, dan secret TOTP yang sudah tersimpan tidak terbaca, karena tiap baris menyimpan `kek_id` (`kek-` ditambah 8 byte pertama SHA-256 KEK, `secret.rs` baris 227) dan hanya KEK yang sama yang membukanya. Untuk lingkungan yang sudah berjalan pakai `from-dir`, yang mempertahankan KEK, kunci HMAC, dan password role.
- **Dikerjakan juga:** `stty` yang dijalankan CLI mewarisi environment, jadi `env_clear` ditambahkan (`backend/crates/cli/src/lib.rs` baris 349); `SecretString` tidak mencetak nilai di `Debug`.

## 7. Risiko sisa yang diterima

- Nilai secret terlihat lewat `docker inspect` atau `podman inspect` (`Config.Env`) dan `/proc/<pid>/environ` oleh siapa pun yang punya akses engine atau host. ADR-0001 baris 620 sudah mengizinkan environment variable untuk secret infrastruktur; penjagaannya adalah akses host dan mode `0600` file env.
- Variabel `POOLROUTER_BOOTSTRAP_ADMIN_*` yang tertinggal tetap terlihat lewat `inspect` dan membuat job migrate mencetak WARN di setiap jalan sampai dihapus.
- Kata sandi platform admin pertama berada di file env sampai operator menghapusnya, dan dapat tercatat di riwayat deploy bila file env disalin (lihat langkah menyimpan salinan file env di runbook).

## Riwayat revisi

| Rev | Tanggal | Perubahan |
|---|---|---|
| 1 | 2026-11-18 | Versi pertama. Keputusan owner 2026-11-17, diimplementasikan di komit 611abe3. |
