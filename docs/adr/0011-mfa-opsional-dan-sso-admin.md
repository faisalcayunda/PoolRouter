# ADR-0011: MFA TOTP opsional untuk semua peran dan SSO BGN untuk login admin

**Ringkasan:** Owner memutuskan (2026-11-17) dua hal untuk login admin Web UI. Pertama, MFA TOTP tidak wajib untuk peran mana pun di lingkungan mana pun, termasuk auditor dan platform admin. Setiap pengguna boleh mengaktifkan, melepas, dan mengganti kode pemulihan TOTP-nya sendiri dari halaman pengaturan akun. Tidak ada setelan `POOLROUTER_MFA_WAJIB` lagi, dan proses menolak start bila setelan itu masih terisi. Kedua, login admin juga bisa lewat SSO BGN (Ory Hydra) dengan authorization code, PKCE, dan sesi PoolRouter sendiri. Login kata sandi tetap ada sebagai jalur darurat. Langkah kode ditentukan oleh status pendaftaran pengguna, bukan oleh peran. Bagi pengguna yang punya TOTP, operasi sensitif mensyaratkan verifikasi kode paling lama 15 menit. ADR ini menggantikan K-37, ADR-0006 §9 (sebagian), dan dua baris ADR-0003 §3.6 (MFA dan jalur ke OIDC BGN). Desain rincinya ada di `docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md`.

- **Pemilik:** owner PoolRouter
- **Tanggal:** 2026-11-17
- **Status:** Diputuskan owner 2026-11-17 dan sudah diimplementasikan: MFA mandiri, SSO (OIDC), dan pengelolaan pengguna lewat API ada di kode (commit di §8). Perubahan keputusan owner pada hari yang sama menghapus setelan `POOLROUTER_MFA_WAJIB` dari rancangan awal, jadi bila desain di atas masih menyebut setelan itu atau "mode ON", ADR ini yang berlaku.
- **Hubungan dengan ADR lain:** menggantikan ADR-0006 §9 butir 3 (cabang login `daftar_mfa`), 3a, 4, dan 5 serta baris K-37 di tabel §1, dan mengubah butir 6 (reset MFA tidak lagi menerbitkan kode pendaftaran). Menggantikan ADR-0003 §3.6 baris "MFA", baris "Kontrol kompensasi PoC" (bagian yang menyebut "selama MFA belum ada" dan K-37), dan baris "Jalur ke OIDC BGN (T-2)"; W-1 di ADR-0003 §9 dan T-2 di ADR-0001 §10 dijawab di sini. Butir ADR-0006 §9 yang tidak disebut di atas tidak berubah.
- **Nomor:** nomor 0011, bukan 0008. Repo ini hanya memuat ADR-0001 sampai ADR-0004, ADR-0006, dan ADR-0007. Nomor 0005, 0008, 0009, dan 0010 dipakai di repo KB internal (ADR-0003 baris 3 merujuk ADR-0008 untuk UI v2 dan ADR-0010 untuk UI v3; `docs/adr/0001-arsitektur-poolrouter.md` baris 10 merujuk ADR-0009), dan `PRODUCT.md` serta berkas `frontend/` menyebut ADR-0008 dalam arti UI v2. Memakai 0008 di sini akan menimbulkan dua keputusan berbeda dengan nomor sama. Bahwa 0011 belum dipakai di repo KB belum diperiksa (lihat §7).
- **Acuan:** K-37 (PRD v0.4.7 §12), ADR-0006 §9 dan §12, ADR-0003 §3.6 dan §9 (W-1), ADR-0001 §10 (T-2), TM-0001 RS-03, desain `docs/superpowers/specs/2026-11-17-mfa-optional-and-sso-design.md`.

## 1. Konteks

K-37 mewajibkan MFA TOTP untuk auditor dan platform admin sebelum produksi, dan ADR-0006 §9 menetapkan alur dua langkah, kode pendaftaran di luar kanal login, dan penegakan di semua rute peran itu. Kode saat ini menjalankannya: `langkah_mfa` di `backend/crates/webserver/src/admin/login.rs` baris 97 menentukan langkah kode, `periksa_guard_mfa` di `backend/crates/webserver/src/admin/gerbang.rs` baris 220 menolak sesi tanpa stempel MFA, dan `backend/crates/core/src/config.rs` (fungsi `mfa_wajib`) memberi nilai bawaan `true` serta menolak `false` di `poc` dan `prod`.

Owner memutuskan aturan itu tidak lagi berlaku. Dua temuan desain menentukan bentuk keputusan:

- `login.rs` baris 102 kembali lebih awal bila `!s.mfa_wajib`. Jika bawaan dibalik tanpa mengubah ini, pengguna yang sudah mendaftar TOTP berhenti ditanya kodenya. Karena itu status pendaftaran harus menentukan langkah kode.
- ADR-0003 §3.6 sudah memutuskan jalur OIDC BGN (T-2) sebagai authorization code + PKCE dengan tombol yang menggantikan form login. ADR ini menggantikan baris itu, bukan menambah keputusan baru di sebelahnya.

IdP BGN adalah Ory Hydra (host issuer `auth-sipgn.example.com`) dengan Ory Kratos sebagai penyimpan identitas. Belum ada bukti bahwa Hydra atau Kratos menegakkan atau menyatakan faktor kedua, jadi SSO diperlakukan sebagai faktor pertama.

## 2. Keputusan

**MFA**

1. MFA TOTP tidak wajib untuk peran apa pun di lingkungan apa pun. Setelan `POOLROUTER_MFA_WAJIB` dihapus. Bila lingkungan masih mengisinya dengan nilai apa pun yang tidak kosong, proses menolak start dengan pesan yang jelas, supaya nilai `true` yang tertinggal tidak diam-diam berhenti menegakkan apa pun.
2. Setiap pengguna dari semua peran boleh mengaktifkan TOTP dari halaman pengaturan akun, melepasnya, dan mengganti kode pemulihannya sendiri.
3. Langkah kode ditentukan status pendaftaran, bukan peran. Pengguna dengan TOTP aktif selalu melewati langkah kode, lewat kata sandi maupun SSO, kecuali login SSO membawa ID token yang membuktikan faktor kedua lewat aturan klaim `POOLROUTER_OIDC_MFA_CLAIM`. Pengguna tanpa TOTP mendapat sesi tanpa stempel MFA. Tidak ada lagi status pra-sesi `daftar_mfa`.
4. Pendaftaran mandiri, pelepasan, dan penggantian kode pemulihan mensyaratkan kata sandi yang diketik ulang pada permintaan yang sama, di bawah pembatas login yang sama (satu bucket per username, 5 pemeriksaan per 15 menit, dibagi oleh login, langkah kode, dan semua panggilan MFA mandiri. Satu slot dicadangkan secara atomik (skrip Lua di `backend/crates/webserver/src/admin/pembatas.rs`) sebelum kata sandi atau kode diperiksa, sehingga 429 dapat datang sebelum verifikasi apa pun dan permintaan paralel tidak bisa lolos bersamaan. Hanya keberhasilan penuh yang mengosongkan bucket (sesi terbit, kode diterima, panggilan mandiri selesai); kata sandi benar yang masih menunggu kode tidak mengosongkannya. Login sendiri memakai satu slot, sehingga pengguna ber-TOTP masih punya empat pemeriksaan kode dalam jendela yang sama dan pemeriksaan kode kelima ditolak 429. Panggilan yang bukan tebakan (keadaan MFA tidak cocok) mengembalikan slotnya). Secret yang tertunda berumur 10 menit. Pada pendaftaran dan pelepasan, sesi lain pengguna itu dicabut dan sesi yang sedang berjalan dipertahankan. Setiap perubahan ditulis ke `audit_akses`; pendaftaran menulis dua baris `daftar_mfa` dengan `filter_kueri.tahap` bernilai `mulai` (secret terbit) atau `konfirmasi` (TOTP aktif).
5. Reset oleh platform admin lain lewat CLI `mfa reset --username --oleh --alasan`: dalam satu transaksi menghapus data MFA, kode pemulihan, dan sesi target, lalu mencatat `reset_mfa`. Reset tidak menerbitkan kode pendaftaran. Perintah ini harus ada sebelum rilis.
6. Bagi pengguna yang punya TOTP aktif, operasi sensitif mensyaratkan verifikasi kode (`mfa_terverifikasi_at`) paling lama 15 menit. Daftar awal 15 operasi di bawah; kode sekarang menegakkannya pada 26 operasi (tambahannya ada di akhir butir ini; `createArsipRestore` ditambah BE-4, `putWebhookConfig` ditambah belakangan; `listArsipRestore` sengaja tidak memintanya karena hanya membaca permintaan milik sendiri dengan NIK tersamar). Pembuka NIK, payload, dan ekspor: `searchLogByNik`, `openPayload`, `exportLogAuditor`. Pembuat atau pengubah secret dan kredensial: `createCredential`, `aktifkanCredential`, `putSecret`, `deleteSecret`, `rotateWebhookSecret`. Allowlist webhook: `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry`. Penentu ke mana secret dan NIK dikirim: `createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint`, `setClientEndpoints`, `putWebhookConfig` (alamat webhook client menentukan ke mana semua pengiriman bertanda tangan, dengan NIK, dikirim; ditambah sebagai operasi ke-26, memakai pemeriksaan yang sama dengan `rotateWebhookSecret`). Bila belum segar, jawabannya 403 `mfa_diperlukan`, dan pengguna memverifikasi lewat `POST /admin/v1/auth/me/mfa/verifikasi`. Pengguna tanpa TOTP tetap diizinkan. Sesudah keputusan ini daftarnya bertambah sembilan: `tautkanSsoMandiri` (butir 11) dan delapan operasi tulis pengelolaan pengguna (`createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa`, `unlinkUserSso`; ADR-0012). Pembacaan `listUsers` dan `getUser` serta `gantiPasswordMandiri` tidak memintanya.
7. Penegakan lama yang hanya berfungsi untuk aturan wajib dicabut: sesi tanpa stempel MFA tidak lagi ditolak 403 di rute auditor dan platform admin. Penggantinya adalah verifikasi segar pada butir 6.
8. Alur pendaftaran pra-sesi yang bergantung pada kode pendaftaran tidak dipakai lagi: operasi `…/auth/mfa/daftar` dan `…/daftar/konfirmasi` milik ADR-0006 §9 butir 3, perintah CLI `mfa kode-daftar`, dan penerbitan kode oleh `mfa reset`. Tabel `kode_daftar_mfa` dan migrasi yang sudah ada tidak diubah. Tabel itu hanya berhenti dipakai, dan migrasi berikutnya dapat menghapusnya.
9. Panjang kata sandi minimum tetap 15 karakter.

**SSO**

10. SSO lewat Ory Hydra dengan PoolRouter sebagai confidential client: authorization code, PKCE S256, `state`, dan `nonce`, dengan alur backend for frontend. Backend menukar kode, memverifikasi ID token dengan JWKS dari dokumen discovery (daftar algoritma yang diizinkan, `iss`, `aud`, `exp`, `iat`, nonce, `sub` tidak kosong), mengabaikan access token, lalu menerbitkan cookie sesinya sendiri. SSO hanya untuk login admin UI; autentikasi client downstream tidak berubah.
11. Akun dibuat lebih dulu dan ditautkan ke `sub` (tabel `admin_user_sso`, lewat CLI atau dari halaman pengaturan akun setelah kata sandi diketik ulang). Tidak ada pembuatan akun otomatis dan tidak ada penautan otomatis lewat email. `sub` yang tidak dikenal menjadi baris `audit_login` gagal. Penautan mandiri butuh kata sandi yang diketik ulang dan, bagi pengguna ber-TOTP, verifikasi kode yang segar (lihat §8).
12. Peran tetap berasal dari basis data PoolRouter, bukan dari klaim IdP. Alasannya: klaim peran di Kratos (`traits.roles`) kadang berbentuk skalar, admin IdP bisa memberi peran PoolRouter tanpa penyetuju (aturan A-02, ADR-0001 baris 660), dan tidak ada audit `ubah_peran` untuk jalur itu. Aturan penyetuju A-02 yang dirujuk di sini digantikan ADR-0012; alasan yang tersisa adalah klaim skalar dan tidak adanya audit.
13. Login kata sandi tetap sebagai jalur darurat, dibatasi `POOLROUTER_ADMIN_LOGIN_PASSWORD` dengan nilai `semua`, `platform_admin`, atau `mati`. Konfigurasi menolak `mati` selama issuer belum diatur. Login kata sandi yang ditolak tetap menjalankan hash tiruan dan menjawab 401 `kredensial_salah`.
14. MFA di IdP tidak dipercaya kecuali ID token membuktikannya lewat aturan klaim yang dikonfigurasi. Bila terbukti, sesi mendapat stempel MFA dan langkah kode dilewati.
15. Logout hanya lokal secara bawaan, umur sesi tetap lokal (idle 30 menit, absolut 8 jam), dan tidak ada refresh token. Menonaktifkan pengguna di IdP tidak memutus sesi PoolRouter sampai 8 jam; pemutusnya CLI `pengguna nonaktifkan`. Start dan `/readyz` tidak bergantung pada IdP.

Detail kontrak (endpoint, kode masalah, skema audit, konfigurasi `POOLROUTER_OIDC_*`, cache JWKS) ada di dokumen desain.

## 3. Teks yang digantikan

| Teks lama | Lokasi | Status |
|---|---|---|
| K-37: MFA TOTP wajib untuk auditor dan platform admin sebelum produksi | ADR-0006 §1 (tabel, baris K-37), PRD v0.4.7 §12 | Digantikan (butir 1 sampai 3). Catatan untuk pemilik PRD: PRD tidak ada di repo ini |
| ADR-0006 §9 butir 3: respons login `langkah: mfa` atau `daftar_mfa` untuk peran wajib-MFA; pendaftaran pra-sesi dengan kode pendaftaran | ADR-0006 §9 | Digantikan: langkah ditentukan status pendaftaran, tanpa `daftar_mfa` (butir 3 dan 8) |
| ADR-0006 §9 butir 3a dan 3b: kode pendaftaran di luar kanal login, bootstrap | ADR-0006 §9 | Tidak dipakai lagi (butir 8); alasan aturan itu dan penggantinya di §4 |
| ADR-0006 §9 butir 4: sesi tanpa MFA menonaktifkan peran auditor dan platform admin; `POOLROUTER_MFA_WAJIB=false` ditolak di `poc` dan `prod` | ADR-0006 §9 | Digantikan (butir 1, 6, 7) |
| ADR-0006 §9 butir 5: aktivasi mencabut sesi pemegang peran wajib-MFA | ADR-0006 §9 | Tidak berlaku sebagai aturan wajib |
| ADR-0006 §9 butir 6, jalur normal: reset MFA menerbitkan kode pendaftaran baru | ADR-0006 §9 | Diubah: reset tidak menerbitkan kode (butir 5) |
| ADR-0003 §3.6, baris "MFA": wajib di F1 sebelum produksi untuk auditor dan platform admin | `docs/adr/0003-stack-web-ui.md` baris 181 | Digantikan |
| ADR-0003 §3.6, baris "Kontrol kompensasi PoC": berlaku selama MFA belum ada; K-37 tetap berlaku | baris 182 | Alasan "selama MFA belum ada" dan rujukan K-37 tidak berlaku lagi; kontrol itu sendiri dipertahankan |
| ADR-0003 §3.6, baris "Jalur ke OIDC BGN (T-2)" | baris 183 | Digantikan oleh butir 10 sampai 15 |
| ADR-0003 §9, W-1 | baris 689 | Ditutup ulang oleh keputusan ini |
| ADR-0001 §10, T-2: "login admin belum diputuskan" | `docs/adr/0001-arsitektur-poolrouter.md` baris 747 | Dijawab oleh butir 10 sampai 15 |

## 4. Mengapa aturan lama ada, dan mitigasinya sekarang

ADR-0006 §9 butir 3a (temuan B1 dari review keamanan) menulis alasannya: bila kata sandi cukup untuk mendaftarkan authenticator, penyerang yang memegang kata sandi auditor atau platform admin dapat mendaftarkan authenticator miliknya dan mengunci pemilik sah. Celah itu terbuka di aktivasi F1, setelah reset MFA, dan saat peran diberikan. Kode pendaftaran di luar kanal login menutupnya.

Keputusan ini membuka B1 kembali untuk akun yang belum punya TOTP. Mitigasinya lebih lemah daripada kode di luar kanal dan berlapis:

- kata sandi diketik ulang pada permintaan yang sama, tanpa keadaan di antara bukti dan aksi;
- satu pembatas login per username yang dibagi semua pemeriksaan kata sandi dan kode;
- secret tertunda berumur 10 menit, dan konfirmasi menolak secret yang lebih tua;
- sesi lain pengguna itu dicabut pada pendaftaran dan pelepasan;
- audit di `audit_akses` untuk `daftar_mfa`, `nonaktifkan_mfa`, `ganti_kode_pemulihan`, dan `verifikasi_mfa`, serta metrik `poolrouter_mfa_perubahan_total{aksi}` (aturan alertnya menunggu pekerjaan monitoring F1 mendarat);
- `mfa reset` oleh platform admin lain untuk memulihkan pemilik yang terkunci.

Mitigasi ini tidak mencegah pengambilalihan; ia membuatnya terdeteksi dan dapat dipulihkan.

## 5. Alternatif

| Opsi | Alasan ditolak |
|---|---|
| Pendaftaran mandiri hanya untuk operator dan client owner; auditor dan platform admin tetap wajib MFA lewat kode pendaftaran di luar kanal | Rekomendasi koordinator. Ditolak owner. Pada rancangan sebelum perubahan keputusan, opsi ini disertai setelan `POOLROUTER_MFA_WAJIB` sebagai tuas deployment; owner menghapus tuas itu juga |
| Mempertahankan aturan lama (K-37 dan ADR-0006 §9 apa adanya) | Ditolak owner |
| Percaya MFA di IdP tanpa syarat | Tidak ada bukti Hydra atau Kratos menegakkan atau menyatakan faktor kedua. Dipercaya hanya bila ID token membuktikannya lewat aturan klaim |
| Peran dari klaim IdP | Lihat butir 12 |
| Membuat akun otomatis saat login SSO pertama | Gagal tertutup lebih aman; akun dibuat lebih dulu (butir 11) |
| Mematikan login kata sandi sepenuhnya | `admin_user.password_hash` bersifat NOT NULL (`backend/migrations/20261103000001_config.sql` baris 23), sehingga akun hanya-SSO belum bisa dinyatakan di v1; jalur kata sandi dipertahankan sebagai jalur darurat dan dibatasi lewat setelan |

## 6. Konsekuensi

- **Lebih mudah:** login lewat akun BGN tanpa kata sandi lokal sehari-hari; pengguna mengelola TOTP sendiri tanpa platform admin menerbitkan kode; tidak ada setelan lingkungan yang bisa membuat MFA wajib berubah diam-diam.
- **Lebih sulit atau perlu dikerjakan:** migrasi audit baru (`nonaktifkan_mfa`, `ganti_kode_pemulihan`, `verifikasi_mfa`, `tautkan_sso`, `lepas_sso`), kolom `metode_login`, tabel `admin_user_sso`, modul OIDC, perintah CLI `mfa reset` dan `pengguna tautkan-sso`, perubahan OpenAPI admin (operasi pendaftaran pra-sesi hilang; operasi mandiri `…/me/mfa/*` dan `GET /admin/v1/auth/metode` ditambah), layar `/keamanan`, dan runbook. Perubahan bawaan konfigurasi dan penegakan menyentuh berkas yang sama dengan pekerjaan monitoring F1, jadi pekerjaan monitoring perlu di-commit lebih dulu.
- **Dokumen yang ikut berubah:** `docs/runbook/deploy.md` (login pertama pengguna ber-MFA), TM-0001 RS-03, dan, di luar `docs/`, `backend/openapi/DESIGN.md` §3.1 serta README fitur auth di frontend.
- **Pengguna yang sudah ada:** baris MFA berstatus aktif tetap aktif dan tetap melewati langkah kode; baris tertunda tidak berbahaya karena TTL menolaknya; sesi yang sudah berstempel tetap sah; kode pendaftaran yang belum terpakai gugur dalam 24 jam; tidak ada migrasi data.
- **Biaya infrastruktur:** tidak ada komponen baru. Egress dari webserver ke `auth-sipgn.example.com:443` perlu dibuka, hanya untuk webserver (pola ADR-0002 baris 126: egress ditegakkan di lapisan jaringan).

## 7. Risiko sisa yang diterima

- Akun auditor atau platform admin tanpa TOTP dapat diambil alih dengan kata sandi saja, dan langsung membuka NIK utuh, payload, dan ekspor (dengan alasan dan jejak audit).
- Pemegang kata sandi akun tanpa TOTP dapat mendaftarkan authenticator miliknya dan mengunci pemilik sampai direset (temuan B1 dibuka kembali, dimitigasi kata sandi ulang, pembatas, audit, alert, dan `mfa reset`).
- MFA di IdP tidak dipercaya tanpa bukti di ID token.
- Penonaktifan pengguna di IdP tidak memutus sesi PoolRouter sampai 8 jam.

**Belum diverifikasi** (perlu dokumen discovery asli dan satu uji browser): nilai bawaan Hydra (metode autentikasi token, `acr`/`amr`, `end_session_endpoint`, algoritma), rantai sertifikat issuer, dan apakah cookie sesi `SameSite=Strict` terkirim pada `getMe` pertama setelah callback lintas situs. Ketersediaan nomor ADR-0011 di repo KB juga belum diperiksa. Permintaan registrasi client ke Platform (Hydra) per lingkungan dirinci di dokumen desain.

## 8. Catatan implementasi

Diperiksa terhadap kode pada 2026-11-18.

**Commit.** `eff4c2f` (backend SSO: modul OIDC, tabel `admin_user_sso`, CLI `pengguna tautkan-sso` dan `lepas-sso`, profil Compose `sso-mock`), `76e9cc2` (frontend: tombol SSO di layar login, kartu SSO di halaman keamanan), `e8cea0d` (perbaikan hasil review keamanan, di bawah), `f2e1453` (API pengelolaan pengguna dan kata sandi sementara; ADR-0012).

**Konfigurasi webserver** (arti lengkap di `backend/README.md`, bagian "SSO (OIDC)"). Issuer kosong berarti SSO mati dan variabel lain diabaikan.

| Variabel | Catatan |
|---|---|
| `POOLROUTER_OIDC_ISSUER` | Persis seperti di dokumen discovery. `http` hanya di `dev` dan `ci`. Dibaca juga oleh `backend-cli`, hanya variabel ini. |
| `POOLROUTER_OIDC_CLIENT_ID` | Wajib bila issuer terisi. |
| `POOLROUTER_OIDC_AUTH_METHOD` | `client_secret_post` (bawaan), `client_secret_basic`, atau `private_key_jwt`. Ketiganya sudah diimplementasikan. |
| `POOLROUTER_OIDC_CLIENT_SECRET` | Untuk dua metode pertama. Nilai dulu, `POOLROUTER_OIDC_CLIENT_SECRET_FILE` sebagai cadangan (ADR-0013). |
| `POOLROUTER_OIDC_CLIENT_KEY` | Untuk `private_key_jwt`: PEM kunci privat, aturan nilai dulu dan `_FILE` cadangan yang sama. `POOLROUTER_OIDC_CLIENT_KEY_ID` (opsional) mengisi `kid` pada assertion. |
| `POOLROUTER_OIDC_ID_TOKEN_ALGS` | Daftar algoritma ID token, dipisah koma. Bawaan `RS256`; `ES256` boleh. |
| `POOLROUTER_OIDC_SUBJECT_CLAIM` | Klaim kunci akun, bawaan `sub`. Harus immutable: `email`, `preferred_username`, `name`, `nickname`, dan `phone_number` ditolak saat start, karena orang yang bisa mengubahnya bisa menjadi subjek akun lain. |
| `POOLROUTER_OIDC_MFA_CLAIM` | Satu aturan, `<klaim> contains <nilai>` atau `<klaim> equals <nilai>` (contoh `amr contains otp`). Kosong berarti IdP tidak pernah dipercaya soal faktor kedua. |
| `POOLROUTER_OIDC_SCOPE`, `POOLROUTER_OIDC_CA_FILE` | Scope bawaan `openid`; CA tambahan untuk issuer dengan CA internal. |

Secret klien dan kunci ditolak oleh komponen selain webserver, `backend-cli` termasuk.

**Penautan mandiri (temuan B1 dari review keamanan, `e8cea0d`).** Kata sandi saja tidak cukup untuk menautkan identitas IdP. Sesi yang dicuri plus kata sandi bisa menautkan identitas penyerang, lalu dengan `POOLROUTER_OIDC_MFA_CLAIM` terisi identitas itu melewati langkah kode korban selamanya. Karena itu `tautkanSsoMandiri` mensyaratkan verifikasi TOTP yang segar bagi pengguna ber-TOTP (pengguna tanpa TOTP tetap lolos dengan kata sandi). Tiga pengerasan lain di commit yang sama: alur mode `tautkan` mengirim `prompt=login` ke IdP; callback penautan gagal bila sesi yang memulainya sudah berakhir atau bukan milik akun itu (logout, pencabutan, atau lewat batas absolut selama putaran ke IdP); dan nginx tidak mencatat akses callback OIDC.

**Tertunda.** Penautan identitas pengguna lain lewat API (`linkUserSso`) belum ada; tautan dibuat dari CLI atau oleh pemiliknya. Alasan dan status: `docs/superpowers/specs/2026-11-18-user-management-design.md`.

## Riwayat revisi

| Rev | Tanggal | Perubahan |
|---|---|---|
| 1 | 2026-11-17 | Versi pertama. Keputusan owner 2026-11-17, termasuk penghapusan setelan `POOLROUTER_MFA_WAJIB` dari rancangan awal. |
| 2 | 2026-11-18 | Catatan implementasi (§8): SSO, penautan dengan verifikasi segar, 24 operasi step-up. Status diperbarui. |
