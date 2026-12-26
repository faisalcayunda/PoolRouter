---
title: Verifikasi dua langkah (TOTP)
sidebar_position: 2
---

Verifikasi dua langkah memakai kode 6 digit dari aplikasi authenticator (TOTP). Fitur ini opsional untuk semua peran: tidak ada peran yang diwajibkan memakainya, dan setiap pengguna mengatur sendiri akunnya dari halaman Keamanan akun.

## Mengaktifkan

1. Buka menu akun, pilih "Keamanan akun".
2. Di kartu "Verifikasi dua langkah (TOTP)", pilih "Aktifkan".
3. Ketik kata sandi Anda. Langkah ini sekaligus membuat PoolRouter menyiapkan secret pendaftaran yang berlaku 10 menit.
4. Pindai kode QR dengan aplikasi authenticator. Bila tidak bisa memindai, ketik setup key yang tampil di bawahnya.
5. Masukkan 6 digit yang tampil di aplikasi, lalu pilih "Konfirmasi". Kode yang baru dipakai tidak bisa dipakai lagi, jadi bila ditolak tunggu kode berikutnya.
6. Simpan kode pemulihan (lihat di bawah), centang "Saya sudah menyimpan kode ini", lalu pilih "Selesai".

Begitu aktif, semua sesi Anda yang lain keluar. Sesi yang sedang dipakai tetap berjalan. Bila pendaftaran melewati 10 menit, mulai lagi dari langkah pertama.

## Kode pemulihan

Saat aktif, PoolRouter menerbitkan 10 kode pemulihan. Kode hanya tampil sekali: salin atau unduh sebagai berkas `.txt`, lalu simpan di tempat yang aman. Setiap kode hanya berlaku sekali dan dipakai di layar kode saat masuk, lewat tautan "Pakai kode pemulihan".

Kartu Keamanan menampilkan sisa kode. Bila tinggal sedikit, pilih "Buat ulang kode": sepuluh kode baru terbit dan semua kode lama langsung tidak berlaku. Membuat ulang kode meminta kata sandi dan satu kode TOTP.

## Masuk bila TOTP aktif

Setelah kata sandi benar, atau setelah SSO berhasil, konsol meminta kode authenticator. Aturannya ditentukan status pendaftaran akun, bukan peran. Satu pengecualian: bila operator mengisi `POOLROUTER_OIDC_MFA_CLAIM` dan ID token dari IdP membuktikan faktor kedua, langkah kode dilewati untuk login SSO itu. Bila variabel itu kosong (bawaan), IdP tidak pernah dipercaya soal faktor kedua.

## Verifikasi ulang untuk operasi sensitif

Bila TOTP aktif, operasi di tabel berikut meminta verifikasi kode paling lama 15 menit sebelumnya. Bila belum segar, konsol menampilkan dialog "Verifikasi ulang dengan kode MFA". Masukkan kode, pilih "Verifikasi dan lanjutkan", dan tindakan diulang. API menjawab 403 `mfa_required` untuk kasus ini. Pengguna tanpa TOTP tidak kena aturan ini.

Ada 26 operasi:

| Kelompok | Operasi |
|---|---|
| Membuka NIK utuh, payload, dan ekspor | `searchLogByNik`, `openPayload`, `exportLogAuditor` |
| Restore arsip log (auditor) | `createArsipRestore` |
| Secret, credential, dan allowlist webhook | `createCredential`, `aktifkanCredential`, `putSecret`, `deleteSecret`, `rotateWebhookSecret`, `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry` |
| Penentu ke mana secret dan NIK dikirim | `createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint`, `setClientEndpoints`, `putWebhookConfig` (alamat webhook client) |
| Menautkan SSO sendiri | `tautkanSsoMandiri` |
| Pengelolaan pengguna (platform admin) | `createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa`, `unlinkUserSso` |

Membaca daftar pengguna (`listUsers`, `getUser`), melihat status restore arsip sendiri (`listArsipRestore`), dan mengganti kata sandi sendiri (`gantiPasswordMandiri`) tidak meminta kode. Operasi lain di konsol tidak pernah menanyakannya.

Alasannya: satu sesi platform admin yang dicuri bisa memberi peran apa pun atau membuka data sensitif, jadi setiap tulis menanyakan kode lagi.

## Mengganti atau melepas

- "Nonaktifkan" meminta kata sandi dan satu kode (TOTP atau kode pemulihan). Akibatnya: akun tidak lagi meminta kode, semua sesi lain keluar, dan sisa kode pemulihan terhapus.
- "Buat ulang kode" dijelaskan di atas.

## Bila perangkat atau kode hilang

Platform admin lain mereset MFA Anda, dari layar pengguna (tombol "Reset MFA", lihat [Mengelola pengguna dan peran](kelola-pengguna.md)) atau lewat `backend-cli mfa reset`. Reset menghapus data MFA, kode pemulihan, dan semua sesi Anda. Tidak ada kode yang diterbitkan: Anda masuk dengan kata sandi, lalu mendaftar ulang dari Keamanan akun. Platform admin tidak bisa mereset MFA-nya sendiri.

## Risiko yang perlu diketahui

Karena pendaftaran hanya butuh kata sandi, orang yang memegang kata sandi akun tanpa TOTP bisa mendaftarkan authenticator miliknya dan mengunci pemilik sampai direset. Pengamannya: kata sandi diketik ulang pada request yang sama, rate limit 5 percobaan per 15 menit, sesi lain dicabut saat pendaftaran, dan setiap perubahan MFA tercatat di audit akses. Ini membuat pengambilalihan terdeteksi dan bisa dipulihkan, tetapi tidak mencegahnya. Karena itu aktifkan TOTP, terutama untuk akun auditor dan platform admin.
