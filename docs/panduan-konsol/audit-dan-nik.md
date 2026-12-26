---
title: Audit akses dan pencarian NIK
sidebar_position: 14
---

Dua menu di kelompok Kepatuhan ini khusus peran `auditor`: "Pencarian log per NIK" dan "Audit akses". Peran lain, termasuk platform admin yang tidak memegang peran auditor, ditolak server dengan "Akses tidak diizinkan", dan percobaannya dicatat. Daftar log tanpa NIK utuh ada di [Log transaksi](log-transaksi.md), dan memulihkan log lama dari arsip dibahas di [Restore arsip log](restore-arsip.md).

Prinsip kedua layar ini: semua yang Anda lakukan meninggalkan catatan yang tidak bisa diubah atau dihapus. Pencarian per NIK, pembukaan payload, dan ekspor ditulis ke audit akses bersama nama Anda, waktu, dan alasan yang Anda isi.

## Pencarian log per NIK

Layar ini mencari semua transaksi untuk satu NIK pada rentang waktu tertentu.

1. Buka "Pencarian log per NIK".
2. Isi "NIK (16 digit)". Wajib 16 digit angka. NIK tidak tersimpan di riwayat, URL, atau filter. Spasi atau tanda pemisah yang ikut tertempel dibuang. Bila isiannya tidak sah, layar menampilkan "Masukkan NIK 16 digit."
3. Pilih "Rentang waktu". Isian awalnya hari ini. Tanggal akhir harus sama dengan atau setelah tanggal awal.
4. Pilih "Cari". Dialog "Alasan mencari log NIK" terbuka. Isi "Alasan (minimal 10 karakter)", misalnya nomor tiket atau tujuan pemeriksaan, lalu konfirmasi dengan "Cari". Alasan paling panjang 500 karakter.
5. Bila akun Anda memakai TOTP dan kode terakhir lebih lama dari 15 menit, masukkan kode di dialog "Verifikasi ulang dengan kode MFA".

Pencarian rentang waktu saja tidak tersedia, NIK selalu wajib. Setelah pencarian berhasil, muncul "Pencarian dicatat".

### Hasil

| Kolom | Isi |
|---|---|
| "Waktu" | Waktu request. |
| "NIK" | NIK yang Anda cari. |
| "Status akses" | Hasil akses. |
| "Sumber" | "Log online" atau "Arsip". Baris arsip berasal dari restore Anda yang berstatus "Siap dicari". |
| "Kode transaksi" | Kode transaksi, dengan tautan "Detail". |
| "Client" | Client yang memanggil. |

Setiap baris punya tombol "Payload". Pilih untuk membuka payload transaksi itu. Dialog "Alasan membuka payload" meminta alasan yang terisi dari alasan pencarian dan boleh diubah (10 sampai 500 karakter), lalu konfirmasi dengan "Buka payload". Payload memuat data tambahan dari provider, dan pembukaannya dicatat terpisah. Bila akun Anda memakai TOTP, kode MFA harus segar.

Bila rentang yang Anda cari dimulai sebelum jendela retensi online, layar menampilkan "Sebagian data ada di arsip" dengan tombol "Pulihkan dari arsip". Data yang lebih lama baru muncul di hasil setelah Anda memulihkannya dan statusnya "Siap dicari". Lama jendela retensi online adalah setelan platform. Tanyakan nilainya kepada platform admin.

### Ekspor hasil

"Ekspor hasil" mengunduh hasil pencarian sebagai berkas CSV bernama `log-<tanggal awal>-<tanggal akhir>.csv`, dengan tanggal berformat `YYYYMMDD`. Tanggal pada nama berkas diambil dalam UTC, jadi bisa berbeda satu hari dari rentang WIB yang Anda pilih. Tombol aktif bila NIK 16 digit sudah sah ("Masukkan NIK 16 digit yang sah untuk mengaktifkan ekspor."). Anda diminta alasan di dialog yang sama seperti pencarian, dan MFA segar bila akun Anda memakai TOTP. Ekspor dicatat dengan checksum di audit akses.

Ekspor ditolak bila hasilnya lebih dari 10.000 baris. Layar menampilkan "Hasil terlalu besar. Persempit rentang waktu hingga paling banyak 10.000 record." Persempit rentang lalu ulangi.

## Audit akses

"Audit akses" menampilkan catatan siapa mengakses apa. Catatan hanya bisa dibaca, tidak ada aksi ubah atau hapus. Membuka layar ini juga dicatat sebagai "Lihat audit".

1. Pilih "Rentang waktu". Isian awalnya hari ini. Rentang paling lebar 31 hari, dan server menolak yang lebih lebar. Bila itu terjadi, persempit rentangnya.
2. Bila perlu, saring "Aksi" ke satu jenis aksi, dan isi "Pengguna" dengan ID pengguna berformat UUID (misalnya `123e4567-e89b-12d3-a456-426614174000`). ID yang salah format ditolak.
3. Baca hasilnya.

Hasil berisi kolom "Pengguna", "Aksi", "Hasil" ("Diizinkan", "Ditolak", atau "Berhasil"), "Waktu", dan "Alasan". Satu permintaan menampilkan paling banyak 100 catatan, dan navigasi halaman tersedia di bawah tabel. Catatan audit tidak memuat NIK utuh.

Aksi yang bisa disaring:

| Kelompok | Aksi |
|---|---|
| Data log | "Lihat log", "Cari log", "Cari" (pencarian NIK), "Lihat payload", "Ekspor", "Lihat audit" |
| Arsip | "Minta pulihkan arsip", "Pulihkan arsip" |
| Penolakan | "Akses ditolak" |
| Peran | "Ubah peran" |
| MFA dan sesi | "Daftar MFA", "Bootstrap MFA", "Reset MFA", "Reset MFA darurat", "Nonaktifkan MFA", "Ganti kode pemulihan", "Verifikasi MFA", "Pakai kode pemulihan" |
| SSO | "Tautkan SSO", "Lepas SSO" |

Baris lama bisa memuat "Terbitkan kode pendaftaran", yang tidak lagi ditulis oleh sistem. Aksi yang tidak dikenal tampil sebagai "Aksi tidak dikenal".

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Masukkan NIK 16 digit." | NIK bukan 16 digit angka. | Perbaiki NIK. |
| "Alasan minimal 10 karakter." | Alasan terlalu pendek. | Tulis alasan lebih jelas. |
| "Pencarian belum bisa dilakukan" | Permintaan gagal. | Pilih "Coba lagi". |
| "Belum ada hasil untuk pencarian ini" | Tidak ada transaksi untuk NIK itu pada rentang itu. | Ubah rentang, atau pulihkan dari arsip bila rentangnya lama. |
| "Hasil terlalu besar..." | Lebih dari 10.000 baris. | Persempit rentang. |
| "Tidak ada catatan yang cocok" | Tidak ada catatan audit pada rentang dan saringan itu. | Ubah rentang waktu atau hapus filter. |
| "Audit akses belum bisa dimuat" | Permintaan gagal. | Pilih "Coba lagi". |
| "Tindakan ini butuh verifikasi MFA..." | Kode MFA belum segar. | Masukkan kode di dialog verifikasi ulang. |
