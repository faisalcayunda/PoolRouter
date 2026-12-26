---
title: Mengelola pengguna dan peran
sidebar_position: 4
---

Halaman ini untuk platform admin. Menu "Pengguna dan peran" (kelompok Kepatuhan) hanya tampil untuk peran `platform_admin`. Auditor, operator, dan client owner tidak punya akses baca maupun tulis ke layar ini.

Layar ini dibuat supaya `backend-cli` tidak perlu dipakai sehari-hari. CLI tetap ada sebagai jalur darurat.

## Daftar pengguna

Daftar menampilkan nama pengguna, client (bila terikat), peran, status MFA (Tidak aktif, Pendaftaran tertunda, Aktif), kolom SSO (hanya bila SSO aktif), dan status akun. Akun yang masih memakai kata sandi sementara diberi tanda khusus. Anda bisa mencari nama pengguna dan menyaring per peran atau status. Tombol "Kelola" membuka halaman detail.

## Menambah pengguna

1. Pilih "Tambah pengguna".
2. Isi username: huruf kecil a sampai z, angka, titik, garis bawah, dan strip, 3 sampai 100 karakter. Username dipakai sebagai identitas dan tidak bisa diganti.
3. Pilih client bila perlu. Wajib bila pengguna akan memegang peran `client_owner`, dan tidak bisa diubah setelah akun dibuat.
4. Pada kelompok "Peran", centang peran yang ingin Anda berikan sekarang. Langkah ini opsional, dan peran bisa diberikan nanti lewat "Beri peran" di halaman detail pengguna.
   - `client_owner` tidak bisa dicentang selama client belum dipilih. Bila Anda mengosongkan client setelah mencentangnya, centangnya dilepas.
   - Untuk `operator`, `auditor`, dan `client_owner` muncul isian tanggal "Berlaku sampai" yang opsional. Untuk `auditor` di lingkungan PoC tanggal ini wajib dan harus di masa depan.
   - `platform_admin` tidak bisa dibatasi waktu, jadi tidak ada isian tanggal.
5. Isi alasan, 10 sampai 500 karakter. Satu alasan ini berlaku untuk pembuatan akun dan semua peran yang Anda centang, dan masuk ke audit.
6. Pilih "Buat pengguna".

PoolRouter membuat kata sandi sementara acak (20 karakter) dan menampilkannya "satu kali" dalam dialog. Salin dan berikan ke pengguna lewat jalur yang aman. Setelah dialog ditutup, kata sandi tidak bisa dilihat lagi dan tidak pernah masuk log atau audit. Bila hilang, lakukan reset kata sandi. Setelah itu konsol membuka halaman detail pengguna, yang sudah menampilkan peran yang Anda berikan.

Bila tidak ada peran yang dicentang, akun dibuat tanpa peran. Pengguna belum bisa memakai konsol sampai Anda memberinya peran lewat "Beri peran".

Bila server menolak salah satu peran, misalnya `auditor` di PoC tanpa tanggal berlaku sampai, galatnya muncul di baris peran itu dan akun tidak dibuat. Perbaiki isiannya, lalu pilih "Buat pengguna" lagi.

## Kata sandi sementara dan penggantian wajib

Selama akun masih memegang kata sandi sementara, setelah masuk pengguna hanya melihat layar "Ganti kata sandi sementara". Semua operasi lain ditolak dengan 403 `password_change_required`, kecuali mengganti kata sandi, melihat sesi, mengubah preferensi bahasa, dan keluar. Kata sandi baru minimal 15 karakter, tidak terlalu umum, dan berbeda dari yang lama. Setelah diganti, sesi lain milik pengguna itu keluar dan konsol terbuka penuh.

Kata sandi sementara tidak punya batas waktu. Selama belum diganti, platform admin yang membuatnya mengetahuinya.

## Peran

Peran ada empat: platform admin, client owner, operator, auditor. Satu pengguna bisa memegang beberapa peran.

- "Beri peran" membuka dialog dengan pilihan peran (peran yang sudah dipegang disembunyikan), tanggal "berlaku sampai" opsional, dan alasan. Pemberian berlaku segera dan sesi aktif pengguna itu berakhir, jadi ia masuk lagi untuk memakainya. Satu platform admin cukup untuk memberi peran apa pun kepada siapa pun, termasuk dirinya sendiri, tanpa penyetuju kedua. Alasan, audit, dan pencabutan sesi tetap berlaku.
- `client_owner` hanya bisa diberikan ke akun yang terikat client.
- Peran `auditor` di lingkungan PoC wajib punya tanggal berlaku sampai, dan harus di masa depan.
- Peran `platform_admin` tidak bisa dibatasi waktu.
- "Cabut" pada sebuah peran mencabutnya dan mengakhiri sesi pengguna. Peran bisa diberikan lagi.

Bila Anda memberi atau mencabut peran lain pada akun Anda sendiri, sesi yang sedang Anda pakai dipertahankan.

## Tindakan keamanan pada akun

Di halaman detail, kartu Keamanan dan Status menyediakan tindakan berikut. Setiap tindakan meminta alasan, menyatakan akibatnya sebelum Anda mengonfirmasi, dan meminta kode MFA yang segar bila akun Anda punya TOTP.

| Tindakan | Akibat |
|---|---|
| Reset kata sandi | Kata sandi lama tidak berlaku dan semua sesi pengguna berakhir. Kata sandi sementara baru tampil satu kali, dan pengguna wajib menggantinya saat masuk. |
| Reset MFA | MFA (aktif atau tertunda), kode pemulihan, dan semua sesi pengguna dihapus. Pengguna masuk dengan kata sandi, lalu mendaftar ulang dari Keamanan akun. Hanya tersedia bila pengguna punya MFA. |
| Lepas tautan SSO | Pengguna tidak bisa masuk lewat SSO lagi dan semua sesinya berakhir. Hanya tersedia bila pengguna punya tautan. |
| Nonaktifkan | Pengguna tidak bisa masuk dan semua sesinya berakhir. Peran dan data lain tetap. |
| Aktifkan | Pengguna bisa masuk lagi dengan kata sandi dan peran yang ada. |

Menonaktifkan akun adalah cara memutus sesi PoolRouter seseorang yang sudah dinonaktifkan di IdP, karena IdP tidak mengakhiri sesi PoolRouter.

## Batasan dan galat

| Kode | Penyebab |
|---|---|
| `self_action_forbidden` | Anda tidak bisa menonaktifkan akun sendiri, mencabut peran `platform_admin` sendiri, atau mereset kata sandi, MFA, atau tautan SSO milik sendiri lewat layar ini. Untuk akun sendiri, pakai [Keamanan akun](verifikasi-dua-langkah.md). Di halaman detail akun Anda sendiri, tombolnya diganti tautan ke Keamanan akun. |
| `last_admin` | Tindakan akan menyisakan nol platform admin aktif. |
| `kata_sandi_dimatikan` | Dikembalikan oleh pembuatan pengguna, reset kata sandi, dan pelepasan tautan SSO bila `POOLROUTER_ADMIN_LOGIN_PASSWORD` membuat kata sandi tidak bisa dipakai akun itu. Kata sandi sementara tidak akan bisa dipakai, atau pengguna akan terkunci. Lihat [Masuk ke konsol admin](konsol-masuk.md). Tombol "Tambah pengguna" juga dimatikan di layar saat mode bukan `semua`. |
| `user_state_conflict` | Keadaan pengguna berubah sejak data dimuat, misalnya peran sudah dipegang, sudah aktif atau nonaktif, tidak punya MFA untuk direset, atau tidak punya tautan SSO. Konsol memuat ulang data, lalu coba lagi. |
| `mfa_required` | Kode MFA Anda belum segar. Masukkan kode di dialog verifikasi ulang. |

Selain itu, validasi form menolak username yang sudah dipakai atau berformat salah, client yang tidak ditemukan, peran `client_owner` pada akun tanpa client, alasan di luar 10 sampai 500 karakter, dan tanggal berlaku sampai yang salah.

Tidak ada penghapusan pengguna, penggantian username, atau penggantian client. Setiap tindakan tercatat di audit akses dengan alamat IP dan sesi yang sebenarnya.

## Jalur darurat lewat CLI

`backend-cli` memakai aturan yang sama tetapi tidak terkena larangan tindakan pada diri sendiri. Satu-satunya penjaga yang berlaku di sana adalah `last_admin`. Contoh yang tersedia: `pengguna nonaktifkan`, `pengguna tautkan-sso`, `pengguna lepas-sso`, dan `mfa reset`. Lihat [Menautkan akun SSO](tautan-sso.md) dan runbook deploy.
