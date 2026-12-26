---
title: Log transaksi
sidebar_position: 7
---

Menu "Log transaksi" (kelompok Pemantauan) untuk menelusuri request yang pernah diproses PoolRouter. Menu ini hanya tampil untuk peran `operator` dan `auditor`. Platform admin dan client owner tidak punya akses baca maupun tulis ke layar ini.

Setiap pencarian dan pembukaan detail dari layar ini dicatat di audit akses. NIK selalu tampil tersamar (hanya 4 digit akhir). Pencarian per NIK utuh tidak ada di layar ini: itu khusus auditor, lihat [Audit akses dan pencarian NIK](audit-dan-nik.md).

## Mencari transaksi

1. Buka "Log transaksi". Rentang tanggal awal adalah hari ini.
2. Ubah "Rentang tanggal" bila perlu. Tanggal akhir harus sama dengan atau setelah tanggal awal, kalau tidak layar menampilkan "Tanggal akhir harus sama dengan atau setelah tanggal awal."
3. Pilih "Client" untuk menyempit ke satu client. Pilihan awalnya "Semua client". Daftar pilihan berisi client yang muncul di hasil sebelumnya.
4. Bila mencari satu transaksi, isi kolom "Cari" (petunjuknya "Cari kode transaksi atau queue_id") lalu tekan Enter. Kolom ini hanya menerima UUID lengkap, karena kode transaksi dan queue_id sama-sama berbentuk UUID. Isian yang bukan UUID ditolak server. UUID dicari sebagai kode transaksi dan sebagai queue_id, hasilnya digabung.
5. Pilih "Hapus filter" untuk mengembalikan semua saringan.

Pilihan client dan rentang tanggal langsung berlaku. Teks pencarian baru berlaku setelah Enter.

## Hasil

| Kolom | Isi |
|---|---|
| "Waktu" | Waktu request diterima, WIB. |
| "Kode transaksi" | Kode transaksi, ditampilkan ringkas. Kode lengkap ada di halaman detail. |
| "Client" | Nama client yang memanggil. |
| "NIK" | NIK tersamar, 4 digit akhir. |
| "Status akses" | Hasil akses, misalnya "Berhasil", "Gagal di provider", "Gagal di jaringan", atau "Hasil belum diketahui". |

Layar menampilkan 25 baris per halaman, dengan tombol "Sebelumnya" dan "Berikutnya". Server membatasi satu pencarian paling banyak 100 baris, jadi persempit rentang atau tambah saringan bila hasilnya tampak terpotong.

"Detail" pada sebuah baris membuka alamat `/log/<kode transaksi>`. Layarnya sama dengan daftar ini: kode itu terisi di kolom "Cari" sebagai saringan, dengan rentang tanggal hari ini. Untuk transaksi yang lebih lama, ubah "Rentang tanggal". Kode transaksi bukan NIK, jadi aman dibagikan sebagai tautan.

## Membuka payload (auditor)

Kolom "Lihat payload" hanya ada untuk auditor. Operator tidak pernah melihatnya.

1. Pilih "Lihat payload" pada baris yang dimaksud.
2. Isi alasan, 10 sampai 500 karakter. Layar menyatakan bahwa pembukaan payload tercatat di audit.
3. Bila akun Anda memakai TOTP dan kode terakhir lebih lama dari 15 menit, masukkan kode di dialog "Verifikasi ulang dengan kode MFA".
4. Dialog "Payload transaksi" menampilkan ringkasan dan tiga bagian hanya baca: "Input", "Metadata", dan "Hasil". Setelah dibuka, muncul "Payload dibuka. Akses ini tercatat di audit."

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Tidak ada log yang cocok" | Tidak ada transaksi pada rentang dan saringan itu. | Ubah rentang waktu atau hapus filter. |
| "Log belum bisa dimuat" | Permintaan gagal. | Pilih "Coba lagi". |
| "Payload sudah dihapus." | Payload transaksi itu sudah dihapus. | Tidak bisa dibuka lagi dari layar ini. |
| "Transaksi ini tidak ditemukan. Muat ulang daftar, lalu coba lagi." | Server tidak menemukan transaksi itu. | Muat ulang daftar. |
| "Terlalu banyak percobaan. Coba lagi beberapa saat lagi." | Batas laju tercapai. | Tunggu sebentar. |
| "Alasan wajib diisi dengan 10 sampai 500 karakter." | Alasan kosong atau di luar batas. | Perbaiki alasan. |
| "Akses tidak diizinkan" | Peran Anda tidak boleh membuka layar ini. | Hubungi platform admin. |

Isian pencarian yang memuat NIK, di kolom mana pun, ditolak server dan dicatat sebagai percobaan akses yang ditolak. Jangan mengetik NIK di kolom "Cari".

## Filter diagnostik dan Ekspor CSV operasional

Halaman Log Transaksi mendukung filter tambahan untuk investigasi insiden:

- **Upstream pool**: menyaring percobaan berdasarkan akun upstream pool tertentu.
- **Error class**: menyaring kegagalan berdasarkan kelas (`timeout`, `koneksi`, `tls`, `provider_sementara`, dll.).
- **Status HTTP**: menyaring berdasarkan kode status HTTP provider (`100`–`599`).

Tombol **Ekspor CSV** (`operator` dan `auditor`) mengunduh hasil sesuai filter aktif dalam format CSV UTF-8 (`POST /admin/v1/log/ekspor`) dengan ketentuan:

- Memuat 18 kolom diagnostik dengan NIK tersamar (`************1234`), tanpa payload transaksi, dan timestamp WIB (`+07:00`).
- Batas maksimal rentang waktu **31 hari** dan **100.000 baris** (`422 export_too_large` bila terlampaui).
- Sel yang diawali `=`, `+`, `-`, `@`, tab, atau CR diamankan dari *formula injection*.
- Setiap ekspor yang berhasil otomatis dicatat di `audit_akses` sebagai `ekspor_log` (`tampilan_nik = 'tersamar'`).
