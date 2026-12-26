---
title: Akun, bahasa, dan sesi
sidebar_position: 6
---

Halaman ini untuk semua peran. Isinya hal-hal yang menyangkut akun Anda sendiri: mengganti kata sandi, memilih bahasa, dan apa yang terjadi saat sesi hampir habis. Pengaturan verifikasi dua langkah dan SSO punya halaman sendiri.

## Menu akun

Di dasar menu navigasi ada menu akun dengan nama pengguna Anda dan peran yang sedang dipakai. Isinya:

| Menu | Fungsi |
|---|---|
| "Keamanan akun" | Membuka layar keamanan: verifikasi dua langkah (TOTP), "Ganti kata sandi", dan "Masuk dengan SSO" (hanya tampil bila SSO aktif). |
| "Bahasa" | Memilih bahasa tampilan. |
| "Keluar" | Mengakhiri sesi PoolRouter. |

## Mengganti kata sandi sendiri

1. Buka "Keamanan akun", lalu bagian "Ganti kata sandi".
2. Isi "Kata sandi lama".
3. Isi "Kata sandi baru" dan "Ulangi kata sandi baru".
4. Pilih "Ganti kata sandi".

Kata sandi baru minimal 15 karakter, tidak terlalu umum, dan berbeda dari yang lama. Bila kolom ulangan tidak sama, layar menampilkan "Kata sandi baru dan ulangannya belum sama." Setelah berhasil, semua sesi Anda yang lain keluar dan muncul "Kata sandi diganti. Sesi lain sudah keluar." Sesi yang Anda pakai tetap berjalan.

Mengganti kata sandi sendiri tidak meminta kode verifikasi ulang MFA. Pemeriksaan kata sandi di halaman ini ikut batas percobaan yang dijelaskan di [Masuk ke konsol admin](konsol-masuk.md).

### Kata sandi sementara

Akun yang dibuat atau direset platform admin memakai kata sandi sementara. Setelah masuk, Anda hanya melihat layar "Ganti kata sandi sementara" dengan keterangan bahwa kata sandi Anda dibuat atau direset oleh platform admin. Isi kata sandi baru di layar itu, atau pilih "Keluar". Aturan kata sandi barunya sama dengan di atas. Detail sisi platform admin ada di [Mengelola pengguna dan peran](kelola-pengguna.md).

## Bahasa tampilan

Pilih "Bahasa Indonesia" atau "English" dari menu akun. Tampilan langsung berganti, dan pilihan disimpan di akun Anda sehingga berlaku di semua perangkat. Bila penyimpanan gagal, tampilan tidak berubah dan layar menampilkan "Bahasa belum tersimpan di akun Anda. Coba lagi."

Yang diterjemahkan adalah menu, label, dan pesan di layar. Tanggal, waktu, dan angka mengikuti bahasa yang dipilih, sedangkan zona waktu tetap WIB. Data yang Anda isi sendiri, seperti nama provider dan pool, tidak diterjemahkan.

## Sesi dan peringatan sesi habis

Sesi berakhir bila tidak dipakai 30 menit, dan paling lama 8 jam sejak masuk (lihat [Masuk ke konsol admin](konsol-masuk.md)). Konsol memperingatkan sekitar 2 menit sebelum batas tiba.

| Situasi | Yang tampil | Yang bisa dilakukan |
|---|---|---|
| Tidak aktif, batas hampir tiba | Dialog "Sesi akan berakhir" dengan hitung mundur | "Perpanjang sesi" untuk melanjutkan, atau "Keluar". |
| Batas 8 jam hampir tiba | Dialog "Sesi telah berakhir" yang menyebut jam berakhirnya | Sesi tidak bisa diperpanjang lagi. Simpan pekerjaan Anda lalu pilih "Mengerti". Setelah itu masuk lagi. |
| Sesi sudah berakhir | Banner "Sesi Anda telah berakhir sejak ..." atau layar masuk dengan "Sesi Anda telah berakhir" | Masuk lagi. |

Bila "Perpanjang sesi" gagal, layar menampilkan "Sesi belum bisa diperpanjang. Periksa koneksi, lalu perpanjang lagi."

## Kesalahan yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Sesi Anda telah berakhir. Masuk lagi untuk melanjutkan." | Sesi habis atau dicabut. Sesi juga berakhir bila peran Anda diubah platform admin atau akun dinonaktifkan. | Masuk lagi. |
| "Akses tidak diizinkan" | Peran Anda tidak boleh membuka layar atau tindakan itu. Percobaan dicatat. | Hubungi platform admin bila Anda memang butuh akses. |
| "Terlalu banyak percobaan" | Batas pemeriksaan kata sandi atau kode tercapai. | Tunggu sampai waktu yang disebut di pesan. |
| "Tindakan ini butuh verifikasi MFA" | Kode MFA Anda belum segar. | Masukkan kode di dialog "Verifikasi ulang dengan kode MFA". Lihat [Verifikasi dua langkah](verifikasi-dua-langkah.md). |
