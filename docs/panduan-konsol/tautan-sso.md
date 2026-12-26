---
title: Menautkan akun SSO
sidebar_position: 3
---

Login SSO hanya berhasil untuk akun PoolRouter yang sudah ditautkan ke satu identitas di IdP (nilai `sub`, atau klaim lain yang dipilih operator). Tidak ada pembuatan akun otomatis dan tidak ada penautan otomatis lewat email. Satu identitas hanya bisa tertaut ke satu akun, dan satu akun hanya punya satu tautan.

Ada dua cara menautkan: oleh pemilik akun dari halaman Keamanan, atau oleh platform admin lewat CLI. Penautan identitas pengguna lain lewat API atau layar Pengguna belum tersedia.

## Menautkan sendiri dari Keamanan akun

Syarat: SSO aktif di layanan ini, dan Anda sudah bisa masuk dengan cara lain.

1. Buka "Keamanan akun". Kartu "Masuk dengan SSO" menampilkan status "Belum tertaut".
2. Pilih "Tautkan akun SSO", ketik kata sandi, lalu pilih "Lanjut ke SSO".
3. Bila TOTP Anda aktif, konsol lebih dulu meminta kode yang segar (paling lama 15 menit). Kata sandi saja tidak cukup untuk menautkan, karena identitas yang tertaut bisa melewati langkah kode saat login bila operator mengisi `POOLROUTER_OIDC_MFA_CLAIM`. Pengguna tanpa TOTP cukup dengan kata sandi.
4. Anda diarahkan ke halaman IdP dan diminta login ulang (PoolRouter selalu meminta login baru untuk alur ini). Setelah selesai, Anda kembali ke Keamanan akun.

Tautan masuk ke IdP berlaku 10 menit dan sekali pakai. Bila sesi Anda di PoolRouter berakhir atau berganti selama putaran ke IdP (keluar, dicabut, atau melewati batas 8 jam), penautan gagal.

### Hasil penautan

Setelah kembali, alamat halaman memuat `?sso=` dan konsol menampilkan satu pesan:

| `?sso=` | Pesan | Artinya |
|---|---|---|
| `tertaut` | `Akun SSO berhasil ditautkan.` | Selesai. Penautan tidak menerbitkan sesi baru, Anda tetap di sesi yang sama. |
| `sudah_tertaut` | `Akun ini sudah tertaut ke SSO.` | Identitas yang Anda pakai di IdP sudah tertaut ke akun, entah akun ini atau akun lain. Konsol tidak memberi tahu yang mana. |
| `tidak_tersedia` | `SSO sedang tidak bisa dihubungi.` | IdP tidak terjangkau. Coba lagi nanti. |
| `ditolak_idp` | `Penyedia SSO menolak permintaan tautan.` | IdP menolak atau Anda membatalkan. |
| `gagal` | `Menautkan akun SSO gagal.` | Penyebab lain, termasuk tautan yang sudah dipakai atau habis waktunya. Coba lagi dari awal. |

Bila kegagalan terjadi sebelum PoolRouter sempat mengenali request sebagai penautan, Anda mendapat pesan yang sama di layar masuk (`/login?sso=...`), dan bila Anda sudah punya sesi, konsol langsung membawa Anda ke beranda.

Tombol "Tautkan akun SSO" bisa gagal sebelum ke IdP dengan salah satu pesan ini: "SSO tidak aktif di layanan ini" atau "Akun ini sudah tertaut ke SSO. Muat ulang halaman."

### Melepas tautan sendiri

Pilih "Lepas tautan" di kartu yang sama dan ketik kata sandi. Anda tidak bisa masuk lewat SSO lagi. Sesi yang sudah berjalan tetap berlaku.

PoolRouter menolak melepas tautan bila kata sandi tidak bisa memasukkan Anda kembali, yaitu saat `POOLROUTER_ADMIN_LOGIN_PASSWORD` memblokir kata sandi untuk akun Anda (`mati`, atau `platform_admin` untuk akun yang bukan platform admin). Pesannya: "Tautan tidak bisa dilepas. Login dengan kata sandi dimatikan untuk akun ini, jadi Anda akan terkunci."

## Menautkan lewat CLI (platform admin)

Gunakan `backend-cli`, bukan `exec` ke container webserver. Konfigurasi `backend-cli` paling sempit, dan satu-satunya variabel OIDC yang diterimanya adalah `POOLROUTER_OIDC_ISSUER`, yang dipakai perintah ini untuk mencatat nama issuer pada tautan. Tanpa issuer di lingkungan CLI, perintah gagal.

Akun dan perannya dibuat dulu. Lalu, dengan service Compose `backend-cli` (profile `cli`):

```sh
<awalan compose> --profile cli run --rm backend-cli pengguna tautkan-sso \
  --username <akun> --subjek <sub di IdP> --oleh <platform admin> --alasan "<alasan>"
```

`--oleh` adalah platform admin yang melakukan penautan, dan `--alasan` wajib. Perintah ini mencatat `tautkan_sso` di audit akses tanpa menyimpan nilai `sub`. Pelanggaran aturan satu-identitas-satu-akun menghasilkan galat yang jelas dan tidak mengubah apa pun.

Untuk melepas:

```sh
<awalan compose> --profile cli run --rm backend-cli pengguna lepas-sso \
  --username <akun> --oleh <platform admin> --alasan "<alasan>"
```

Melepas lewat CLI mencabut semua sesi akun itu, karena melepas tautan adalah jawaban atas identitas IdP yang bocor, jadi sesi yang sudah dibuka lewat identitas itu ikut berakhir. Hal yang sama berlaku untuk tombol "Lepas tautan SSO" platform admin di layar Pengguna, lihat [Mengelola pengguna dan peran](kelola-pengguna.md). Hanya pelepasan oleh pemilik akun yang membiarkan sesinya tetap berjalan.

Cara menyusun `<awalan compose>` ada di runbook deploy.
