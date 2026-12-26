# Panduan dev lokal PoolRouter

Panduan ini menjelaskan cara menjalankan seluruh stack PoolRouter di mesin Anda: menyiapkan file env, membangun image, menaikkan Compose, mengisi data sintetis, membuka konsol admin, menjalankan uji, dan mengatur ulang database. Semua perintah dijalankan dari akar repo.

Rujukan yang lebih rinci ada di `docs/runbook/deploy.md` (Compose untuk semua lingkungan), `docs/runbook/backend-toolchain.md` (gate backend), dan `docs/runbook/docker-lane.md` (gate lewat Docker).

## Prasyarat

- Container engine: Podman atau Docker. Makefile menerima `CONTAINER_ENGINE=podman` (bawaan) atau `CONTAINER_ENGINE=docker`. Runbook repo hanya menguji jalur dev dengan Podman 5.0 atau lebih baru dan `podman machine` yang sudah berjalan. Jalur Docker untuk Compose dev belum dicoba di runbook mana pun.
- Jangan memasang `docker-compose` atau `podman-compose`. Provider Compose berjalan dari container (`deploy/compose/bin/compose-provider`).
- `openssl` di PATH, dipakai `scripts/dev-env.sh` untuk membuat nilai acak.
- Tidak perlu memasang Rust atau Node di host. Gate backend dan frontend berjalan di container dengan image yang di-pin: Rust 1.99.1 (`backend/rust-toolchain.toml`) dan Node 24.22.2 (`frontend/.nvmrc`). Pengecualiannya jalur `RUNNER=native` dan `FRONTEND_RUNNER=local`, yang memakai toolchain host.
- Podman dengan VM kecil (2 CPU, sekitar 3,7 GiB) hanya muat satu build Rust dalam satu waktu. Makefile sudah memakai `JOBS=1` untuk build image backend. Jangan menjalankan dua build berat bersamaan.

## 1. Membuat file env

File env berisi secret, jadi harus berada di luar repo. Buat dengan skrip, jangan disalin dan diisi tangan.

```sh
sh scripts/dev-env.sh gen <direktori di luar repo>/dev.env
```

Perilaku skrip:

- File ditulis dengan mode 0600.
- Skrip menolak menimpa file yang sudah ada dan menolak path di dalam repo.
- Semua secret diisi nilai acak: password database, Redis, RabbitMQ, KEK, kunci JWT, kunci HMAC, dan password seed. Skrip tidak mencetak nilainya.
- Admin pertama ikut dibuat: `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME=admin` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` berisi password acak (hex, 48 karakter). Pasangan ini dipakai job `migrate` untuk membuat platform admin pertama.

Bentuk lain lewat Make: `make dev-env OUT=<path>` (hanya `ENV=dev`).

Jalur arsip log mati secara bawaan. Untuk menyalakannya tambahkan `--arsip`:

```sh
sh scripts/dev-env.sh gen <direktori di luar repo>/dev.env --arsip
```

Opsi ini mengisi bucket, endpoint, region, dua pasang kunci akses bucket, kunci root RustFS dev, dan KEK arsip. Agar bucketnya ada, naikkan juga profil `objstore` (lihat bagian profil opsional). Runbook arsip: `docs/runbook/arsip-log.md`.

Catatan penting:

- Pakai `gen` hanya untuk volume baru. KEK dan password baru tidak cocok dengan volume yang sudah berisi data. Untuk direktori secret lama tersedia `from-dir` (lihat komentar di `scripts/dev-env.sh`).
- Database memakai satu akun: `POOLROUTER_DB_USER` dan `POOLROUTER_DB_PASSWORD`. Akun ini bukan superuser, memiliki database, dan dipakai `migrate` serta semua komponen. `POSTGRES_PASSWORD` hanya untuk superuser Postgres bawaan yang dipakai `db-bootstrap`.
- Template yang menjadi sumber ada di `deploy/compose/env/dev.env.example`. Salinan lengkap berkomentar ada di `example.env` di akar repo.

Simpan path file di variabel supaya perintah berikutnya lebih pendek:

```sh
export ENV_FILE=<direktori di luar repo>/dev.env
stat -f '%Lp %N' "$ENV_FILE"    # macOS; Linux: stat -c '%a %n'. Harus 600
```

Jangan menampilkan isi file ini di terminal yang tercatat.

## 2. Membangun image

Dev membangun image dari source. Nama image bawaan di file env (`localhost/poolrouter-*:dev`) cocok dengan `IMAGE_TAG=dev`.

```sh
make image             # localhost/poolrouter-backend:dev
make image-frontend    # localhost/poolrouter-frontend:dev
make image-docs        # localhost/poolrouter-docs:dev, hanya bila memakai profil docs
```

Variabel yang berguna:

| Variabel | Bawaan | Fungsi |
|---|---|---|
| `CONTAINER_ENGINE` | `podman` | `podman` atau `docker` |
| `IMAGE_TAG` | `dev` | Tag image yang dihasilkan |
| `JOBS` | `1` | Paralelisme build Rust di image backend |
| `CONTAINER_LABEL` | kosong | Label image, mis. `arctiva.issue=ARC-<n>` (opsional untuk target image) |

Build backend memakan waktu lama. Image backend memuat `webserver`, `controller`, `worker`, `migrate`, dan `backend-cli`.

## 3. Menaikkan stack

Periksa konfigurasi dengan file env yang akan dipakai:

```sh
make compose-config ENV_FILE="$ENV_FILE"
```

Lalu naikkan:

```sh
make compose-up ENV_FILE="$ENV_FILE"
```

Variabel yang dipakai target `compose-*`:

| Variabel | Bawaan | Keterangan |
|---|---|---|
| `ENV` | `dev` | `dev`, `staging`, atau `prod`. Untuk panduan ini selalu `dev` |
| `ENV_FILE` | `deploy/compose/env/<ENV>.env` | Isi dengan path file env di luar repo |
| `CONTAINER_ENGINE` | `podman` | `podman` atau `docker` |
| `COMPOSE_PROFILES` | kosong; di dev jadi `bundled-infra` | Daftar profil dipisah koma |
| `PROJECT` | `poolrouter-<ENV>` | Nama proyek Compose, juga awalan nama volume |
| `COMPOSE_UP_SERVICES` | kosong | Hanya naikkan service ini (dan dependensinya) |

Hati-hati dengan `COMPOSE_PROFILES`: bila Anda mengisinya, nilai bawaan `bundled-infra` ikut hilang. Selalu tulis `bundled-infra` di awal daftar, mis. `COMPOSE_PROFILES=bundled-infra,monitoring`.

Urutan yang dijalankan `compose-up` (`up -d --wait`):

1. Infrastruktur bawaan: `postgres`, `redis`, `rabbitmq` (profil `bundled-infra`).
2. `db-bootstrap` membuat login `POOLROUTER_DB_USER`, mengatur password-nya dari `POOLROUTER_DB_PASSWORD`, menyerahkan database kepadanya, dan mencabut hak `PUBLIC`. Memakai superuser bawaan.
3. `migrate` menerapkan skema sebagai akun yang sama dengan aplikasi. Bila tabel `admin_user` masih kosong dan pasangan `POOLROUTER_BOOTSTRAP_ADMIN_*` terisi, job ini juga membuat platform admin pertama.
4. `backend-webserver`, `backend-controller`, `backend-worker`, dan `frontend` naik hanya setelah `migrate` selesai dengan exit 0.

Perintah selalu menunggu service sehat atau gagal. Setelah admin ada, setiap `up` mencetak WARN di log `migrate` bahwa variabel admin awal masih terisi. Di dev itu wajar.

Pemeriksaan:

```sh
make compose-ps ENV_FILE="$ENV_FILE"
make compose-logs ENV_FILE="$ENV_FILE"     # 200 baris terakhir
```

Mematikan stack (volume tetap ada):

```sh
make compose-down ENV_FILE="$ENV_FILE"
```

Target `compose-bootstrap`, `compose-migrate`, dan `compose-first-run` menjalankan satu job saja tanpa menaikkan aplikasi. Biasanya tidak diperlukan karena `compose-up` sudah menjalankannya.

## 4. Mengisi data sintetis

```sh
make compose-seed ENV_FILE="$ENV_FILE"
```

Target ini hanya jalan di `ENV=dev`. Ia menjalankan `backend-cli seed pengguna` lalu `seed dukcapil` lewat profil `cli`. Hasilnya:

- Pengguna sintetis per peran, semuanya dengan password dari `POOLROUTER_SEED_PASSWORD` di file env: `seed-platform-admin`, `seed-penyetuju`, `seed-operator`, `seed-auditor`, `seed-client-owner`, dan `seed-admin-auditor`.
- Satu rantai konfigurasi Dukcapil sintetis (provider, upstream pool, downstream pool, endpoint).

Seed idempoten. Bila salah satu pengguna seed sudah ada tetapi nonaktif, seed ditolak tanpa mengubah apa pun. Detail: `backend/README.md`.

## 5. Membuka konsol dan login

Konsol admin ada di `http://127.0.0.1:8080` (`POOLROUTER_BIND_ADDR` dan `POOLROUTER_HTTP_PORT`).

Login bawaan memakai kata sandi:

- Username: `admin` (dari `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME`).
- Password: nilai `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD` di file env. Untuk membacanya tanpa mencetak seluruh file:

  ```sh
  grep '^POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD=' "$ENV_FILE" | cut -d= -f2-
  ```

- Anda juga bisa memakai pengguna seed dari langkah 4 dengan password dari `POOLROUTER_SEED_PASSWORD`.
- TOTP mati secara bawaan dan bersifat opsional. Aktifkan sendiri dari pengaturan akun bila perlu.
- SSO hanya muncul bila `POOLROUTER_OIDC_ISSUER` terisi di file env. Kosong berarti SSO mati dan variabel `POOLROUTER_OIDC_*` lain diabaikan.

Port webserver, controller, dan worker tidak dipublikasikan ke host. Satu-satunya jalan masuk ke API admin adalah lewat nginx di `frontend`.

## 6. Profil opsional

Profil dipilih lewat `COMPOSE_PROFILES`. Contoh gabungan:

```sh
make compose-up ENV_FILE="$ENV_FILE" COMPOSE_PROFILES=bundled-infra,mock,monitoring
```

| Profil | Isi | Akses | Catatan |
|---|---|---|---|
| `bundled-infra` | postgres, redis, rabbitmq, db-bootstrap | internal | Bawaan di dev |
| `mock` | `mock-dukcapil` | `127.0.0.1:18080` (`POOLROUTER_MOCK_PORT`) | Image `POOLROUTER_MOCK_DUKCAPIL_IMAGE` harus ada lebih dulu |
| `sso-mock` | `mock-oidc` (IdP OIDC tiruan) | `127.0.0.1:18082` (`POOLROUTER_MOCK_OIDC_PORT`) | Lihat di bawah |
| `monitoring` | `prometheus` | `http://127.0.0.1:9091` (`POOLROUTER_PROMETHEUS_PORT`) | Dashboard admin membaca dari sini |
| `docs` | situs dokumentasi API | `http://127.0.0.1:3999/docs/` (`POOLROUTER_DOCS_PORT`) | Butuh `make image-docs` |
| `objstore` | RustFS (S3 lokal) dan `objstore-init` | internal | Untuk arsip log, butuh `--arsip` pada env |
| `cli` | `backend-cli` | tidak ada | Sudah ikut `compose-seed`; untuk perintah CLI lain |

**Mock Dukcapil.** Belum ada target Make untuk image-nya. Dari Containerfile di `perf/mock-dukcapil/`, bangun dengan nama yang dibaca file env:

```sh
podman build -t localhost/poolrouter-mock-dukcapil:dev -f perf/mock-dukcapil/Containerfile perf/mock-dukcapil
```

**Mock OIDC (SSO).**

1. Tambahkan `127.0.0.1 mock-oidc` ke `/etc/hosts`, supaya peramban dan container webserver memakai nama yang sama.
2. Isi di file env: `POOLROUTER_OIDC_ISSUER=http://mock-oidc:18082/default`, `POOLROUTER_OIDC_CLIENT_ID=poolrouter-admin`, dan `POOLROUTER_OIDC_CLIENT_SECRET` dengan nilai dev dari komentar di `dev.env.example`. Issuer tanpa garis miring penutup.
3. Naikkan dengan `COMPOSE_PROFILES=bundled-infra,sso-mock`, lalu buat ulang webserver agar membaca env baru.
4. Tautkan akun ke subjek yang akan Anda ketik di layar login mock dengan `backend-cli pengguna tautkan-sso`. Contoh lengkap ada di `backend/README.md`, bagian "SSO (OIDC)".

**Prometheus.** `POOLROUTER_PROMETHEUS_URL` sudah berisi `http://prometheus:9090` di template. Tanpa profil `monitoring`, dashboard menjawab 503, bukan nol. Itu perilaku yang disengaja.

**Situs dokumentasi.** Bangun `make image-docs` lebih dulu. Bila port 3999 bentrok, ubah `POOLROUTER_DOCS_PORT` di file env. Hanya service ini yang mau dinaikkan: `COMPOSE_PROFILES=bundled-infra,docs make compose-up COMPOSE_UP_SERVICES=docs ENV_FILE="$ENV_FILE"`.

**Object storage untuk arsip.** Buat file env dengan `--arsip`, lalu `COMPOSE_PROFILES=bundled-infra,objstore`. Service `objstore-init` membuat bucket dan dua pengguna, lalu memeriksa bahwa kebijakannya ditegakkan.

## 7. Menjalankan uji

Backend (Rust, di container):

```sh
make -C backend fmt lint test CONTAINER_LABEL=arctiva.issue=ARC-<n>
```

- `CONTAINER_LABEL` wajib berbentuk `arctiva.issue=ARC-<n>` selama `RUNNER` adalah `podman` (bawaan) atau `docker`. Tanpa itu target berhenti dengan exit 2.
- Untuk Docker: tambahkan `RUNNER=docker` (lihat `docs/runbook/docker-lane.md`).
- `test` menjalankan uji Rust, uji skema database (`db-test`, PostgreSQL 17 sementara), serta uji Lua, Redis, dan AMQP yang butuh engine di host. Pertama kali, jalankan `make -C backend setup CONTAINER_LABEL=...`.
- Build berat memakai kunci `poolrouter-build-heavy`. Bila kunci dipegang run lain, target antre lalu keluar dengan exit 75 setelah batas tunggu.

Gate dari akar repo mencakup backend dan frontend: `make setup test lint RUNNER=<podman|docker> FRONTEND_RUNNER=<podman|docker> CONTAINER_LABEL=arctiva.issue=ARC-<n>`.

Compose lint:

```sh
make compose-lint
```

Frontend:

```sh
make -C frontend setup test lint build e2e CONTAINER_LABEL=arctiva.issue=ARC-<n>
```

- `test` menjalankan Vitest, `lint` menjalankan ESLint, Prettier, `tsc --noEmit`, dan cek i18n, `e2e` menjalankan Playwright terhadap SPA hasil build mode `playwright`.
- Di mesin yang Node-nya sudah sesuai `frontend/.nvmrc`, pakai `FRONTEND_RUNNER=local`. Skrip `package.json` yang tersedia: `dev`, `build`, `test`, `lint`, `typecheck`.
- `pnpm dev` melayani UI di port 5173 dan mem-proxy `/admin/v1` ke `http://127.0.0.1:8082` (bisa diganti lewat `POOLROUTER_ADMIN_API_PROXY_TARGET`). Karena Compose tidak mempublikasikan port webserver, untuk uji dengan backend sungguhan pakai UI di `127.0.0.1:8080`.

## 8. Mengatur ulang database

`compose-down` menghapus container dan network, tetapi volume tetap ada. Checksum migrasi diperiksa saat `migrate` jalan, jadi untuk mulai dari skema kosong volume Postgres harus dihapus.

```sh
make compose-down ENV_FILE="$ENV_FILE"
podman volume rm poolrouter-dev_pg_data
```

Nama volume mengikuti `PROJECT` (bawaan `poolrouter-dev`). Pakai `docker volume rm` bila engine Anda Docker. Volume lain di proyek yang sama: `redis_data`, `rabbitmq_data`, `prometheus_data`, dan `objstore_data`.

Alternatif: `make compose-down ENV_FILE="$ENV_FILE" COMPOSE_DOWN_FLAGS=-v` menghapus semua volume proyek sekaligus.

Setelah itu jalankan lagi `make compose-up` dan `make compose-seed`. Bila Anda juga membuat ulang file env dengan `gen`, hapus semua volume proyek, bukan hanya `pg_data`: KEK baru tidak bisa membuka secret yang sudah tersimpan.

Jangan menjalankan `podman system prune`, `podman system reset`, atau `podman machine stop|rm|reset`.

## Masalah umum

**nginx menjawab 502 setelah backend dibuat ulang.** Nginx di `frontend` menyimpan alamat IP upstream saat start. Container backend baru mendapat IP baru, jadi permintaan masih menuju alamat lama. Restart frontend:

```sh
podman restart "$(podman ps -q --filter label=com.docker.compose.project=poolrouter-dev --filter label=com.docker.compose.service=frontend)"
```

Ganti `podman` dengan `docker` bila itu engine Anda.

**Mengubah migrasi, tetapi `migrate` memakai yang lama.** Migrasi disematkan ke image saat build. Setelah mengubah atau menambah berkas di `backend/migrations/`, jalankan `make image`, lalu `make compose-up` lagi.

**`migrate` gagal dengan checksum tidak cocok.** Anda mengubah berkas migrasi yang sudah tercatat di `_sqlx_migrations` pada volume yang ada. `migrate` memeriksa checksum dan menolak. Jangan mengedit migrasi yang sudah diterapkan: buat migrasi baru. Untuk database dev yang boleh dibuang, ikuti bagian "Mengatur ulang database". Bila `compose-up` gagal karena `migrate`, aplikasi tidak dinyalakan; baca `make compose-logs`.

**`check-env` gagal.** Pesan yang mungkin muncul: `ENV_FILE ... tidak ada`, `ENV harus dev, staging, atau prod`, `CONTAINER_ENGINE harus podman atau docker`. Periksa path `ENV_FILE`.

**`make -C backend ...` berhenti dengan exit 2.** `CONTAINER_LABEL` belum diisi dengan bentuk `arctiva.issue=ARC-<n>`.

**Target gate keluar dengan exit 75.** Ada build berat lain yang memegang kunci. Tunggu dan ulangi, atau periksa dengan `make -C backend build-lock-status`.

**`dev-env` menolak.** Path tujuan sudah ada atau berada di dalam repo. Pilih path baru di luar repo.

**Webserver menolak start dengan galat skema.** Basis data belum memuat migrasi terbaru di image. Jalankan `make compose-migrate ENV_FILE="$ENV_FILE"`.
