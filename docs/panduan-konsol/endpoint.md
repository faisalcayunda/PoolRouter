---
title: Endpoint
sidebar_position: 12
---

Endpoint menghubungkan satu provider ke satu downstream pool. Di dalamnya ada parameter literal dan kontrak metadata, yaitu field yang wajib atau boleh dikirim client. Menu "Endpoint" (kelompok Konfigurasi) hanya tampil untuk `platform_admin`. Peran lain melihat "Akses tidak diizinkan".

Provider, downstream pool, dan client harus sudah ada sebelum endpoint dipakai. Setelah endpoint dibuat, tugaskan ke client di [Client dan kredensial](client-dan-kredensial.md), bagian "Endpoint yang bisa diakses". Client hanya bisa memanggil endpoint yang ditugaskan kepadanya.

## Daftar endpoint

Daftar menampilkan kolom "Endpoint" (nama), "Provider", "Downstream pool", "Versi", "Metadata" (jumlah field), "Status" ("Aktif" atau "Nonaktif"), dan "Aksi". Pilih "Tambah endpoint" untuk membuat yang baru. Pada baris ada "Ubah" dan "Nonaktifkan" (untuk endpoint nonaktif: "Aktifkan").

## Membuat atau mengubah endpoint

Setiap kali Anda menyimpan, PoolRouter membuat versi baru dari seluruh isian. Versi lama tetap tersimpan. Membuat dan mengubah endpoint meminta verifikasi ulang MFA bila akun Anda memakai TOTP. Setelah berhasil muncul "Endpoint tersimpan sebagai versi ...". Layar menyatakan bahwa ini konfigurasi tingkat platform admin dan setiap perubahan dicatat di audit konfigurasi.

### Bagian "Tujuan"

| Isian | Aturan |
|---|---|
| "Nama endpoint" | Opsional, 1 sampai 80 karakter setelah dipangkas, tanpa karakter kontrol. Dipakai untuk membedakan endpoint di daftar. Bila kosong, server memberi nama otomatis. Nama yang sudah dipakai ditolak. |
| "Provider" | Wajib. |
| "Downstream pool" | Wajib. |
| "Mode log" | "Metadata saja" atau "Payload lengkap". Tidak boleh lebih longgar dari mode log provider: bila provider memakai "Metadata saja", endpoint tidak boleh memakai "Payload lengkap". |

### Bagian "Parameter literal"

Tulis satu `NAMA=nilai` per baris, termasuk `TRESHOLD`. Contoh: `TRESHOLD=90`. Baris kosong dilewati. Nama tidak boleh memuat spasi dan tidak boleh muncul dua kali. Nilai boleh memuat tanda `=`, karena pemisahnya hanya `=` yang pertama.

Parameter ini adalah nilai untuk `{{endpoint.NAMA}}` di template provider. Bila template provider merujuk `{{endpoint.NAMA}}` yang tidak ada di sini, server menolak penyimpanan. Client tidak boleh mengirim nilai `TRESHOLD` sendiri: request seperti itu ditolak dengan 422.

### Bagian "Kontrak metadata"

Kontrak metadata mendefinisikan field yang dikirim client bersama request. Metadata dicatat di log transaksi untuk data balikan dan tidak diteruskan ke provider. Request tanpa field wajib ditolak sebelum memakai kuota. Menambah field opsional tidak membuat request lama ditolak. Pilih "Tambah field" untuk setiap field, dan "Hapus field" untuk membuangnya.

| Isian | Aturan |
|---|---|
| "Nama field" | Huruf kecil, angka, dan garis bawah, diawali huruf, paling banyak 64 karakter. Tidak boleh sama dengan field lain di endpoint itu. |
| "Tipe" | "Teks", "Bilangan bulat", "Ya/tidak", "Tanggal", atau "Pilihan tetap". |
| "Klasifikasi" | "Internal", "Terbatas", atau "Rahasia". |
| "Nilai yang diizinkan" | Untuk "Pilihan tetap", dipisahkan koma. Wajib diisi minimal satu nilai. |
| "Deskripsi" | Wajib. |
| "Aturan validasi (opsional)" | Rujukan ke aturan validasi yang sudah ada. |
| "Wajib diisi client" | Bila dicentang, request tanpa field ini ditolak. |
| "Kirim ke data balikan" | Bila dicentang, nilai field ikut dikirim ke data balikan. Field berklasifikasi "Rahasia" tidak pernah dikirim ke data balikan, dan kotak ini dikunci. |

Bila provider endpoint itu memakai data balikan, kontrak wajib memuat field `status_penerima_manfaat`. Bila tidak, layar menampilkan "Endpoint Dukcapil wajib memuat field status_penerima_manfaat di kontrak metadata."

### Alasan

Saat mengubah endpoint yang sudah ada, "Alasan perubahan" wajib diisi, 10 sampai 500 karakter. Alasan dicatat di audit konfigurasi dan tidak disimpan di form.

## Menonaktifkan dan mengaktifkan endpoint

"Nonaktifkan" pada baris membuka dialog "Nonaktifkan endpoint ...?" dengan bagian "Dampak penonaktifan". Pratinjau dihitung saat dialog dibuka dan menyebut berapa request yang akan dibatalkan dan berapa yang akan digagalkan. Isi "Alasan penonaktifan" (10 sampai 500 karakter), lalu pilih "Nonaktifkan endpoint". Request baru ke endpoint itu ditolak dengan 403, dan client tidak boleh mengulangnya. Aksi tercatat di audit konfigurasi.

"Aktifkan" berlaku langsung untuk request yang masuk sesudahnya. Request yang sudah dibatalkan atau gagal tidak hidup lagi.

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Mode log endpoint tidak boleh lebih longgar dari provider. Pilih Metadata saja atau ubah mode log provider." | Endpoint memakai "Payload lengkap" padahal provider "Metadata saja". | Pilih "Metadata saja", atau ubah provider lebih dulu. |
| "Tulis tiap parameter sebagai NAMA=nilai. Baris ini belum sesuai: ..." | Baris tanpa `=` atau nama kosong atau memuat spasi. | Perbaiki baris itu. |
| "Parameter ... muncul lebih dari sekali." | Nama parameter dobel. | Hapus salah satunya. |
| "Hanya huruf kecil, angka, dan garis bawah; diawali huruf; paling banyak 64 karakter." | Nama field metadata salah format. | Perbaiki nama field. |
| "Nama field ... sudah dipakai di baris lain." | Nama field dobel. | Ganti salah satunya. |
| "Isi minimal satu nilai untuk tipe enum." | Tipe "Pilihan tetap" tanpa nilai. | Isi nilai yang diizinkan. |
| "Nama endpoint paling banyak 80 karakter." | Nama terlalu panjang. | Persingkat. |
| "Nama ini sudah dipakai endpoint lain." | Nama endpoint sudah ada. | Pakai nama lain. |
| "Alasan wajib diisi, 10 sampai 500 karakter." | Alasan kosong atau di luar batas. | Perbaiki alasan. |
