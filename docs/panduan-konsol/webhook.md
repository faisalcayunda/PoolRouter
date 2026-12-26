---
title: Webhook client dan allowlist
sidebar_position: 10
---

PoolRouter bisa mengirim hasil request async ke alamat webhook milik client. Dua layar mengatur hal ini: tab webhook di halaman client, dan menu "Allowlist webhook" yang menentukan domain tujuan mana yang boleh dipakai. Allowlist berlaku untuk semua client.

| Layar | Peran |
|---|---|
| Webhook client (`/client/<id>/webhook`, tab "Webhook dan riwayat") | `platform_admin` untuk semua client, `client_owner` untuk client sendiri |
| "Allowlist webhook" (kelompok Konfigurasi) | `platform_admin` saja |

## Mengatur webhook client

1. Buka "Client dan kredensial", pilih "Kelola" pada client, lalu tab "Webhook dan riwayat" (judul "Webhook · nama client").
2. Isi "Alamat webhook". Alamat harus diawali `https://`, dan tidak boleh memuat nama pengguna atau kata sandi (`user:sandi@`).
3. Atur saklar "Kirim webhook ke alamat ini". Webhook yang belum pernah diatur dimulai dalam keadaan hidup.
4. Pilih "Simpan". Muncul "Webhook tersimpan."

Alamat dan saklar disimpan bersama lewat tombol "Simpan", bukan langsung saat saklar digeser. Menyimpan meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

Saat webhook hidup, nama domain di alamat harus ada di allowlist dan berstatus aktif. Server hanya mencocokkan nama domain persis, jadi subdomain tidak ikut. Mematikan webhook tetap bisa dilakukan walaupun domainnya sudah dicabut dari allowlist.

Bila saklar dimatikan, hasil request yang selesai tidak dikirim dan tidak akan dikirim belakangan. Pengiriman yang sudah menunggu hanya dibuang bila gilirannya tiba saat webhook masih mati.

### Secret tanda tangan

Setiap pengiriman ditandatangani dengan secret milik client. Aplikasi client memakainya untuk memverifikasi webhook.

1. Simpan alamat webhook lebih dulu. Secret hanya bisa dibuat untuk client yang konfigurasi webhooknya sudah tersimpan.
2. Pilih "Buat secret" bila belum ada. Bila sudah ada, tombolnya "Rotasi secret".
3. Dialog "Secret webhook baru untuk ..." menampilkan "Secret tanda tangan" satu kali. Salin dan pasang di aplikasi client.

Layar menampilkan versi secret yang aktif ("Versi aktif: ..."). Nilainya tidak bisa dilihat lagi.

Rotasi ("Rotasi secret webhook?") membuat secret lama langsung tidak berlaku. Aplikasi client akan gagal memverifikasi webhook sampai secret baru dipasang di sana. Rencanakan rotasi bersama pemilik aplikasi. Membuat dan merotasi secret meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

### Kegagalan pengiriman

Bagian "Kegagalan pengiriman" menampilkan pengiriman yang gagal, paling banyak 100 baris terbaru. Bila ada kegagalan dalam 24 jam terakhir, muncul peringatan "N webhook gagal dalam 24 jam terakhir". PoolRouter mengulang pengiriman untuk kegagalan sementara, dan hasil request tetap bisa diambil lewat polling dengan `queue_id`.

| Kolom | Isi |
|---|---|
| "Waktu" | Waktu pengiriman. |
| "queue_id" | ID request (tampil ringkas). |
| "Alasan gagal" | Kode HTTP ("HTTP 500") dan/atau kelas galat. |
| "Catatan" | "Dapat diulang" atau "Tidak dikirim ulang". Kosong bila baris tidak membawa kode maupun kelas. |

Aturan catatan: bila ada kode HTTP, 408, 429, dan 5xx "Dapat diulang", kode lain "Tidak dikirim ulang". Bila tidak ada kode HTTP, hanya kelas "Gagal di jaringan" dan "Klaim pengiriman kedaluwarsa" yang "Dapat diulang".

Kelas galat yang bisa muncul:

| Kelas | Artinya |
|---|---|
| "Waktu habis" | Tujuan tidak menjawab tepat waktu. |
| "Koneksi gagal" | Koneksi ke tujuan tidak tersambung. |
| "Rate limit tujuan" | Tujuan membatasi laju. |
| "Respons tidak valid" | Jawaban tujuan tidak bisa dipakai. |
| "Galat TLS" | Negosiasi TLS gagal. |
| "Gangguan sementara di tujuan" | Tujuan sedang bermasalah. |
| "Domain tidak ada di allowlist" | Domain tidak (lagi) ada atau tidak aktif di allowlist. |
| "Alamat IP tujuan dilarang" | Alamat IP tujuan tidak diizinkan. |
| "Pengalihan (redirect) ditolak" | Tujuan membalas dengan pengalihan. |
| "Tujuan membalas selain 2xx" | Tujuan menjawab kode di luar 2xx. |
| "Gagal di jaringan" | Gangguan jaringan di jalur pengiriman. |
| "Klaim pengiriman kedaluwarsa" | Klaim pengiriman habis waktunya. |
| "Gagal di sisi PoolRouter" | Galat internal. |
| "Secret webhook gagal didekripsi" | Secret tersimpan tidak bisa dibuka. Hubungi operator. |

## Allowlist webhook (platform admin)

Menu "Allowlist webhook" menampilkan domain tujuan webhook yang boleh dituju PoolRouter. Pengirim memeriksa daftar ini setiap kali mengirim. Selama daftar kosong, webhook client tidak bisa diaktifkan maupun dikirim.

### Menambah domain

1. Isi "Domain" di bagian "Tambah domain". Tulis nama domain saja, misalnya `mpm.example.go.id`. Huruf besar diubah jadi kecil.
2. Pilih "Tambah domain". Muncul "Domain ... ditambahkan."

Aturan domain: huruf, angka, titik, dan tanda hubung, tanpa bagian kosong di antara titik, tanpa titik di awal atau akhir, tanpa `https://`, path, port, atau alamat IP, paling panjang 253 karakter. Subdomain harus ditambahkan sendiri. Domain yang sudah ada ditolak dengan "Domain ini sudah ada di daftar. Pakai Aktifkan atau Nonaktifkan di tabel." Menambah domain meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

### Mengaktifkan, menonaktifkan, menghapus

Setiap baris punya kolom "Domain", "Status", dan "Aksi" dengan "Aktifkan" atau "Nonaktifkan" dan tombol hapus.

| Tindakan | Akibat |
|---|---|
| "Nonaktifkan" | Dialog "Nonaktifkan domain ...?". Alamat webhook client tetap tersimpan, tetapi menyimpannya dengan webhook aktif ditolak sampai domain aktif lagi. Pengiriman ke domain itu gagal dengan kelas "Domain tidak ada di allowlist". |
| "Aktifkan" | Domain bisa dipakai lagi. Pengiriman yang sudah gagal karena domain dicabut tidak dikirim ulang. |
| Hapus | Dialog "Hapus domain ...?". Domain harus ditambahkan lagi sebelum bisa dipakai. Tercatat di audit konfigurasi. Dikonfirmasi dengan "Hapus domain". |

Kegagalan karena domain tidak diizinkan bersifat final: pengiriman itu tidak dikirim ulang, bahkan setelah domain diizinkan lagi. Menonaktifkan atau menghapus meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Alamat webhook harus diawali https://." | Alamat tidak memakai https. | Perbaiki alamat. |
| "Alamat tidak boleh memuat nama pengguna atau kata sandi (user:sandi@)..." | Ada `user:sandi@` di alamat. | Hapus bagian itu. |
| "Alamat ditolak. Gunakan https dan domain yang ada di allowlist." | Skema bukan https, atau domain belum aktif di allowlist (422). | Minta platform admin menambah atau mengaktifkan domain di allowlist. |
| "Tulis nama domain saja, ..." | Format domain di allowlist salah. | Perbaiki sesuai aturan di atas. |
| "Tindakan ini butuh verifikasi MFA..." | Kode MFA belum segar. | Masukkan kode di dialog verifikasi ulang. |
