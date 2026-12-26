---
title: Masuk ke konsol admin
sidebar_position: 1
---

Konsol admin PoolRouter bisa dimasuki dengan kata sandi atau lewat SSO. Layar masuk hanya menawarkan satu cara, tergantung apakah operator sudah mengaktifkan SSO. Halaman ini menjelaskan apa yang muncul di layar masuk dan bagaimana operator mengatur siapa yang boleh memakai kata sandi.

## Dua varian layar masuk

- SSO belum dikonfigurasi: layar menampilkan form nama pengguna dan kata sandi saja. Kata sandi minimal 15 karakter.
- SSO sudah dikonfigurasi: layar hanya berisi satu tombol "Masuk" dengan keterangan bahwa masuk dilakukan lewat penyedia identitas (IdP) organisasi. Tombol itu mengalihkan Anda ke IdP, lalu kembali ke konsol dengan sesi PoolRouter sendiri. Form kata sandi tidak tampil. Akun harus sudah ditautkan ke identitas Anda di IdP, lihat [Menautkan akun SSO](tautan-sso.md).

### Jalur darurat kata sandi

Bila SSO aktif tetapi IdP sedang bermasalah, buka `/login?metode=password` untuk memakai form kata sandi. Tidak ada tautan ke alamat ini dari layar masuk; operator membagikannya kepada yang berhak. Alamat ini hanya berlaku bila mode kata sandi `semua` atau `platform_admin` (pada `platform_admin`, form disertai catatan bahwa jalur ini hanya untuk platform admin). Bila mode `mati`, alamat ini tetap menampilkan layar SSO.

Peran Anda (`platform_admin`, `auditor`, `operator`, `client_owner`) selalu dibaca dari PoolRouter, bukan dari IdP. Akun tidak dibuat otomatis saat login SSO pertama: platform admin membuat akunnya lebih dulu, lalu menautkannya.

## Mode login kata sandi

Operator mengatur variabel `POOLROUTER_ADMIN_LOGIN_PASSWORD` pada webserver. Bila kosong, nilainya `semua`.

| Nilai | Siapa yang boleh masuk dengan kata sandi | Yang terlihat di layar masuk |
|---|---|---|
| `semua` | Semua akun aktif. Ini bawaan. | Form kata sandi bila SSO tidak aktif. Bila SSO aktif: tombol "Masuk" lewat SSO, dan form kata sandi hanya di `/login?metode=password`. |
| `platform_admin` | Hanya akun yang memegang peran `platform_admin`. Jalur ini dimaksudkan sebagai jalur darurat. | Bila SSO aktif: tombol "Masuk" lewat SSO, dan form kata sandi dengan catatan "Masuk dengan kata sandi hanya untuk platform admin. Pengguna lain memakai SSO." di `/login?metode=password`. |
| `mati` | Tidak ada. Semua orang masuk lewat SSO. | Tombol "Masuk" lewat SSO saja, juga di `/login?metode=password`. |

`mati` hanya sah bila SSO sudah dikonfigurasi (`POOLROUTER_OIDC_ISSUER` terisi). Tanpa issuer, webserver menolak start.

Kata sandi yang ditolak karena mode ini tetap dijawab seperti kata sandi salah (401 `kredensial_salah`), sehingga penyerang tidak bisa membedakan akun yang kata sandinya dimatikan dari akun yang tidak ada.

Mode ini juga memengaruhi layar pengelolaan akun. Saat mode bukan `semua`, kata sandi sementara untuk akun baru tidak bisa dipakai, jadi tombol "Tambah pengguna" dimatikan. Reset kata sandi dan pelepasan tautan SSO untuk akun yang tidak boleh memakai kata sandi juga ditolak dengan `kata_sandi_dimatikan`. Lihat [Mengelola pengguna dan peran](kelola-pengguna.md).

## Setelah kata sandi benar

- Bila akun punya [verifikasi dua langkah](verifikasi-dua-langkah.md) aktif, layar berikutnya meminta kode dari aplikasi authenticator atau satu kode pemulihan.
- Bila akun memakai kata sandi sementara dari platform admin, konsol menampilkan layar "Ganti kata sandi sementara" dan tidak membuka menu lain sampai kata sandi diganti.
- Selain itu, Anda langsung masuk.

## Rate limit percobaan

Login, langkah kode, dan semua pemeriksaan kata sandi atau kode di halaman Keamanan berbagi satu rate limiter per nama pengguna: 5 pemeriksaan per 15 menit. Bila habis, layar menampilkan "Terlalu banyak percobaan" dan Anda perlu menunggu. Pemulihannya otomatis setelah 15 menit.

Karena rate limiter itu terikat ke nama pengguna, orang yang tahu nama pengguna Anda bisa menghabiskannya dan mengunci Anda selama 15 menit. Ini desain yang diterima, bukan gangguan.

## Umur sesi

Sesi berakhir bila tidak dipakai 30 menit, dan paling lama 8 jam sejak masuk. Tidak ada refresh token. Keluar dari konsol hanya mengakhiri sesi PoolRouter, tidak mengeluarkan Anda dari IdP. Menonaktifkan seseorang di IdP juga tidak memutus sesi PoolRouter yang sudah berjalan, jadi platform admin perlu menonaktifkan akunnya di PoolRouter (lihat [Mengelola pengguna dan peran](kelola-pengguna.md)).

## Pesan di layar masuk setelah SSO

Bila SSO gagal, Anda dikembalikan ke layar masuk dengan salah satu pesan berikut. Pesan tampil di atas tombol "Masuk".

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| `SSO sedang tidak bisa dihubungi` | IdP tidak terjangkau atau jawabannya rusak. | Coba lagi sebentar lagi. Bila terus terjadi, hubungi operator. |
| `Penyedia SSO menolak permintaan masuk` | IdP menolak, misalnya Anda membatalkan di halaman IdP. | Coba lagi, atau hubungi platform admin. |
| `Akun SSO Anda belum ditautkan ke akun PoolRouter` | Identitas Anda tidak dikenal, atau akunnya nonaktif. Kedua kasus ini sengaja dijawab sama. | Minta platform admin menautkan atau mengaktifkan akun Anda. |
| `Proses masuk terlalu lama dan sudah kedaluwarsa` | Tautan masuk berumur 10 menit. | Mulai masuk lagi. |
| `Masuk dengan SSO gagal` | Penyebab lain, misalnya tautan sudah dipakai atau peramban lain yang memulai. | Coba lagi dari tab yang sama. |
