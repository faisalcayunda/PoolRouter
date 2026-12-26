## Ringkasan

Runbook ini menjelaskan cara menyalakan, memeriksa, mengupgrade, dan membersihkan stack PoolRouter untuk lingkungan `dev`, `staging`, dan `prod` memakai Docker Compose v2. Dev berjalan sebagai container Podman di mesin owner lewat provider P3 (`deploy/compose/bin/compose-provider`). Staging F0 adalah lane CI efemeral `staging-smoke` di runner `ubuntu-latest` (Docker Engine), bukan host persisten. `ENV=prod` dan `compose.prod.yaml` dipakai untuk lingkungan PoC BGN, dan produksi F1 berjalan di Kubernetes. Dasar keputusan ada di ADR-0001 §8.3 dan ADR-0009 (KB `products/poolrouter/adr/0009-definisi-f0-beres-dan-platform-staging.md`) serta kontrak env backend v1.

Tim Infrastruktur yang men-deploy ke Kubernetes: mulai dari [panduan-deploy-infra.md](panduan-deploy-infra.md) (ringkasan berurutan; rincian tetap di runbook ini).

- **Pemilik:** Tetsu (Platform & SRE), reviewer Huan
- **Tanggal:** 2026-11-03
- **Status:** Bagian 1 disetujui Huan @ `6ee9bb7`; staging F0 dan platform produksi mengikuti ADR-0009.

## Prasyarat

- Podman 5.0 atau lebih baru dengan `podman machine` yang sudah berjalan (di mesin owner: Podman 6.1.2). Podman dan machine disediakan owner; jangan dipasang, di-upgrade, atau diubah dari runbook ini.
- Tidak ada instalasi native. Jangan memasang `docker-compose`, `podman-compose`, atau Docker Engine di mesin owner. Provider Compose berjalan dari image `docker.io/library/docker:27-cli` yang di-pin dengan digest.
- Di staging F0 (`staging-smoke`) dan lingkungan PoC BGN (`ENV=prod`): Docker Engine 27 atau lebih baru dan Docker Compose 2.30 atau lebih baru. Lane staging memakai Docker Engine bawaan runner `ubuntu-latest`; tidak ada host persisten. Host PoC BGN ditetapkan di Gerbang PoC (ADR-0009 §2.4 P-1). Akses pull ke GHCR privat memakai token read-only yang disimpan di credential store engine (`docker login`), bukan di repo.
- Secret datang sebagai variabel environment dari satu file env di luar repo, mode `0600` (ADR-0013, `docs/adr/0013-secret-lewat-env-dan-admin-awal.md`). Tidak ada direktori secret lagi. Nilai password, KEK, dan kunci HMAC ditulis hex atau base64, tanpa spasi, `$`, `#`, atau tanda kutip, karena `--env-file` menginterpolasi `$`. Kunci JWT berupa base64 dari PEM satu baris. Isi file tidak pernah ditulis di issue, komentar, atau repo.
- `example.env` di akar repo adalah template lengkap untuk dev lokal (isinya identik dengan `deploy/compose/env/dev.env.example`, dijaga `make compose-lint`).
- Untuk lingkungan baru, `sh scripts/dev-env.sh gen <file env>` (atau `make dev-env OUT=<file di luar repositori>`) menulis file env lengkap dengan nilai acak dan mode `0600`, dan menolak menimpa file yang ada. Untuk lingkungan lama yang masih punya direktori secret, `sh scripts/dev-env.sh from-dir <direktori secret> <file env>` mengubahnya dengan nilai yang sama persis, sehingga password role di volume, KEK, dan kunci HMAC tetap berlaku. Jangan pakai `gen` di volume yang sudah berisi data: KEK dan password role baru tidak cocok dengan isi volume itu.
- Verifikasi mode file env sebelum `compose-up` (Linux: `stat -c '%a %n'`; macOS: `stat -f '%Lp %N'`):

  ```sh
  stat -f '%Lp %N' "$ENV_FILE"          # harus 600
  ```

  Isi file tidak ditampilkan. Jangan `cat` file env di terminal yang tercatat.
- File env lingkungan di luar repo. Template ada di `deploy/compose/env/<env>.env.example` (kunci secret berisi `GANTI-DI-HOST-PRODUKSI`). File sungguhan tidak di-commit. Dengan Vault, agen merender file env ini (atau berkas `<NAMA>_FILE`, bentuk cadangan yang diterima biner backend).

## Layout file

| Lokasi | Isi |
|---|---|
| `deploy/compose/compose.yaml` | Definisi dasar: profile `bundled-infra` (PostgreSQL 17, Redis 7, RabbitMQ 4, dan `db-bootstrap`), `migrate` (tanpa profile, ikut setiap `up`), `app` (backend, frontend), `docs` (opt-in, situs dokumentasi API); setiap service hanya menerima variabel secret miliknya |
| `deploy/compose/compose.dev.yaml` | Build dari source, mock Dukcapil (profile `mock`), seed sintetis, `POOLROUTER_DB_SSLMODE=disable` |
| `deploy/compose/compose.staging.yaml` | Image berdasarkan digest, `restart`, batas resource, rotasi log, mock (profile `mock`) |
| `deploy/compose/compose.prod.yaml` | Image berdasarkan digest, `restart`, batas resource, rotasi log, tiga service infra dengan limit yang sama dengan staging. Tidak ada mock |
| `deploy/compose/monitoring/` | `prometheus.yml` (target scrape), `aturan.yml` (aturan alert), `aturan_uji.yml` dan `uji-aturan.sh` (uji `promtool`). Hanya dipakai profile `monitoring` |
| `deploy/compose/env/*.env.example` | Template variabel tanpa nilai rahasia |
| `deploy/compose/bin/compose-provider` | Provider P3: Docker Compose v2 dari container, terhubung ke socket API Podman |
| `deploy/compose/lint/compose-lint.sh` | Penjaga V1 (fixture di `lint/fixtures/`, satu pelanggaran per fixture dan label `# expect:`) |
| `deploy/compose/test/dind.sh` | Harness DinD untuk bukti V3 (container Docker sementara) |
| `Makefile` | Satu-satunya entry point. Tidak ada perintah `podman compose` atau `docker compose` langsung di runbook |

## Perintah

Semua perintah dijalankan dari akar repo. Variabel:

- `ENV`: `dev`, `staging`, atau `prod` (default `dev`)
- `CONTAINER_ENGINE`: `podman` (default) atau `docker`
- `ENV_FILE`: path file env. Default `deploy/compose/env/<ENV>.env`. Untuk staging dan prod wajib diisi path di luar repo.
- `COMPOSE_PROFILES`: aturan per lingkungan:
  - `dev`: default `bundled-infra`.
  - `staging` dan `prod`: **wajib diisi eksplisit**. Untuk database bundled isi `bundled-infra`. Untuk endpoint managed isi profile yang benar-benar dipakai (tanpa `bundled-infra`), misalnya `app` setelah Bagian 2. `make` gagal di `check-env` bila nilainya kosong.
  - `migrate` tidak punya profile: ia ikut setiap `up` dan tidak perlu (dan tidak bisa) ditambahkan lewat `COMPOSE_PROFILES`. `db-bootstrap` ikut hanya bila `bundled-infra` aktif.
  - **Profile hanya berlaku bila sampai ke Compose.** `make` meneruskannya sebagai `--profile bundled-infra`. Menjalankan `podman compose ... up` langsung (mis. dengan awalan di `~/.poolrouter-dev/compose-prefix`) **tanpa** `--profile bundled-infra` tidak menaikkan `db-bootstrap`, juga tidak menunggunya: `migrate` menyatakan `db-bootstrap` sebagai `depends_on ... required: false`, dan service di profile yang tidak aktif dilewati tanpa pesan. `COMPOSE_PROFILES=bundled-infra` di environment shell juga tidak membantu pada `podman compose` dengan `compose-provider` (dicoba: `db-bootstrap` tetap tidak naik): provider berjalan di container dan tidak mewarisi environment shell, jadi yang sampai hanya argumen baris perintah dan isi file `--env-file`. Dengan profile aktif, `up` menjalankan ulang `db-bootstrap` walau container lamanya sudah `Exited (0)` dan `compose-migrate` terpisah tidak mengubah itu (dicoba 2026-11-18 di proyek sekali pakai: `run --rm migrate` dengan profile meninggalkan `db-bootstrap` `Exited (0)`, `up -d migrate` dengan profile menjalankannya lagi, tanpa profile tidak). Pakai `make compose-up` atau `sh ~/.poolrouter-dev/mk.sh compose-up`, atau tambahkan `--profile bundled-infra` ke awalan compose.
- `EXTRA_COMPOSE_FILES`: override tambahan, misalnya label harness uji.

### Memeriksa konfigurasi (wajib sebelum up)

```sh
make compose-config ENV=<env> ENV_FILE=<file env yang akan dipakai>
```

Perintah ini merender file Compose dengan **file env yang akan dipakai**, bukan template. Gagal jika ada variabel wajib yang kosong. Jalankan sebelum setiap `compose-up`. `compose-lint` adalah pemeriksaan terpisah yang merender dari template `env/*.env.example`; ia tidak memeriksa nilai di file env Anda.

### Menyalakan

```sh
make compose-up ENV=dev ENV_FILE=deploy/compose/env/dev.env CONTAINER_ENGINE=podman
```

`compose-up` menjalankan `up -d --wait`, jadi perintah ini selesai hanya setelah service yang punya healthcheck berstatus `healthy`, atau gagal dengan exit code 1.

Urutan lengkap dev:

1. `make compose-config` (lihat di atas).
2. `make compose-up` (profile `bundled-infra`). Tunggu sampai ketiga service infra `healthy`.
3. Volume baru: tidak ada langkah tambahan. `make compose-up` (langkah 2) sudah menaikkan infra, lalu `db-bootstrap` (membuat satu login `POOLROUTER_DB_USER` dengan password `POOLROUTER_DB_PASSWORD` dari file env, dan menyerahkan database kepadanya; memakai superuser `POSTGRES_USER`/`POSTGRES_PASSWORD`), lalu `migrate` (skema, sebagai login yang sama dengan aplikasi), dan service aplikasi baru dibuat setelah `migrate` selesai dengan exit 0 (`depends_on: condition: service_completed_successfully`). Kedua job aman diulang (lihat Migrasi skema). `compose-bootstrap` dan `compose-migrate` tetap ada untuk menjalankan satu job saja; `make compose-first-run` (hanya `ENV=dev`) menjalankan keduanya tanpa app. Perlu `POSTGRES_PASSWORD` dan `POOLROUTER_DB_PASSWORD` di file env pada setiap `up` (compose merender seluruh file, jadi keduanya wajib ada walau database managed).
4. `make compose-seed` (hanya dev). MFA diaktifkan pengguna sendiri (lihat Bootstrap admin dan pengguna).
5. Service aplikasi (profile `app`): `make compose-up COMPOSE_PROFILES=bundled-infra,app` (atau profile yang dipakai lingkungan itu). Image backend dan frontend dibangun lebih dulu dengan `make image image-frontend`.

### Memeriksa

```sh
make compose-ps ENV=dev ENV_FILE=deploy/compose/env/dev.env
make compose-logs ENV=dev ENV_FILE=deploy/compose/env/dev.env
```

Healthcheck bawaan:

- `postgres`: `pg_isready` terhadap `POSTGRES_USER` dan `POSTGRES_DB`
- `redis`: `redis-cli ping` dengan `REDISCLI_AUTH` dari `POOLROUTER_REDIS_PASSWORD` (tidak lewat argumen)
- `rabbitmq`: `rabbitmq-diagnostics -q ping`
- `backend-webserver`: `webserver healthcheck` (probe lokal lewat subcommand binary, ADR-0001 §11.2). Subcommand ini ada di lingkup SHAA-175 (Flik). Sampai ada di image, service ini tidak akan `healthy`. Probe TCP tidak dipakai: image runtime (`debian:bookworm-slim`) tidak punya `nc` atau `curl`, dan menambahkannya berarti memasukkan alat yang harus dicabut lagi. `backend-controller`: `controller healthcheck` (`/readyz`). `backend-worker`: `worker liveness` (`/healthz`), lihat bagian berikut.
- `frontend`: `wget` ke port 8080 di dalam container. Verifikasi pada Bagian 2 bahwa image nginx-unprivileged memiliki `wget`.

### Liveness dan restart worker (ARC-226)

Docker Compose tidak me-restart container yang berstatus `unhealthy`. Jadi healthcheck saja tidak memulihkan worker yang consumer-nya tidak pernah tersambung ke broker (mis. 406 `PRECONDITION_FAILED` atau izin vhost ditolak, ADR-0004 §4.3 W3). Mekanismenya tiga lapis:

1. `/healthz` worker gagal (503) bila ada loop consumer yang terputus lebih dari 90 detik (`TOLERANSI_LIVENESS`). Tanpa loop terdaftar (belum ada upstream pool) worker tetap hidup. Gangguan PostgreSQL atau Redis tidak mempengaruhi `/healthz`, hanya `/readyz` (ADR-0001 §5a.9).
2. Healthcheck Compose `backend-worker` memanggil `worker liveness` (GET `/healthz`), bukan `worker healthcheck` (GET `/readyz`). Hasilnya terlihat di `compose-ps`.
3. Pemulihan: worker mengawasi status yang sama tiap 5 detik. Saat liveness gagal ia log `worker: liveness gagal, keluar agar di-restart orkestrator`, menghentikan consumer (handler berjalan selesai dan di-ack), lalu keluar dengan kode 1. Bila drain melewati 30 detik, proses keluar paksa dengan kode 1. Kebijakan `restart` menyalakannya lagi: `on-failure` di `compose.yaml` (dev), `unless-stopped` di `compose.staging.yaml` dan `compose.prod.yaml`. Waktu dari putus sampai restart kira-kira 90 sampai 100 detik, ditambah waktu drain.

Kubernetes (F1): manifest belum ada di repo (lihat bagian Lingkungan). Saat ditulis, container worker memakai `livenessProbe` `httpGet` `/healthz` port 9090 (`periodSeconds: 10`, `failureThreshold: 3`) dan `readinessProbe` `/readyz`. Toleransi 90 detik sudah ada di aplikasi, jadi probe tidak perlu menambah `initialDelaySeconds` besar. Pengawas proses di atas ikut berlaku: kubelet me-restart container yang keluar non-nol.

Uji manual (dev, butuh stack `app` sudah naik dan minimal satu upstream pool aktif):

```sh
make compose-ps ENV=dev ENV_FILE=deploy/compose/env/dev.env CONTAINER_ENGINE=podman
# 1. Catat waktu start worker.
W=$(podman ps -q --filter label=com.docker.compose.service=backend-worker)
podman inspect -f '{{.State.StartedAt}}' "$W"
# 2. Putus broker: stop rabbitmq (atau cabut izin vhost role worker).
podman stop "$(podman ps -q --filter label=com.docker.compose.service=rabbitmq)"
# 3. Tunggu lebih dari 100 detik, lalu baca log dan waktu start lagi.
make compose-logs ENV=dev ENV_FILE=deploy/compose/env/dev.env CONTAINER_ENGINE=podman
```

Hasil yang diharapkan: log worker memuat `liveness gagal, keluar agar di-restart orkestrator`, lalu container start ulang (`StartedAt` berubah; di Docker `docker inspect -f '{{.RestartCount}}'` naik). Setelah `rabbitmq` dinyalakan lagi, worker tersambung dan `worker liveness` kembali sukses. Pemeriksaan probe saja: `podman exec "$W" worker liveness; echo $?` (0 sehat, 1 mati atau tidak terjangkau). Uji otomatis yang ada: `liveness_at_membaca_healthz_bukan_readyz` (`poolrouter-core`) dan `tunggu_mati_baru_selesai_setelah_liveness_gagal` (`poolrouter-worker`).

### Prometheus opsional (profile `monitoring`)

Dashboard (`getDashboard`) membaca angka dari Prometheus dengan kueri PromQL tetap. Compose menyediakan Prometheus bawaan di profile `monitoring`, hanya untuk dev dan uji. Profile ini tidak ikut `bundled-infra`; tambahkan eksplisit:

```sh
make compose-up ENV=dev COMPOSE_PROFILES=bundled-infra,app,monitoring
```

Service `prometheus` menyalin `/metrics` di port probe (9090 di jaringan Compose) milik `backend-webserver`, `backend-worker`, dan `backend-controller`, lalu mengevaluasi `deploy/compose/monitoring/aturan.yml`. Retensi 15 hari. Variabel yang terkait:

| Variabel | Arti |
|---|---|
| `POOLROUTER_PROMETHEUS_URL` | Alamat Prometheus yang dibaca admin API. Di dev, `dev.env.example` mengisinya `http://prometheus:9090`. Kosong atau tidak diisi berarti dashboard tidak punya sumber. Dibaca `backend-webserver`. |
| `POOLROUTER_PROMETHEUS_BIND_ADDR` | Alamat bind host untuk UI Prometheus bawaan, default `127.0.0.1`. Terpisah dari `POOLROUTER_BIND_ADDR` karena UI dan API Prometheus tidak punya autentikasi. Port host default 9091 (`POOLROUTER_PROMETHEUS_PORT`). |

Bila `POOLROUTER_PROMETHEUS_URL` kosong, Prometheus mati, tidak terjangkau, atau menjawab lebih dari 2 detik, `getDashboard` menjawab 503 `service_unavailable` dengan `Retry-After: 5`, dan UI menampilkan data tidak tersedia. Itu perilaku yang disengaja: dashboard tidak pernah menampilkan nol sebagai pengganti. Jalur request inti tidak bergantung pada Prometheus.

Ambang alert diubah admin di layar `/alert` (operasi `listAlertThresholds` dan `updateAlertThreshold`). Perubahan hanya mengubah angka yang dibaca aturan lewat gauge `poolrouter_ambang_alert`, setelah siklus controller leader berikutnya (10 detik) dan evaluasi aturan berikutnya. Build ini tidak punya kanal notifikasi dan tidak ada Alertmanager: alert terlihat di UI Prometheus bawaan. Metrik, dasbor, dan alert `PoolRouterSemuaAkunTerbuka` untuk rute multi akun dijelaskan di `docs/runbook/pemantauan.md`. Aturan membaca gauge job controller hanya dari instance yang melapor `poolrouter_controller_leader` 1 (lihat `docs/runbook/dlq.md`, bagian Metrik); join itu mengandalkan `instance` berbeda per replika, jadi `prometheus.yml` perlu satu target per replika bila controller lebih dari satu.

Di staging dan prod, Prometheus adalah pekerjaan Platform dan SRE (ADR-0006 bagian 7). Template env staging dan prod menyimpan `POOLROUTER_PROMETHEUS_URL` kosong sampai mereka menetapkan alamatnya; `prometheus.yml` dan `aturan.yml` boleh dipakai sebagai acuan, bukan sebagai deployment. Aturan diuji `promtool` oleh `make compose-lint`.

### Upgrade (staging dan prod)

Deploy selalu memakai digest, bukan tag.

1. **Catat digest yang sedang berjalan sebelum upgrade.** Simpan salinan file env dengan tanggal di direktori `0700`, di luar repo:

   ```sh
   install -d -m 0700 "$HOME/poolrouter-env-history"
   cp "$ENV_FILE" "$HOME/poolrouter-env-history/<env>-$(date +%Y%m%d%H%M%S).env"
   ```

   Ini sumber nilai rollback. Tanpa salinan ini, langkah rollback tidak punya nilai "sebelumnya" untuk dikembalikan.
2. Ubah baris `POOLROUTER_BACKEND_IMAGE`, `POOLROUTER_FRONTEND_IMAGE`, dan image lain di file env ke `ghcr.io/faisalcayunda/poolrouter-<nama>@sha256:<digest>`. Digest berasal dari hasil CI untuk commit yang sudah di-review (tag `sha-<12 hex>` atau `vX.Y.Z`).
3. `make compose-config ENV=<env> ENV_FILE=<file>`. Wajib lulus. Ini memeriksa file env yang akan dipakai.
4a. (Dianjurkan di upgrade) `make compose-migrate ENV=<env> ENV_FILE=<file>`. Menerapkan skema dengan image baru sementara container lama masih jalan; kalau gagal, aplikasi lama tidak tersentuh. Migrasi harus kompatibel mundur (lihat Rollback), jadi biner lama tetap jalan di skema baru.
4. `make compose-up ENV=<env> ENV_FILE=<file>`. Urutannya otomatis: infra `healthy`, `db-bootstrap` (hanya `bundled-infra`), `migrate`, lalu service aplikasi dibuat ulang dengan image baru. Karena `-d`, galat `migrate` dan WARN ADR-0013 hanya terlihat di `make compose-logs` (service `migrate`), bukan di terminal. `db-bootstrap` juga menerapkan password role dari file env di setiap `up`: nilai yang tidak berubah tidak mengubah apa pun, nilai yang Anda ganti di file env ikut terpasang (itu jalur rotasi password).
5. Pastikan `migrate` selesai: `make compose-ps` menunjukkan `migrate` `Exited (0)` dan `make compose-logs` memuat `migrate: skema mutakhir; N migrasi baru diterapkan (M dikenal)`. Tidak ada lagi urutan manual "migrasi dulu atau sesudah"; rilis yang menambah kolom yang dibaca biner baru (mis. `20261120000001_admin_user_ganti_password_wajib`) aman karena `migrate` selalu lebih dulu dari service aplikasi. Rollback skemanya ada di `backend/db/rollback/` (satu berkas `.down.sql` per migrasi). `migrate` tidak menyentuh role, password role, atau kepemilikan database, jadi aman untuk staging dan PoC `ENV=prod`.
   - **Jika `migrate` gagal** (exit non-nol, mis. checksum berkas berubah, galat SQL, database belum tersambung): `compose-up` berhenti dengan galat dan service aplikasi tidak menyala. Di deploy baru service itu tidak pernah dibuat. Di upgrade, service yang konfigurasinya berubah (image baru) sudah dihentikan dan dibuat ulang dalam status `Created`, tidak dinyalakan (diuji di Podman dengan provider repo ini), jadi aplikasi mati sampai `migrate` berhasil. Untuk menghindarinya jalankan `make compose-migrate` lebih dulu (langkah 4a): kegagalan migrasi lalu terjadi saat container lama masih melayani. Baca `make compose-logs`, perbaiki penyebabnya (migrasi biasa dibatalkan transaksinya; untuk berkas `-- no-transaction` yang gagal di tengah jalan, sqlx meninggalkan baris `success = false` di `_sqlx_migrations` dan `migrate` menolak jalan lagi dengan galat `Dirty`, jadi periksa tabel itu dan jalankan berkas `.down.sql`-nya sebelum mengulang), lalu jalankan `make compose-up` lagi. Jangan memaksa service aplikasi naik dengan `--no-deps` untuk image yang punya penjaga skema; ia menolak start juga.
   - **Database managed (tanpa superuser):** jangan isi `bundled-infra` di `COMPOSE_PROFILES`. Maka `db-bootstrap` tidak ikut `up` dan `migrate` tidak menunggunya. Login dan database dibuat Infrastruktur satu kali (SQL persisnya di "Serah terima deploy ke Infrastruktur", bagian "Database"); passwordnya harus sama dengan `POOLROUTER_DB_PASSWORD` di file env. Sesudah itu `compose-up` menjalankan `migrate` di setiap `up`, dengan `POOLROUTER_DB_HOST`/`PORT` managed. `migrate` tidak menunggu database managed siap: bila belum tersambung ia exit non-nol dan `up` gagal, ulangi saat database siap.
6. **Rollback:** kembalikan baris digest ke nilai dari salinan langkah 1, lalu jalankan `compose-up` lagi (`migrate` image lama berjalan dulu). Digest lama tetap ada di registry karena tag `sha-*` disimpan sesuai retensi ADR-0001 Addendum §7.
   - **Rollback image tidak membatalkan migrasi skema.** Migrasi harus kompatibel mundur (kolom atau tabel baru tidak dibaca image lama), atau punya langkah down sendiri yang direview sebelum deploy. Tanpa salah satunya, jangan rollback image setelah migrasi berjalan; eskalasi ke Huan.
   - **Rollback `20261128000001_f2_k20_pindah_akun` (K-20 memindahkan request, ADR-0014 D14): kode dulu, skema sesudahnya.** Worker memanggil `fn_upstream_bisa_pindah` pada gerbang dispatch, dan admin API membaca `akan_dipindah` serta `jumlah_dipindah` dari fungsi K-20. Menjalankan `backend/db/rollback/20261128000001_f2_k20_pindah_akun.down.sql` (yang membuang fungsi itu, mengembalikan dua fungsi K-20 ke dua angka, dan membuang kolom `audit_konfigurasi.jumlah_dipindah`) selagi worker atau webserver baru masih jalan membuat setiap pesan dispatch gagal dan setiap pratinjau atau aksi K-20 upstream pool galat. Urutannya: kembalikan digest image controller, worker, dan webserver ke versi sebelum migrasi, pastikan ketiganya sudah naik, baru jalankan rollback SQL. Rollback SQL ditolak selama ada baris audit dengan `jumlah_dipindah` terisi; override `SET poolrouter.izinkan_hapus_data_f2 = 'ya'` hanya sesudah persetujuan owner dan membuang angka itu. Request yang sudah dipindah tetap `queued`; sesudah rollback gerbang kembali ke aturan F0 dan penyapu menutupnya bila akun terakhirnya nonaktif.
   - **Basis data lebih baru dari image** (rollback sesudah migrasi) diizinkan: `migrate` mengabaikan versi yang tidak ia kenal (checksum versi yang ia kenal tetap dicek), dan penjaga skema di webserver, controller, dan worker mencetak WARN `database schema is ahead of this binary` lalu lanjut. Itu sah hanya karena aturan di atas (migrasi kompatibel mundur).
   - **Rollback ke image yang belum punya penjaga ini** (rilis sebelum `migrate` ikut `up`): `migrate` lamanya menolak database yang lebih baru (`VersionMissing`), jadi `up` biasa gagal. Lewati job dengan `make compose-up ENV=<env> ENV_FILE=<file> COMPOSE_UP_FLAGS=--no-deps COMPOSE_UP_SERVICES="backend-webserver backend-controller backend-worker frontend"`.

### Migrasi skema

```sh
make compose-migrate ENV=<env> ENV_FILE=<file>
```

Target ini menjalankan `run --rm migrate` sendirian (sejak `migrate` ikut setiap `up`, ini untuk memeriksa hasilnya sebelum menaikkan app), memakai `CONTAINER_ENGINE` yang sama dengan target lain. Hanya untuk `bundled-infra` (dev dan uji), `make compose-bootstrap` (service `db-bootstrap`, `backend/db/bootstrap.sh`) memakai superuser Postgres bundel (`POSTGRES_PASSWORD`) untuk membuat satu login `POOLROUTER_DB_USER` bila belum ada, mengganti passwordnya dari `POOLROUTER_DB_PASSWORD`, menyerahkan database kepadanya, dan mencabut hak `PUBLIC`. Ia ikut setiap `up` dan aman diulang. Di staging dan prod target ini **tidak** dipakai: login dan database dibuat Infrastruktur (bagian "Database" di bawah), tanpa superuser untuk aplikasi. Service `migrate` menjalankan biner `migrate` di image backend (ARC-254) sebagai login yang sama dengan aplikasi: ia menerapkan `backend/migrations/` yang disematkan saat build, mencatatnya di `_sqlx_migrations`, dan aman diulang (migrasi yang sudah tercatat dilewati, checksum dicek). Ia mencetak `migrate: skema mutakhir; N migrasi baru diterapkan (M dikenal)`, jadi N = 0 berarti tidak ada yang berubah. Basis data yang pernah dimigrasi manual lewat psql tidak punya `_sqlx_migrations`; tandai dulu sebelum menjalankan `migrate`. Urutan terhadap `bundled-infra`: `migrate` menunggu `postgres` `healthy` dan `db-bootstrap` selesai (`required: false`, jadi dilewati bila profile tidak aktif).

**Penjaga skema di biner.** Untuk deploy tanpa Compose, webserver, controller, dan worker membaca `SELECT max(version) FROM _sqlx_migrations WHERE success` saat start (role masing-masing; hak `SELECT` diberikan migrasi `20261122000001_skema_versi_dapat_dibaca`) dan membandingkannya dengan migrasi terbaru yang tertanam di image (`backend/crates/core/src/skema.rs`). Tertinggal atau tabelnya tidak ada: proses berhenti dengan satu galat `database schema is behind this binary: expected migration <versi image>, found <versi basis data | none recorded | no _sqlx_migrations table | _sqlx_migrations not readable by this role>; run the migrate job (make compose-migrate) and start again` (webserver exit 2, controller dan worker exit 1). Lebih baru dari image: WARN dan lanjut (lihat Rollback). Basis data belum terjangkau: dicoba 10 kali, jeda 3 detik, lalu berhenti dengan `cannot verify the database schema ... database unreachable`; ini bukan galat skema. Akibatnya webserver tidak lagi naik tanpa Postgres dengan `/readyz` melaporkan gangguan: ia menunggu sampai 30 detik lalu keluar, dan kebijakan `restart` yang menaikkannya lagi.

### Bootstrap admin dan pengguna (backend-cli)

Image backend memuat `backend-cli` di `/usr/local/bin`, sama dengan `webserver`, `controller`, `worker`, dan `migrate` (ADR-0003 §3.6c, ARC-236). Cara utama di Compose adalah service `backend-cli` (profile `cli`, ARC-237): perintah sekali jalan lewat `compose run --rm`, bukan `up`. Service ini hanya menerima `POOLROUTER_DB_*`, password role `pr_admin_api`, dan `POOLROUTER_OIDC_ISSUER` (bukan secret; `pengguna tautkan-sso` menulis nama issuer di tautan); di dev ia juga satu-satunya yang menerima `POOLROUTER_SEED_PASSWORD`. Secret klien OIDC (`POOLROUTER_OIDC_CLIENT_SECRET`, `POOLROUTER_OIDC_CLIENT_KEY`, juga bentuk `_FILE`-nya) ditolak `backend-cli` saat start. Jalankan setelah `compose-up`, `compose-bootstrap` (volume baru), dan `compose-migrate`; platform admin pertama hanya sah saat tabel pengguna masih kosong.

**Platform admin pertama dari environment.** Selain `backend-cli bootstrap`, job `migrate` membuat platform admin pertama dari `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` di file env (diisi berpasangan; kata sandi minimal 15 karakter). Kata sandi itu harus hex atau alfanumerik saja: tanpa `$`, `#`, spasi, atau tanda kutip, karena `--env-file` mengubah karakter itu dan kata sandi yang tersimpan jadi berbeda dari yang diketik. Job menolak kata sandi seperti itu saat start (pesannya hanya menyebut nama variabel). Job ini membuatnya hanya bila tabel `admin_user` masih kosong dan mencetak `migrate: platform_admin pertama ... dibuat`.

**Dev:** `sh scripts/dev-env.sh gen` mengisi `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME=admin` dan kata sandi acak (hex, 15 karakter atau lebih), jadi login pertama langsung bisa tanpa `seed`. Di file env dev lokal pasangan ini boleh tetap ada; WARN di log `migrate` pada setiap `up` sesudahnya wajar. `from-dir` mengosongkan pasangan itu (direktori secret lama tidak punya sumbernya). **Staging dan prod, wajib sesudah `migrate` pertama yang berhasil (dari `compose-up` atau `compose-migrate`):** hapus `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` dari file env saat itu juga, jangan ditunda, lalu login sebagai admin itu. Kata sandi awal yang tertinggal di file env tetap terbaca oleh siapa pun yang membaca file itu dan terlihat lewat `inspect` job `migrate`, padahal tidak dipakai lagi. MFA (TOTP) opsional dan mati secara bawaan: aktifkan sendiri dari pengaturan akun bila perlu. Hanya job `migrate` yang boleh menerima variabel ini: komponen lain (webserver, controller, worker, `backend-cli`) menolak start bila `POOLROUTER_BOOTSTRAP_ADMIN_*` atau `POOLROUTER_DB_OWNER_PASSWORD` ada di lingkungannya. Bila sudah ada akun admin (aktif atau tidak), tidak ada yang dibuat dan job mencetak ke stderr `migrate: WARN: POOLROUTER_BOOTSTRAP_ADMIN_USERNAME and POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD are still set, but admin accounts already exist, so the bootstrap variables are not used. REMOVE them from the env file now: a leftover first-admin password stays readable.` dengan exit 0. WARN itu muncul di setiap `up` (log service `migrate`) dan `compose-migrate` sampai kedua variabel dihapus (ADR-0013, `backend/crates/cli/src/bin/migrate.rs`).

Dev: `make compose-seed ENV=dev ENV_FILE=<file>` menjalankan `seed pengguna` lalu `seed dukcapil`.

**MFA pengguna.** MFA TOTP tidak wajib untuk peran apa pun (ADR-0011, `docs/adr/0011-mfa-opsional-dan-sso-admin.md`), dan `POOLROUTER_MFA_WAJIB` sudah dihapus: bila env file masih mengisinya dengan nilai apa pun, proses menolak start, jadi hapus barisnya. Pengguna login dengan kata sandi (atau SSO), lalu mengaktifkan TOTP sendiri dari halaman pengaturan akun. Tidak ada lagi kode pendaftaran dari platform admin dan tidak ada langkah `mfa kode-daftar` setelah `seed pengguna`.

**Reset MFA pengguna.** Bila pengguna kehilangan perangkat TOTP dan kode pemulihannya, platform admin lain mereset lewat `backend-cli`:

```sh
<awalan compose> --profile cli run --rm backend-cli mfa reset \
  --username <target> --oleh <platform admin lain> --alasan "<alasan, rujukan tiket>"
```

`--oleh` wajib platform admin aktif yang berbeda dari `--username`, dan `--alasan` wajib. Dalam satu transaksi perintah ini menghapus data MFA, kode pemulihan, dan semua sesi target, lalu menulis baris audit `reset_mfa`; targetnya harus punya MFA (bila tidak, perintah gagal). Tidak ada kode yang diterbitkan: target login dengan kata sandi, lalu mendaftar ulang sendiri dari pengaturan akun.

**Peringatan pembatas login.** Pembatas login per username (5 pemeriksaan per 15 menit) dipakai bersama oleh login, langkah kode, dan verifikasi step-up, dan slotnya dicadangkan sebelum kata sandi atau kode diperiksa. Siapa pun yang tahu sebuah username bisa mengunci akun itu selama 15 menit dengan 5 percobaan gagal, dan selama terkunci admin tersebut juga tidak bisa memverifikasi kode untuk ke-24 operasi sensitif (ADR-0011 butir 6). Ini desain yang diterima dari review keamanan, bukan gangguan; pulihnya otomatis setelah jendela berakhir, dan tidak ada perintah CLI untuk membuka kunci lebih awal.

Perintah lain memakai bentuk yang sama dengan baris `compose-seed` di Makefile. Makefile belum punya target generik untuk perintah selain seed, jadi ambil awalan `compose -p ... --env-file ...` dari keluaran `make -n compose-seed ENV=<env> ENV_FILE=<file>`, lalu ganti perintah akhirnya:

```sh
<awalan compose> --profile cli run --rm backend-cli --help
<awalan compose> --profile cli run --rm backend-cli bootstrap \
  --username <admin> --alasan "<alasan 10-500 karakter, rujukan BA>"
```

Password diminta dari TTY (dua kali, tanpa echo); tanpa TTY, tambahkan `-T` dan kirim satu baris lewat stdin. Password tidak pernah lewat argumen.

`exec` di container backend tetap mungkin karena binarinya ada di image, mis. untuk investigasi di container yang sedang berjalan, **kecuali** di container webserver atau worker: container itu memegang `POOLROUTER_NIK_HMAC_KEY` (dan webserver secret klien OIDC), dan `backend-cli` menolak start bila melihatnya. Untuk bootstrap dan seed tetap pakai service `backend-cli`: konfigurasinya paling sempit dan satu-satunya yang menerima password seed. Akses `exec` ke container dibatasi untuk petugas infrastruktur.

Bukti image memuat CLI: `make image test-image-cli IMAGE=localhost/poolrouter-backend:dev` (membangun image, lalu menjalankan `backend-cli --help` di dalamnya). Workflow `backend-image` menjalankan pemeriksaan yang sama pada image hasil build Buildah sebelum push. `make test` di `backend/` memeriksa Containerfile secara statis.

### SSO (OIDC)

Login admin lewat SSO bersifat opsional dan hanya untuk webserver (ADR-0011, arti tiap variabel di `backend/README.md` bagian "SSO (OIDC)"). `POOLROUTER_OIDC_ISSUER` kosong berarti SSO mati dan variabel `POOLROUTER_OIDC_*` lain diabaikan. Start webserver dan `/readyz` tidak menghubungi IdP, jadi IdP yang mati hanya membuat tombol SSO berujung ke `/login?sso=tidak_tersedia`.

1. **Daftarkan client di IdP** (Platform, per lingkungan): confidential client dengan grant `authorization_code`, redirect URI persis `<POOLROUTER_UI_ORIGIN>/admin/v1/auth/oidc/callback`, scope `openid`, dan metode autentikasi token yang cocok dengan `POOLROUTER_OIDC_AUTH_METHOD`. Catat string issuer persis seperti di dokumen discovery, termasuk garis miring penutup, karena klaim `iss` dibandingkan apa adanya. Daftar permintaan lengkap ada di `docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md`.
2. **Isi variabel di file env.** Wajib: `POOLROUTER_OIDC_ISSUER`, `POOLROUTER_OIDC_CLIENT_ID`, dan kredensialnya (`POOLROUTER_OIDC_CLIENT_SECRET` untuk `client_secret_post` dan `client_secret_basic`; `POOLROUTER_OIDC_CLIENT_KEY` untuk `private_key_jwt`, `POOLROUTER_OIDC_CLIENT_KEY_ID` opsional). Nilai dulu, `<NAMA>_FILE` sebagai cadangan (ADR-0013). Opsional: `POOLROUTER_OIDC_AUTH_METHOD`, `_SCOPE`, `_ID_TOKEN_ALGS`, `_MFA_CLAIM` (`<klaim> contains|equals <nilai>`), `_CA_FILE` (berkas CA di dalam container; Compose tidak memasangnya, pasang lewat file override). `POOLROUTER_OIDC_SUBJECT_CLAIM` harus klaim yang tidak bisa diubah pengguna (bawaan `sub`); `email`, `preferred_username`, `name`, `nickname`, dan `phone_number` membuat webserver menolak start. `https` wajib untuk issuer, kecuali `POOLROUTER_ENV` `dev` atau `ci`.
3. **Buka egress** dari webserver ke host issuer, port 443 (ADR-0002, bagian egress). Hanya webserver yang membutuhkannya.
4. **Tautkan akun.** Tidak ada pembuatan atau penautan otomatis. Buat akun dan beri peran dulu, lalu tautkan ke `sub` di IdP lewat `backend-cli`, **bukan lewat `exec` ke container webserver**: konfigurasi `backend-cli` paling sempit dan sudah menerima `POOLROUTER_OIDC_ISSUER`, yang dibutuhkan perintah ini untuk menulis nama issuer di tautan. Tanpa issuer di lingkungan CLI, perintah gagal.

   ```sh
   <awalan compose> --profile cli run --rm backend-cli pengguna tautkan-sso \
     --username <akun> --subjek <sub di IdP> --oleh <platform admin> --alasan "<alasan>"
   ```

   Pemilik akun juga bisa menautkan sendiri dari halaman keamanan: kata sandi diketik ulang dan, bila ia punya TOTP, kode yang segar. `pengguna lepas-sso` melepas tautan dan mencabut semua sesi akun itu (melepas tautan adalah jawaban atas identitas IdP yang bocor, jadi sesi yang sudah dibuka lewat identitas itu ikut berakhir).
5. **Ingress di depan nginx UI (PoC, prod).** Pembatas per alamat IP pada `oidc/mulai` dan `oidc/callback` (60 permintaan per menit per IP) membaca `X-Real-IP`, dan nginx UI mengisinya dari `$remote_addr`. Bila ada ingress atau load balancer di depannya tanpa `set_real_ip_from`, semua permintaan tampak berasal dari satu alamat dan batas itu menjadi global: satu kantor yang login bersamaan bisa menghabiskannya untuk semua orang. Atur `set_real_ip_from` (dan `real_ip_header`) untuk alamat ingress di konfigurasi nginx (komentar di `frontend/deploy/default.conf.template` menyebut aturan kepercayaan ini).
6. Nginx UI sengaja mematikan log akses untuk `/admin/v1/auth/oidc/callback` karena `code` dan `state` ada di query string. Jangan menambahkan log yang memuat query path itu di lapisan lain (ingress, WAF).

**IdP tiruan untuk uji lokal (hanya dev).** Profil Compose `sso-mock` menaikkan `mock-oidc` (`navikt/mock-oauth2-server`, ada di `deploy/compose/compose.dev.yaml`, tidak ada di staging atau prod). Mock membentuk issuer dari header `Host`, jadi peramban dan container webserver harus memakai nama yang sama:

```sh
echo '127.0.0.1 mock-oidc' | sudo tee -a /etc/hosts
# di file env dev:
#   POOLROUTER_OIDC_ISSUER=http://mock-oidc:18082/default
#   POOLROUTER_OIDC_CLIENT_ID=poolrouter-admin
#   POOLROUTER_OIDC_CLIENT_SECRET=mock-oidc-secret-hanya-dev
COMPOSE_PROFILES=bundled-infra,sso-mock make compose-up ENV=dev ENV_FILE=<file>
```

Layar login mock meminta username, yang menjadi `sub`; tautkan akun seed ke nama itu dengan `pengguna tautkan-sso` di atas. Mock tidak memeriksa secret klien dan membuat kunci baru di setiap start. Contoh lengkap: `backend/README.md`.

### Membersihkan

Dua kasus berbeda. Jangan campur.

**(a) Resource run agent (berlabel `arctiva.issue`).** Dihapus setelah setiap run agent, lalu dicek kosong dengan filter yang sama:

```sh
podman rm -f -v --filter label=arctiva.issue=<ARC-n>
podman volume prune -f --filter label=arctiva.issue=<ARC-n>
podman network prune -f --filter label=arctiva.issue=<ARC-n>

podman ps -a --filter label=arctiva.issue=<ARC-n>
podman volume ls --filter label=arctiva.issue=<ARC-n>
podman network ls --filter label=arctiva.issue=<ARC-n>
```

Ketiga perintah terakhir harus tidak menampilkan apa pun.

**(b) Volume stack dev owner (tidak berlabel `arctiva.issue`).** Ini data milik owner. Hanya dihapus atas keputusan owner, dengan perintah eksplisit per nama volume:

```sh
make compose-down ENV=dev ENV_FILE=deploy/compose/env/dev.env
# Hanya atas keputusan owner, satu per satu:
podman volume rm poolrouter-dev_pg_data
podman volume rm poolrouter-dev_redis_data
podman volume rm poolrouter-dev_rabbitmq_data
```

`compose-down` menghentikan dan menghapus container dan network, tetapi volume tetap ada. Jangan menjalankan `podman system prune`, `podman system reset`, atau `podman machine stop|rm|reset`.

### Compose lint (V1)

```sh
make compose-lint
```

Perintah ini menjalankan self-test (setiap fixture harus gagal dengan labelnya), merender `compose config` untuk dev, staging, dan prod dari template, lalu memeriksa:

- pola terlarang (ADR-0001 Addendum §5): `container_name`, `userns_mode`, opsi volume `U` di posisi mana pun, `privileged`, `cap_add` di service selain `postgres` dan `redis`, `network_mode: host`, `include`, `extends`, `develop`, `watch`, deploy mode Swarm, driver logging selain `json-file`, dan lain-lain
- image wajib berdigest di semua mode. `localhost/` hanya di dev (build lokal)
- tidak ada lagi aturan "password owner hanya di `migrate`": satu akun database dipakai semua service
- kunci secret di compose wajib berisi `${...}`, tidak pernah nilai literal
- `build:` tidak boleh di staging dan prod
- `mock-dukcapil` dan seed sintetis tidak boleh ada di render prod
- Containerfile: tanpa `HEALTHCHECK`, `SHELL`, `ONBUILD`, directive `# syntax`, flag BuildKit (`--link`, `--parents`, `--exclude`), `FROM` tanpa digest, dan user akhir harus `10001:10001`. `.dockerignore` wajib ada di sebelah setiap Containerfile

Exit code 0 berarti lulus. Hasil render disimpan di `deploy/compose/lint/.render/` (diabaikan git).

### Harness DinD (V3)

```sh
make compose-test-dind ARC_ISSUE=ARC-<n> ENV_FILE=<file env di luar repo>
```

Harness menjalankan `docker:27-dind` dengan `--privileged` sebagai container sementara berlabel `arctiva.issue`, lalu menaikkan stack `bundled-infra` lewat klien Compose di container CLI. Smoke test sama dengan V2: `psql`, `redis-cli`, dan `rabbitmq-diagnostics`. Lulus jika semua service healthy dan ketiga smoke test exit 0. Di akhir run, harness menghapus stack di dalam DinD dan memeriksa tiga perintah pembersihan (a) di atas.

Jika DinD tidak bisa berjalan di Podman rootless, catat kegagalannya di komentar issue. Bukti V4 di GitHub Actions menggantikan V3 (fallback ADR-0001 Addendum §8).

## Secret dan file env

- Secret dibaca dari variabel environment, dari satu file env di luar repo (mode `0600`) yang dipakai lewat `--env-file`. Compose memberi tiap service hanya variabel miliknya lewat `environment: NAMA: ${NAMA:?...}`; blok `secrets:`, `/run/secrets` dan `POOLROUTER_SECRETS_DIR` tidak dipakai lagi (ADR-0013). Jangan mengganti pola ini dengan `env_file:` per service: itu mengirim semua secret ke semua container dan melanggar aturan `compose-lint` (V1).
- Biner backend menerima `<NAMA>_FILE` sebagai cadangan (mount berkas Kubernetes atau Vault Agent). Mengisi `<NAMA>` dan `<NAMA>_FILE` sekaligus ditolak saat start. CR dan LF di ujung dibuang untuk kedua bentuk.
- Provider P3 hanya bisa membaca file env yang berada di path yang dipasang ke container provider (lewat `POOLROUTER_EXTRA_MOUNTS`, dipasang read-only). Makefile mengatur ini otomatis dari direktori `ENV_FILE`; tidak ada mount direktori secret.
- Cara password masuk ke image pihak ketiga, tanpa argv:
  - Redis: `REDISCLI_AUTH` dari `POOLROUTER_REDIS_PASSWORD`; `printf` bawaan shell menulis config `requirepass` ke `/tmp/redis.conf` (tmpfs), lalu `redis-server` membacanya. Healthcheck `redis-cli` membaca `REDISCLI_AUTH` juga.
  - RabbitMQ 4: `RABBITMQ_DEFAULT_PASS` dari `POOLROUTER_RABBITMQ_PASSWORD` (versi 4 menolak `*_FILE`).
  - Postgres: `POSTGRES_PASSWORD` (dukungan resmi). `db-bootstrap` memakai `PGPASSWORD` dari variabel yang sama, plus `POOLROUTER_DB_USER` dan `POOLROUTER_DB_PASSWORD` untuk satu akun database.
- Nilai secret terlihat lewat `docker inspect` / `podman inspect` (`Config.Env`) dan `/proc/<pid>/environ` oleh siapa pun yang punya akses engine atau host. Ini risiko yang diterima (ADR-0013, ADR-0001 baris 620); penjagaannya adalah akses host dan mode `0600` file env.
- **`*_DEFAULT_PASS` dan `POSTGRES_PASSWORD` hanya berlaku saat volume pertama kali diinisialisasi.** Mengubah nilai di file env tanpa langkah tambahan tidak mengubah password di database atau RabbitMQ yang sudah ada. Untuk role aplikasi, `make compose-bootstrap` menerapkan password dari file env (`ALTER ROLE`).
- **KEK jangan diganti pada volume yang sudah berisi data.** Secret provider, secret webhook, dan secret TOTP tersimpan dengan `kek_id` dan tidak terbaca lagi dengan KEK lain. KEK di environment berupa 64 karakter hex atau base64 32 byte; bentuk 32 byte mentah hanya lewat `POOLROUTER_KEK_FILE`.
- **KEK arsip (`POOLROUTER_ARSIP_KEK`) bukan `POOLROUTER_KEK` dan sama kerasnya.** Ia membungkus kunci data tiap objek arsip log; kehilangan atau penggantiannya membuat objek yang sudah ditulis tidak bisa dibuka lagi, dan rotasinya belum dibangun. Jalur arsip (bucket, kredensial, KEK, `POOLROUTER_NIK_HMAC_KEY` untuk worker) mati selama semua `POOLROUTER_ARSIP_*` kosong; cara menyalakannya ada di `docs/runbook/arsip-log.md`. `POOLROUTER_NIK_HMAC_KEY` kini dibaca webserver (baris audit dan permintaan restore) dan, bila jalur arsip menyala, worker; kuncinya paling sedikit 32 byte dan mengganti nilainya membuat HMAC lama tidak cocok lagi.
- **Rotasi password:** ubah nilainya di file env, lalu ubah password di sisi service (`ALTER ROLE` atau `rabbitmqctl change_password`) lewat sesi interaktif yang tidak merekam riwayat shell. Password tidak boleh ditaruh di argv (`psql -c "... '<password>'"`), di file migrasi, atau di komentar. Rotasi yang mengikuti pola ini dicatat di issue tanpa nilainya.
- Batasan format: nilai `POOLROUTER_REDIS_PASSWORD` ditulis dalam tanda kutip ganda di config Redis. Gunakan karakter hex atau alfanumerik. Karakter `"` dan `\` tidak didukung. Di file env, hindari juga `$`, spasi, dan `#`.
- Dilarang: menulis nilai secret di repo, issue, komentar, compose (kunci secret harus `${NAMA}`, `compose-lint` menolak nilai literal), build arg, atau argumen perintah.

## Gerbang deploy

- **Lingkungan PoC BGN (`ENV=prod`):** `make compose-up` hanya dijalankan setelah ada issue yang menyebut host PoC BGN dan approval Huan, serta host itu disetujui. Tanpa keduanya, jangan jalankan perintah apa pun di host PoC. Lane `staging-smoke` tidak lewat gerbang ini: ia berjalan di runner CI dan stack-nya dihapus di akhir job. Deploy produksi F1 tetap G3 (CEO).
- Dev di mesin owner tidak butuh gerbang ini.

## Lingkungan: staging F0, PoC BGN, dan produksi F1

Staging F0 adalah lane CI efemeral `staging-smoke` (ADR-0009 §2.2). Runner `ubuntu-latest` menyediakan Docker Engine dan Compose yang memenuhi prasyarat di atas; image ditarik dari GHCR berdasarkan digest, profile `mock` aktif, dan tidak ada `build:`. Secret dibuat acak per run, stack dihapus di akhir job, tidak ada port publik, dan tidak ada data asli. Nilai yang dicetak lane ini (latensi, throughput) berlabel relatif, bukan angka absolut.

`prod` di repo ini berarti lingkungan PoC BGN, bukan produksi (ADR-0009 §2.3). `ENV=prod` dan `compose.prod.yaml` menyalakan Compose di Docker Engine host PoC dengan image berdigest dan tanpa mock. Nama `prod` dipertahankan supaya Makefile, `compose-lint`, fixture, dan workflow tidak berubah.

Produksi F1 berjalan di Kubernetes (PRD §10, ADR-0001 §8.3). Manifest, lane staging F1, dan ADR infrastruktur produksi masuk F1, sebelum G3.

Bagian ini belum final. Keputusan berikut menunggu owner dan ADR infrastruktur lingkungan PoC BGN:

- Host PoC BGN dan arsitektur CPU (asumsi `linux/amd64`, Q-A2).
- Bundled atau managed PostgreSQL, Redis, dan RabbitMQ (`POOLROUTER_DB_HOST`, `POOLROUTER_REDIS_HOST`, `POOLROUTER_RABBITMQ_HOST` kosong di template prod). Nilai `POOLROUTER_DB_SSLMODE` ditetapkan bersama ADR hosting PostgreSQL (ARC-211). Template memakai `require` sebagai placeholder.
- Reverse proxy atau load balancer di depan port 8080, serta TLS.
- Registry mirror BGN untuk lingkungan PoC BGN (digest disalin dengan `skopeo copy --preserve-digests`).
- Restart setelah reboot host dan rotasi log di Docker rootful (sudah diatur di compose; verifikasi di host PoC).

## Serah terima deploy ke Infrastruktur (staging dan produksi)

Bagian ini merangkum apa yang diminta dari tim Infrastructure / DevOps untuk men-deploy PoolRouter ke staging dan produksi (URL yang diharapkan `poolrouter-internal.example.com`, hanya internal). Rincian tiap langkah ada di bagian lain runbook ini; nilai rahasia diserahkan lewat kanal rahasia, tidak lewat tiket atau email.

**Komponen**

| Komponen | Peran | Port (di jaringan container) | Health check |
|---|---|---|---|
| `backend-webserver` | API downstream (`POOLROUTER_API_ADDR`, 8081) dan listener `/admin/v1` untuk Web UI (`POOLROUTER_ADMIN_API_ADDR`, 8082); probe dan metrik di 9090 | 8081, 8082, 9090 | `webserver healthcheck` (subcommand biner, memeriksa `/readyz` di listener probe lewat loopback). Image runtime (`debian:bookworm-slim`) tidak membawa `curl`, jadi pakai subcommand biner, bukan `curl` |
| `backend-controller` | Proses controller backend (pool controller dan webhook, akun database yang sama) | | `controller healthcheck` |
| `backend-worker` | Konsumen antrean | | `worker liveness` (`/healthz`; keluar non-nol bila konsumen terputus lebih dari 90 detik, lihat "Liveness dan restart worker") |
| `frontend` | Web UI admin (nginx); mem-proxy `/admin/v1/` ke listener 8082 | 8080 | HTTP GET `/` di 8080 |
| job `migrate` | Migrasi skema, lalu membuat platform admin pertama bila `admin_user` kosong. Ikut setiap `up` (aman diulang) dan selesai (exit 0) sebelum komponen backend dan frontend naik | | exit 0 |
| `docs` (opsional, profile `docs`) | Situs dokumentasi API downstream untuk tim aplikasi klien (nginx, statis). Image sendiri, terpisah dari `frontend`; tidak memuat rahasia dan tidak bergantung pada komponen lain. Lihat "Docs site" | 8080 (path `/docs/`) | HTTP GET `/docs/` di 8080 |

**Dependensi:** PostgreSQL 17, Redis 7, RabbitMQ 4. Layanan managed yang sudah ada atau disediakan baru **belum diputuskan** (menunggu konfirmasi Infrastruktur); template `prod.env.example` mengosongkan `POOLROUTER_DB_HOST`, `POOLROUTER_REDIS_HOST`, `POOLROUTER_RABBITMQ_HOST` sampai itu jelas. Database managed tanpa superuser: login dan database dibuat Infrastruktur (bagian "Database" di bawah), jangan isi `bundled-infra`.

**Database (satu akun, tanpa superuser).** Infrastruktur membuat **satu** login dan **satu** database yang dimilikinya, dari sesi administrator server (bukan dari aplikasi). Tidak ada role lain dan tidak ada akses superuser untuk aplikasi:

```sql
-- sebagai administrator server (superuser, atau akun dengan CREATEROLE dan CREATEDB):
CREATE ROLE poolrouter LOGIN PASSWORD '<dari kanal rahasia>'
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

`CREATE DATABASE ... OWNER poolrouter` mensyaratkan pembuatnya boleh `SET ROLE poolrouter`. Di PostgreSQL 16 ke atas, akun dengan `CREATEROLE` yang membuat role hanya mendapat `ADMIN OPTION`, bukan hak `SET`, sehingga `GRANT ... WITH SET TRUE` diperlukan. Jalankan dua `REVOKE` terakhir sebagai `poolrouter` (pemilik): `REVOKE` oleh akun yang bukan pemilik hanya mengeluarkan WARNING dan tidak mencabut apa pun. Periksa hasilnya:

```sql
SELECT datacl FROM pg_database WHERE datname = 'poolrouter';
```

`datacl` tidak boleh memuat entri yang diawali `=` (itu PUBLIC), misalnya `=Tc/poolrouter`. Bila ada, `REVOKE` tadi tidak berlaku.

Bila `migrate` gagal dengan `no schema has been selected to create in`, login `poolrouter` tidak punya hak `USAGE` pada schema `public` (biasanya karena schema itu milik akun lain dan hak `PUBLIC` sudah dicabut). Periksa dengan `SELECT pg_get_userbyid(nspowner), nspacl FROM pg_namespace WHERE nspname = 'public';`, lalu jalankan `ALTER SCHEMA public OWNER TO poolrouter;` sebagai administrator di database `poolrouter` dan ulangi `migrate`.

Nilai `POOLROUTER_DB_USER` (`poolrouter`), `POOLROUTER_DB_NAME`, dan `POOLROUTER_DB_PASSWORD` diisi ke file env. Migrasi memakai `CREATE EXTENSION btree_gist`, ekstensi yang `trusted` sejak PostgreSQL 13, jadi pemilik database boleh membuatnya tanpa superuser. Setelan server (`postgresql.conf` atau setara; NIK tidak boleh sampai ke log Postgres lewat parameter statement):

```
log_parameter_max_length = 0
log_parameter_max_length_on_error = 0
```

Job `migrate` berjalan sebagai login yang sama, sebelum aplikasi naik, di setiap `up`. Konsekuensinya (hak per komponen hilang, jalur arsip harus mati di staging dan prod): ADR-0001 §7.2, amandemen 2026-11-19. Jangan mengisi `POOLROUTER_ARSIP_*` atau `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN` di staging dan prod.

**Koneksi aman:** koneksi ke PostgreSQL memakai TLS. `POOLROUTER_DB_SSLMODE=require` adalah nilai awal dan perlu dikonfirmasi terhadap standar PostgreSQL di infrastruktur (mis. `verify-full` bila ada CA internal). Standar untuk Redis dan RabbitMQ (TLS, akun, vhost) mengikuti Infrastruktur.

**Secret:** datang sebagai variabel environment biasa (ADR-0013), bukan lagi berkas per nama. Daftar kunci ada di `deploy/compose/env/prod.env.example` dan `example.env`. Platform yang memakai mounted secret (Kubernetes, Vault Agent) boleh memakai `<NAMA>_FILE` sebagai cadangan, tetapi satu secret tidak boleh diberikan dalam dua bentuk sekaligus (backend menolak start). Lihat "Secret dan file env".

**Akses:** layanan tidak untuk publik. Endpoint admin dibatasi autentikasi (kata sandi, SSO OIDC opsional, TOTP opsional), dan pembatasan akses di jaringan mengikuti kebijakan API Gateway Infrastruktur. Route gateway yang perlu dibuat: Web UI dan `/admin/v1` lewat `frontend` (8080), API downstream untuk aplikasi klien (listener 8081 webserver) setelah load test, dan dokumentasi API untuk tim klien lewat `docs` (8080): route `/docs` diteruskan apa adanya, tanpa strip prefix, ke image `docs` (audiens dan pembatasan aksesnya berbeda dari Web UI admin, jadi route dan aturan akses dibuat terpisah). Daftar IP admin di nginx (`POOLROUTER_ADMIN_IP_ALLOWLIST`) hanya dibaca bila `POOLROUTER_ENV=poc`; untuk lingkungan lain pembatasan IP ada di gateway.

**Resource dan replika:** `deploy/compose/compose.prod.yaml` dan `env/prod.env.example` memuat batas resource dan daftar variabel sebagai usulan. Jumlah replika dan resource akhir mengikuti saran Infrastruktur.

**Admin pertama:** isi `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `_PASSWORD` (hex atau alfanumerik, 15 karakter atau lebih) hanya untuk job `migrate`, lalu hapus keduanya dari file env segera setelah `migrate` pertama yang berhasil (lihat "Bootstrap admin dan pengguna"). SSO (`POOLROUTER_OIDC_*`) opsional; kosong berarti mati dan login memakai kata sandi.

**Rollback:** kembalikan digest image ke nilai sebelumnya (langkah 6 di "Upgrade"). Rollback tidak membatalkan migrasi skema, jadi migrasi dijaga kompatibel mundur.

**Setelah deploy:** jalankan load test (`docs/perf/rencana-uji-beban.md`) sebelum layanan dibuka untuk aplikasi klien.

**Image:** tiga image dibangun dan dipromosikan dengan digest yang sama dari staging ke produksi: backend (`make image`), `frontend` (`make image-frontend`), dan `docs` (`make image-docs`, hanya bila dokumentasi API ikut dideploy). Variabelnya `POOLROUTER_BACKEND_IMAGE`, `POOLROUTER_FRONTEND_IMAGE`, `POOLROUTER_DOCS_IMAGE` di file env; port host docs `POOLROUTER_DOCS_PORT` (3999) dan `POOLROUTER_DOCS_BIND_ADDR` (127.0.0.1).

**Menunggu keputusan Infrastruktur:** managed atau baru untuk tiga dependensi; nilai `POOLROUTER_DB_SSLMODE` dan standar TLS Redis dan RabbitMQ; mekanisme secret di platform; resource dan jumlah replika; route dan kebijakan akses API Gateway (termasuk `/docs`); TLS di depan port 8080.

## Docs site

Situs dokumentasi API downstream (`docs-site/`, Docusaurus) untuk tim aplikasi klien (MPM, LKS, SIPHR, dan sejenisnya): panduan, referensi enam operasi dan satu webhook yang dibangkitkan dari `backend/openapi/downstream-api.yaml`, dan halaman kode error dari `docs/masalah.md`. Tanpa admin API dan tanpa rahasia. Backend tidak menyajikan OpenAPI lewat HTTP, jadi situs ini satu-satunya jalur dokumentasinya.

- **Image:** `make image-docs` (dari akar repo; `CONTAINER_ENGINE=podman|docker`, `CONTAINER_LABEL=arctiva.issue=ARC-<n>` opsional, `IMAGE_TAG`). Hasilnya `localhost/poolrouter-docs:<tag>`, sekitar 74 MB. Konteks build adalah akar repo karena build membaca kontrak dan `docs/masalah.md`; `docs-site/.dockerignore` membatasinya ke berkas yang dipakai (Podman lewat `--ignorefile`, Docker lewat `docs-site/Containerfile.dockerignore`, symlink ke berkas itu; jalur Docker belum diuji, hanya Podman). Base image (Node dan nginx-unprivileged) sama dan di-pin dengan digest yang sama seperti image frontend. Belum ada job CI untuk image ini; digest staging dan produksi sementara diambil dari build manual.
- **Path:** situs disajikan di bawah `/docs/` (`poolrouter-internal.example.com/docs`). `baseUrl` terkunci saat build lewat `DOCS_BASE_URL` (bawaan `/docs/`, harus berbentuk `/path/`; `/` ditolak image ini) dan `DOCS_SITE_URL` (bawaan `https://poolrouter-internal.example.com`, hanya untuk canonical dan sitemap). Karena itu satu image dipromosikan apa adanya dari staging ke produksi. Gateway meneruskan `/docs` tanpa strip prefix; permintaan ke `/docs` dialihkan ke `/docs/` dengan redirect relatif (tanpa host dan port container), dan `/` di container dialihkan ke `/docs/`. Path lain: 404. Mengubah path berarti membangun ulang (`make image-docs DOCS_BASE_URL=/dokumentasi/`) dan menyesuaikan healthcheck Compose, yang memeriksa `/docs/` secara tetap.
- **Runtime:** nginx-unprivileged di port 8080, user 10001, root filesystem read-only (tmpfs `/tmp`, `/var/cache/nginx`, `/var/run`), `cap_drop: ALL`. Header: CSP (script hanya `'self'` dan hash sha256 script inline hasil build; `style-src` memakai `'unsafe-inline'` karena atribut `style` dari React), `nosniff`, `Referrer-Policy: no-referrer`, `Permissions-Policy`. HSTS dipasang gateway yang mengakhiri TLS. Healthcheck memakai `wget` ke `http://127.0.0.1:8080/docs/` (ada di image alpine; Containerfile tidak memakai `HEALTHCHECK`).
- **Compose:** service `docs` di profile `docs` (opt-in; tidak ikut `up` biasa): `COMPOSE_PROFILES=bundled-infra,docs make compose-up ENV=dev`, atau naikkan satu service saja: `COMPOSE_PROFILES=bundled-infra,docs make compose-up COMPOSE_UP_SERVICES=docs`. Isi `POOLROUTER_DOCS_IMAGE` di file env (dev: `localhost/poolrouter-docs:dev`; staging dan produksi: digest). Compose menginterpolasi seluruh file walau profile mati, jadi variabel ini tidak wajib untuk `compose-config`; tanpa nilai, image-nya menjadi nama penanda `isi-poolrouter-docs-image-di-file-env.invalid` yang tidak bisa di-pull, jadi memakai profile `docs` gagal dengan nama itu (perilaku ini dari desain compose, belum dicoba). Akses lokal: `http://127.0.0.1:${POOLROUTER_DOCS_PORT:-3999}/docs/`. Port 3999 bisa bentrok dengan `pnpm start` yang sedang jalan; ganti `POOLROUTER_DOCS_PORT`.
- **Tanpa Compose:** `podman run --rm --read-only --tmpfs /tmp --tmpfs /var/cache/nginx --tmpfs /var/run --cap-drop ALL -p 127.0.0.1:3999:8080 localhost/poolrouter-docs:dev`.
- **Pengembangan:** `pnpm start` dan `pnpm build` di `docs-site/` memakai `baseUrl` `/` (variabel `DOCS_BASE_URL` kosong). `pnpm test` di `docs-site/` adalah gate-nya; ujinya tidak dijalankan di dalam build image karena sebagian membaca `frontend/`.
- **Pemeriksaan sesudah deploy:** `curl -s -o /dev/null -w '%{http_code}' <host>/docs/`, `/docs/api/enqueue-async`, `/docs/kode-error` harus 200, dan berkas di `/docs/assets/...` yang disebut halaman beranda harus 200.

## Batasan saat ini

- Image backend (`make image`), frontend (`make image-frontend`), docs (`make image-docs`), dan mock Dukcapil (`perf/mock-dukcapil/Containerfile`) bisa dibangun lokal; healthcheck backend memakai subcommand `webserver|controller|worker healthcheck/liveness` yang sudah ada di image. Profile `app` dan `mock` tinggal dinyalakan setelah `compose-migrate`.
- `compose-bootstrap` (login dan kepemilikan database, hanya dev) dan `compose-migrate` (skema) tetap dua target untuk menjalankan satu job saja; `compose-up` menjalankan keduanya otomatis sebelum app (bootstrap hanya dengan `bundled-infra`). `make compose-first-run` menggabungkan keduanya tanpa app, hanya untuk `ENV=dev`. `compose run backend-cli` (mis. `compose-seed`) ikut menjalankan `migrate` bila belum jalan; keduanya aman diulang.
- Service `backend-cli` (ADR-0003 §3.6c, role `ADMIN_API`) ada di profile `cli` dan dijalankan sekali lewat `compose run --rm`, bukan lewat `up`. Di dev, `make compose-seed ENV=dev` menjalankan `seed pengguna` lalu `seed dukcapil` (ARC-237), sesudah `compose-migrate`. Image backend harus dibangun ulang agar memuat `backend-cli`.
- Nama variabel `POOLROUTER_DB_*`, `POOLROUTER_REDIS_*`, dan `POOLROUTER_RABBITMQ_*` mengikuti kontrak env backend v1 (final, Shu). Perubahannya hanya lewat revisi kontrak.
- Job CI V4 (`compose-portability`) diserahkan ke Tessai.

## Rujukan

- ADR-0001 Addendum A (`docs/adr/0001-addendum-a-deploy-engine-agnostic.md` setelah masuk main; sampai saat itu lampiran di ARC-190)
- Kontrak env backend PoolRouter v1 (lampiran SHAA-207; final, Shu)
- SHAA-207 (sub-issue K2), ARC-190 (induk K-38)
- `arctiva-playbook` bagian 6, `shaal-eng-standards` bagian 8
