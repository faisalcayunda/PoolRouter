# Panduan deploy PoolRouter untuk tim Infrastruktur

Panduan ini untuk engineer Infrastruktur atau DevOps yang men-deploy PoolRouter ke Kubernetes di staging dan produksi. Asumsinya: secret dari Vault masuk sebagai variabel environment biasa, dan akses dari luar lewat API Gateway Anda. Anda tidak membutuhkan akses superuser database. Aplikasi memakai satu login PostgreSQL yang memiliki databasenya sendiri.

Panduan ini ringkas dan berurutan. Rincian tiap langkah ada di [deploy.md](deploy.md), bagian "Serah terima deploy ke Infrastruktur (staging dan produksi)". Bila dua dokumen berbeda, deploy.md yang berlaku.

Repo ini belum memuat manifest Kubernetes (di `deploy/` hanya ada `compose/`). Manifest, jumlah replika, dan resource akhir Anda tetapkan sendiri. Nilai resource di `deploy/compose/compose.prod.yaml` hanya usulan.

## 1. Prasyarat

| Kebutuhan | Versi | Catatan |
|---|---|---|
| PostgreSQL | 17 | Server, bukan hanya klien. Login dan database dibuat Anda satu kali (langkah 2). |
| Redis | 7 | Dengan password. |
| RabbitMQ | 4 | Satu user dan satu vhost untuk PoolRouter. |
| Prometheus | bebas | Opsional. Bila `POOLROUTER_PROMETHEUS_URL` kosong, dashboard admin menjawab 503, jalur request inti tidak terpengaruh. |

Belum diputuskan (menunggu konfirmasi tim Infrastruktur): apakah ketiga layanan di atas memakai layanan managed yang sudah ada atau disediakan baru, nilai `POOLROUTER_DB_SSLMODE` final, standar TLS untuk Redis dan RabbitMQ, mekanisme injeksi secret di platform, dan host registry image. Panduan ini tidak menebak satu pun dari itu.

## 2. Database: satu login, tanpa superuser

Jalankan sekali. Bagian pertama dari sesi administrator server, bagian kedua dari login `poolrouter` sendiri. Aplikasi tidak pernah memegang akses administrator.

```sql
-- sebagai administrator server (superuser, atau akun dengan CREATEROLE dan CREATEDB):
CREATE ROLE poolrouter LOGIN PASSWORD '<dari Vault>'
  NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
-- hanya bila administrator bukan superuser:
GRANT poolrouter TO <admin> WITH SET TRUE;
CREATE DATABASE poolrouter OWNER poolrouter;
-- di database poolrouter (\c poolrouter): schema public harus milik poolrouter. PostgreSQL 15+ dengan template bawaan
-- sudah begitu (pemiliknya pg_database_owner), tetapi layanan managed atau template lain bisa berbeda:
ALTER SCHEMA public OWNER TO poolrouter;
-- opsional, sesudahnya: REVOKE poolrouter FROM <admin>;

-- lalu sebagai login poolrouter (pemilik), di database poolrouter:
REVOKE ALL ON DATABASE poolrouter FROM PUBLIC;
REVOKE ALL ON SCHEMA public FROM PUBLIC;
```

`CREATE DATABASE ... OWNER poolrouter` mensyaratkan pembuatnya boleh `SET ROLE poolrouter`. Di PostgreSQL 16 ke atas, akun dengan `CREATEROLE` yang membuat role hanya mendapat `ADMIN OPTION`, bukan hak `SET`, sehingga `GRANT ... WITH SET TRUE` diperlukan. Jalankan dua `REVOKE` terakhir sebagai `poolrouter` (pemilik): `REVOKE` oleh akun yang bukan pemilik hanya mengeluarkan WARNING dan tidak mencabut apa pun.

Periksa hasilnya:

```sql
SELECT datacl FROM pg_database WHERE datname = 'poolrouter';
```

Nilai `datacl` tidak boleh memuat entri yang diawali `=` (itu PUBLIC), misalnya `=Tc/poolrouter`. Bila entri itu masih ada, `REVOKE` tadi tidak berlaku.

Bila `migrate` gagal dengan `no schema has been selected to create in`, login `poolrouter` tidak punya hak `USAGE` pada schema `public` (biasanya karena schema itu milik akun lain dan hak `PUBLIC` sudah dicabut). Periksa dengan `SELECT pg_get_userbyid(nspowner), nspacl FROM pg_namespace WHERE nspname = 'public';`, lalu jalankan `ALTER SCHEMA public OWNER TO poolrouter;` sebagai administrator di database `poolrouter` dan ulangi `migrate`.

Dua setelan server wajib, supaya NIK tidak sampai ke log PostgreSQL lewat parameter statement. Pasang di `postgresql.conf` atau padanannya di platform Anda:

```
log_parameter_max_length = 0
log_parameter_max_length_on_error = 0
```

Hal lain yang perlu Anda ketahui:

- Migrasi memakai `CREATE EXTENSION btree_gist`. Ekstensi ini berstatus `trusted` sejak PostgreSQL 13, jadi pemilik database boleh membuatnya tanpa superuser.
- Password login ini sama dengan nilai `POOLROUTER_DB_PASSWORD` yang Anda taruh di Vault.
- Karena semua komponen berbagi satu akun, beberapa pembatasan hak per komponen hilang. Dampaknya dan alasannya ada di [ADR-0001 bagian 7.2](../adr/0001-arsitektur-poolrouter.md#72-role-database-dan-role-web-ui-a-01-contract) (amandemen 2026-11-19). Salah satu akibatnya dibahas di langkah 9.

## 3. Image

Ada tiga image. Digest yang sama dipromosikan dari staging ke produksi. Deploy selalu memakai digest, bukan tag.

| Image | Variabel di deploy.md | Dibangun dengan | Dipakai oleh |
|---|---|---|---|
| backend | `POOLROUTER_BACKEND_IMAGE` | `make image` | job `migrate`, `backend-webserver`, `backend-controller`, `backend-worker` |
| frontend | `POOLROUTER_FRONTEND_IMAGE` | `make image-frontend` | `frontend` |
| docs | `POOLROUTER_DOCS_IMAGE` | `make image-docs` | `docs` (opsional) |

Satu image backend dipakai empat komponen. Yang membedakan adalah perintahnya (`migrate`, `webserver`, `controller`, `worker`). Image backend tidak punya `ENTRYPOINT`, jadi di Kubernetes pilih komponen lewat `command`, misalnya `command: ["worker"]`. Image runtime (`debian:bookworm-slim`) tidak membawa `curl`, jadi probe memakai subcommand biner.

Host registry belum ditetapkan (tertunda konfirmasi). Tulis referensi image sebagai `<registry>/poolrouter-backend@sha256:<digest>` sampai host itu jelas, dan ambil digest dari hasil CI untuk commit yang sudah direview. Image berjalan sebagai user `10001`.

## 4. Variabel environment dan secret per komponen

Setiap komponen hanya boleh menerima variabelnya sendiri. Beberapa komponen menolak start bila menemukan variabel milik komponen lain (lihat catatan di bawah tabel).

Secret masuk sebagai variabel environment biasa ([ADR-0013](../adr/0013-secret-lewat-env-dan-admin-awal.md)). `<NAMA>_FILE` diterima sebagai cadangan untuk berkas yang dipasang. Mengisi `<NAMA>` dan `<NAMA>_FILE` sekaligus ditolak saat start.

| Variabel | migrate | webserver | controller | worker | frontend |
|---|---|---|---|---|---|
| `POOLROUTER_ENV` (`staging` atau `prod`) | ya | ya | ya | ya | ya |
| `POOLROUTER_DB_HOST`, `_PORT`, `_NAME` | ya | ya | ya | ya | |
| `POOLROUTER_DB_SSLMODE` | ya | ya | ya | ya | |
| `POOLROUTER_DB_USER`, `POOLROUTER_DB_PASSWORD` (secret) | ya | ya | ya | ya | |
| `POOLROUTER_REDIS_HOST`, `_PORT` | | ya | ya | ya | |
| `POOLROUTER_REDIS_PASSWORD` (secret) | | ya | ya | ya | |
| `POOLROUTER_RABBITMQ_HOST`, `_PORT`, `_VHOST`, `_USER` | | ya | ya | ya | |
| `POOLROUTER_RABBITMQ_PASSWORD` (secret) | | ya | ya | ya | |
| `POOLROUTER_KEK` (secret) | | ya | ya | ya | |
| `POOLROUTER_JWT_SIGNING_KEY` (secret) | | ya | | | |
| `POOLROUTER_NIK_HMAC_KEY` (secret) | | ya | | | |
| `POOLROUTER_IDEMPOTENCY_HMAC_KEY` (secret) | | ya | | | |
| `POOLROUTER_TOKEN_ISSUER`, `POOLROUTER_UI_ORIGIN` | | ya | | | |
| `POOLROUTER_API_ADDR` (`0.0.0.0:8081`) | | ya | | | |
| `POOLROUTER_ADMIN_API_ADDR` (`0.0.0.0:8082`) | | ya | | | |
| `POOLROUTER_ADMIN_ADDR` (`0.0.0.0:9090`, probe dan metrik) | | ya | | | |
| `POOLROUTER_ADMIN_API_UPSTREAM` (`<service webserver>:8082`, tanpa skema) | | | | | ya |
| `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME`, `_PASSWORD` | sementara | | | | |

Catatan:

- Compose memakai `POSTGRES_DB` dan `RABBITMQ_USER` di file env lalu memetakannya ke `POOLROUTER_DB_NAME` dan `POOLROUTER_RABBITMQ_USER`. Di Kubernetes, isi langsung nama `POOLROUTER_*` yang dibaca biner. `POSTGRES_USER` dan `POSTGRES_PASSWORD` di `prod.env.example` hanya untuk database bundel di Compose dan tidak dipakai di sini.
- Biner menolak start bila variabel wajib kosong atau nilai secret berawalan `GANTI-` (placeholder template). Nilai non-secret di template berawalan `ISI-` (misalnya `POOLROUTER_TOKEN_ISSUER`, `POOLROUTER_UI_ORIGIN`) juga harus Anda ganti.
- Listener API webserver bawaannya loopback, jadi di dalam pod harus diberi `0.0.0.0` seperti pada tabel supaya terjangkau dari Service dan dari frontend. Listener probe controller dan worker justru bawaannya `0.0.0.0:9090`, sehingga `/metrics` keduanya terjangkau dari jaringan pod. Pasang NetworkPolicy yang hanya mengizinkan Prometheus dan kubelet ke port itu. Hati-hati: `POOLROUTER_ADMIN_ADDR` (9090) adalah listener probe dan metrik, bukan admin API. Admin API ada di `POOLROUTER_ADMIN_API_ADDR` (8082).
- Hanya webserver yang boleh menerima `POOLROUTER_OIDC_CLIENT_SECRET` dan `POOLROUTER_OIDC_CLIENT_KEY`. Hanya job `migrate` yang boleh menerima `POOLROUTER_BOOTSTRAP_ADMIN_*`. `POOLROUTER_NIK_HMAC_KEY` hanya untuk webserver (dan worker bila jalur arsip menyala, yang harus tetap mati, lihat langkah 9). Komponen lain menolak start bila menemukannya, jadi jangan menyuntikkan satu secret ke semua pod.
- `POOLROUTER_MFA_WAJIB` sudah dihapus. Bila masih terisi dengan nilai apa pun, proses menolak start.
- Frontend memakai `POOLROUTER_ADMIN_API_UPSTREAM` sebagai tujuan proxy `/admin/v1/`. Bawaannya `backend-webserver:8082`, yaitu nama service Compose, jadi di Kubernetes ganti dengan nama Service webserver Anda.
- Opsional untuk webserver: `POOLROUTER_PROMETHEUS_URL`, `POOLROUTER_ADMIN_LOGIN_PASSWORD`, dan grup `POOLROUTER_OIDC_*` untuk SSO (kosong berarti SSO mati). Arti tiap variabel ada di `deploy/compose/env/prod.env.example` dan `backend/README.md` bagian "SSO (OIDC)".

Format nilai, supaya tidak rusak saat dirender:

| Secret | Format |
|---|---|
| `POOLROUTER_KEK` | 64 karakter hex (`openssl rand -hex 32`) atau base64 dari 32 byte |
| `POOLROUTER_JWT_SIGNING_KEY` | base64 dari PEM ed25519, satu token tanpa spasi (`openssl genpkey -algorithm ed25519 \| base64 \| tr -d '\n'`) |
| Kunci HMAC, password | hex (`openssl rand -hex 24`). Hindari `$`, `#`, spasi, dan tanda kutip |

Jangan ganti `POOLROUTER_KEK` pada database yang sudah berisi data. Secret provider, secret webhook, dan secret TOTP yang tersimpan tidak terbaca lagi dengan KEK lain. Detail: [Secret dan file env](deploy.md#secret-dan-file-env).

## 5. Migrasi skema: Job atau init container

Migrasi harus selesai sukses (exit 0) sebelum `backend-webserver`, `backend-controller`, `backend-worker`, dan `frontend` dinaikkan. Pilih salah satu:

- Job Kubernetes yang Anda tunggu sampai `Complete` sebelum membuat atau memperbarui Deployment lain. Ini pola yang kami anjurkan, karena kegagalan migrasi terjadi saat pod lama masih melayani.
- Init container dengan image dan perintah yang sama di tiap Deployment. Aman diulang, tetapi tiap pod menjalankannya.

Job `migrate` aman dijalankan berulang: migrasi yang sudah tercatat dilewati dan checksum dicek. Ia hanya butuh variabel database dan `POOLROUTER_ENV`, tidak butuh Redis atau RabbitMQ. Keluarannya, bila sukses:

```
migrate: skema mutakhir; N migrasi baru diterapkan (M dikenal)
```

Contoh ilustrasi saja (bukan manifest dari repo; sesuaikan nama, namespace, dan cara injeksi secret dengan platform Anda):

```yaml
# CONTOH. Bukan bagian repo.
apiVersion: batch/v1
kind: Job
metadata:
  name: poolrouter-migrate
spec:
  backoffLimit: 0
  template:
    spec:
      restartPolicy: Never
      containers:
        - name: migrate
          image: <registry>/poolrouter-backend@sha256:<digest>
          command: ["migrate"]
          # Variabel dari langkah 4, kolom migrate. Secret dari Vault.
```

Bila migrasi gagal, aplikasi tidak boleh dinaikkan. Baca log job, perbaiki penyebabnya, lalu jalankan ulang. Untuk kasus berkas migrasi tanpa transaksi yang berhenti di tengah (status `Dirty`), lihat [Upgrade](deploy.md#upgrade-staging-dan-prod).

## 6. Admin platform pertama

Pada deploy pertama, isi `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` hanya pada job `migrate`.

- Keduanya harus diisi berpasangan. Kata sandi minimal 15 karakter dan hanya hex atau alfanumerik.
- Job membuat admin hanya bila tabel `admin_user` masih kosong, lalu mencetak `migrate: platform_admin pertama ... dibuat`.
- Segera sesudah `migrate` pertama berhasil, hapus kedua variabel (dan entri Vault-nya), lalu login sebagai admin itu. Nilai yang tertinggal tetap terbaca lewat spesifikasi Job dan tidak dipakai lagi. Selama masih ada, setiap `migrate` mencetak WARN.
- Jangan menyuntikkan pasangan ini ke komponen lain. Webserver, controller, dan worker menolak start bila menemukannya.

TOTP bersifat opsional dan mati secara bawaan. Penjelasan lengkap: [Bootstrap admin dan pengguna](deploy.md#bootstrap-admin-dan-pengguna-backend-cli).

## 7. Probe kesehatan per komponen

Image runtime tidak membawa `curl`, jadi pakai probe `exec` dengan subcommand biner, bukan `curl`. Nilai acuan di Compose: interval 10 detik, timeout 3 detik, 5 kali gagal, masa tunggu awal 15 detik (5 detik untuk frontend). Sesuaikan dengan kebiasaan platform Anda.

| Komponen | Port | Probe | Catatan |
|---|---|---|---|
| `backend-webserver` | 8081 (API), 8082 (admin API), 9090 (probe dan metrik) | readinessProbe: exec `webserver healthcheck`. livenessProbe: httpGet `/healthz` di 9090 | `webserver healthcheck` memeriksa `/readyz` (termasuk dependensi) lewat loopback, jadi cocok sebagai readiness. `/healthz` tidak memeriksa dependensi. Listener 9090 juga menyajikan `/metrics`. Jangan diekspos lewat gateway. |
| `backend-controller` | | readinessProbe: exec `controller healthcheck` | Memeriksa `/readyz` termasuk dependensi. |
| `backend-worker` | | exec `worker liveness` | Liveness (`/healthz`), bukan readiness: gangguan Postgres atau Redis tidak menandainya gagal. Worker keluar sendiri dengan kode non-nol bila konsumen terputus lebih dari 90 detik, lalu `restartPolicy` menaikkannya lagi. Lihat [Liveness dan restart worker](deploy.md#liveness-dan-restart-worker-arc-226). |
| `frontend` | 8080 | HTTP GET `/` | |
| `docs` (opsional) | 8080 | HTTP GET `/docs/` | |
| job `migrate` | | exit 0 | |

Webserver, controller, dan worker membandingkan versi skema database dengan migrasi terbaru di image saat start. Bila database tertinggal atau tabel `_sqlx_migrations` tidak ada, proses berhenti dengan pesan `database schema is behind this binary` (webserver exit 2, controller dan worker exit 1). Ini penjaga yang disengaja: jalankan job `migrate`, lalu mulai ulang. Bila database tidak terjangkau, proses mencoba 10 kali dengan jeda 3 detik lalu berhenti dengan `cannot verify the database schema`, dan itu bukan galat skema. Bila database justru lebih baru dari image (setelah rollback image), proses hanya mencetak WARN dan lanjut.

## 8. Route API Gateway

Layanan tidak untuk publik. Pembatasan akses jaringan mengikuti kebijakan gateway Anda.

| Route | Tujuan | Catatan |
|---|---|---|
| Web UI admin, termasuk `/admin/v1` | Service `frontend`, port 8080 | Nginx di frontend sendiri yang mem-proxy `/admin/v1/` ke webserver port 8082. Gateway tidak perlu route terpisah ke 8082. Bila SSO aktif, callback `/admin/v1/auth/oidc/callback` ikut lewat route ini. |
| API downstream untuk aplikasi klien | Service `backend-webserver`, port 8081 | Buka setelah load test lulus ([rencana uji beban](../perf/rencana-uji-beban.md)). |
| Dokumentasi API, `/docs/` | Service `docs`, port 8080 | Opsional. Teruskan `/docs` apa adanya, tanpa strip prefix. Audiens dan aturan aksesnya berbeda dari Web UI admin, jadi buat route dan aturan terpisah. Lihat [Docs site](deploy.md#docs-site). |

Catatan gateway:

- Port 9090 (probe dan metrik) tidak perlu route.
- `POOLROUTER_ADMIN_IP_ALLOWLIST` di nginx hanya dibaca bila `POOLROUTER_ENV=poc`. Di staging dan produksi, pembatasan IP ada di gateway.
- Nginx di image `frontend` sendiri mengirim HSTS (`max-age=31536000; includeSubDomains`) bila `POOLROUTER_ENV=prod` (juga `poc`, tetapi tidak di staging). Di staging, pasang HSTS di gateway bila diperlukan. TLS di depan port 8080 masih menunggu keputusan tim Infrastruktur.
- Hostname yang dipakai gateway belum ditetapkan di panduan ini. Gunakan yang disepakati bersama tim PoolRouter.

## 9. Jalur arsip harus mati

Di staging dan produksi, jalur arsip log wajib mati. Jangan mengisi variabel `POOLROUTER_ARSIP_*` apa pun (bucket, endpoint, region, kredensial, KEK) dan jangan mengisi `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN`.

Alasannya: dengan satu akun database, tidak ada lagi hak database yang membatasi siapa boleh menghapus baris log online. Jalur arsip menolak start kecuali `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN=ya`. Kebijakannya, nilai itu hanya untuk dev dan CI. Biner tidak menolaknya di staging atau produksi (ia hanya membandingkan nilainya dengan `ya`), jadi larangan ini bergantung pada konfigurasi Anda. Selama semua variabel `POOLROUTER_ARSIP_*` kosong, jalur ini mati dan worker berjalan normal. Latar belakang: [ADR-0001 bagian 7.2](../adr/0001-arsitektur-poolrouter.md#72-role-database-dan-role-web-ui-a-01-contract) dan [arsip-log.md](arsip-log.md).

## 10. Prosedur upgrade

Urutan wajib: image baru, job `migrate`, baru roll komponen.

1. Catat digest yang sedang berjalan di setiap Deployment. Itu nilai untuk rollback.
2. Ganti referensi image backend (dan frontend atau docs bila berubah) ke digest baru dari hasil CI untuk commit yang sudah direview.
3. Jalankan job `migrate` dengan image backend baru. Tunggu `Complete`. Bila gagal, berhenti di sini: pod lama masih melayani.
4. Roll `backend-webserver`, `backend-controller`, `backend-worker`, lalu `frontend` dengan image baru.
5. Verifikasi: semua pod `Ready`, log `migrate` memuat `skema mutakhir`, dan Web UI terbuka.

Biner menolak start bila database tertinggal dari image (penjaga skema, langkah 7). Itu sebabnya `migrate` harus selesai lebih dulu dan tidak boleh dilewati.

Rollback: kembalikan digest ke nilai yang dicatat, lalu jalankan job `migrate` image lama. Rollback image tidak membatalkan migrasi skema. Migrasi dijaga kompatibel mundur, jadi image lama tetap berjalan di skema yang lebih baru. Bila rollback menyangkut rilis yang belum punya penjaga skema, ikuti [Upgrade, langkah 6](deploy.md#upgrade-staging-dan-prod) dan hubungi tim PoolRouter sebelum bertindak.

## 11. Setelah deploy

1. Login ke Web UI dengan admin pertama dan pastikan variabel `POOLROUTER_BOOTSTRAP_ADMIN_*` sudah dihapus.
2. Bila `docs` ikut dideploy, periksa `/docs/`, `/docs/api/enqueue-async`, dan `/docs/kode-error` (harus 200).
3. Jalankan load test ([rencana uji beban](../perf/rencana-uji-beban.md)) sebelum route API downstream dibuka untuk aplikasi klien.

## 12. Menunggu keputusan tim Infrastruktur

Daftar ini disalin dari deploy.md dan belum final:

- Layanan managed atau baru untuk PostgreSQL, Redis, dan RabbitMQ.
- Nilai `POOLROUTER_DB_SSLMODE` (nilai awal `require`; `verify-full` bila ada CA internal) dan standar TLS Redis dan RabbitMQ.
- Mekanisme secret di platform (Vault Agent, CSI, atau lainnya).
- Jumlah replika dan resource akhir.
- Route dan kebijakan akses API Gateway, termasuk `/docs`, dan TLS di depan port 8080.
- Host registry image.
