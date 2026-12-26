---
title: Client dan kredensial
sidebar_position: 9
---

Client adalah aplikasi yang memanggil PoolRouter. Menu "Client dan kredensial" (kelompok Client) dipakai untuk mendaftarkan client, mengatur limiternya, menerbitkan kredensial, dan menentukan endpoint mana yang boleh diakses. Alamat webhook dan secret tanda tangan client dibahas di [Webhook client dan allowlist](webhook.md).

Siapa yang bisa memakainya:

| Peran | Yang bisa dilakukan |
|---|---|
| `platform_admin` | Semua client: menambah, mengubah nama dan limiter, menonaktifkan dan mengaktifkan, menugaskan endpoint, membuat dan mencabut kredensial. |
| `client_owner` | Hanya client yang terikat ke akunnya. Membaca nama dan limiter, membuat dan mencabut kredensial, mengelola webhook. Tidak bisa menambah, mengubah, atau menonaktifkan client, dan tidak melihat bagian endpoint. |
| `operator`, `auditor` | Tidak punya akses. |

Bila akun client owner belum terikat ke client, layar menampilkan "Belum ada client yang terhubung dengan akun Anda. Hubungi platform admin."

## Daftar client

Daftar menampilkan kolom "Client", "Client ID", "Status" ("Aktif" atau "Nonaktif"), dan dua tautan per baris: "Buat kredensial" (membuka halaman kredensial client itu) dan "Kelola" (membuka halaman detail). Platform admin melihat semua client, client owner hanya clientnya sendiri.

## Menambah client (platform admin)

1. Pilih "Tambah client".
2. Isi "Nama client". Nama harus unik, 1 sampai 200 karakter. Bila nama sudah dipakai, layar menampilkan "Nama client ini sudah dipakai. Pilih nama lain."
3. Isi "Alamat webhook (opsional)" bila sudah tahu alamatnya. Harus diawali `https://`. Bila diisi, webhook langsung diaktifkan, sehingga domainnya harus sudah ada dan aktif di allowlist.
4. Pilih "Simpan client".

Pilihan "Jenis kredensial" dan "Downstream pool" di dialog ini hanya tampilan dan tidak bisa diubah. Jenis kredensial dipilih saat kredensial dibuat, dan hubungan client ke pool terjadi lewat endpoint yang ditugaskan (lihat di bawah).

Client dibuat dengan limiter bawaan (lihat tabel di bawah). Bila client berhasil dibuat tetapi alamat webhook gagal disimpan, muncul "Client tersimpan, tetapi webhook belum tersimpan. Atur lewat halaman webhook client." Client tidak perlu dibuat ulang. Menyimpan alamat webhook meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

## Detail client

"Kelola" membuka halaman detail dengan tiga tab: "Detail client", "Kredensial", dan "Webhook dan riwayat". Di tab "Detail client" platform admin bisa mengubah pengaturan di bawah ini. Client owner hanya melihat nama dan limiter.

| Isian | Aturan |
|---|---|
| "Nama client" | Wajib, paling panjang 200 karakter, unik. |
| "Burst limiter penolakan" | Bilangan bulat 1 sampai 1000. Kosong berarti bawaan 20. |
| "Isi ulang limiter per detik" | 0,10 sampai 100,00 per detik. Kosong berarti bawaan 1. |
| "Alasan perubahan limiter" | Muncul dan wajib hanya bila limiter berubah, 10 sampai 500 karakter. Dicatat di audit konfigurasi. |

Limiter penolakan membatasi jumlah penolakan request dari satu client: setiap penolakan setelah autentikasi memakai satu token, dan bila token habis request client ditolak dengan 429. Mengubah nama saja tidak butuh alasan. Pilih "Simpan", lalu muncul "Perubahan client tersimpan."

### Endpoint yang bisa diakses

Di bawah pengaturan, platform admin melihat panel "Endpoint yang bisa diakses". Client hanya bisa memanggil endpoint yang dicentang di sini, dan endpoint lain dijawab 404. Setiap baris menunjukkan endpoint, downstream pool-nya, dan statusnya.

1. Centang endpoint yang boleh diakses. Penghitung "N dari M endpoint dipilih" dan tanda "Belum disimpan" menunjukkan keadaan.
2. Pilih "Simpan endpoint". Pilih "Batalkan perubahan" untuk mengembalikan pilihan.
3. Bila perubahan mencabut akses, dialog "Simpan perubahan endpoint?" menyebut berapa endpoint yang dicabut. Bila semua dicabut, dialog menyatakan "Client ini akan menerima 404 dari semua endpoint." Pilih "Simpan dan cabut akses" untuk melanjutkan.

Perubahan hanya menambah endpoint disimpan tanpa dialog. Operasi ini meminta verifikasi ulang MFA bila akun Anda memakai TOTP. Bila belum ada endpoint sama sekali, panel menampilkan "Belum ada endpoint" dengan tombol "Buka menu Endpoint". Endpoint dibuat di [Endpoint](endpoint.md).

### Menonaktifkan dan mengaktifkan client (platform admin)

Tombol "Nonaktifkan client" membuka dialog dengan perkiraan dampak. Akibatnya:

- Request baru dari client itu ditolak dengan 401, paling lambat 30 detik setelah konfirmasi.
- Request yang sedang menunggu dibatalkan (cancelled) atau ditandai gagal (failed). Dialog menyebut jumlah perkiraannya, dan hasil akhirnya tampil setelah konfirmasi, misalnya "N request dibatalkan dan M ditandai gagal."
- Client yang nonaktif tidak bisa mengambil hasil lewat polling (401).
- Webhook client tetap dikirim selama webhook-nya aktif. Untuk menghentikannya, nonaktifkan webhook secara terpisah.

Isi "Alasan", 10 sampai 500 karakter, lalu konfirmasi dengan "Nonaktifkan client". Aksi tercatat di audit konfigurasi. Client yang nonaktif menampilkan tombol "Aktifkan client", yang berlaku langsung tanpa alasan. Aktivasi hanya berlaku untuk request baru: request yang sudah dibatalkan atau gagal tidak hidup lagi, dan client perlu mengirim request baru.

## Kredensial

Tab "Kredensial" (judul "Kredensial · nama client") menampilkan kredensial client. Satu client maksimal punya 2 kredensial aktif. Kolomnya: "ID kredensial", "Jenis kredensial", "Status" ("Aktif", "Kedaluwarsa", "Dicabut"), "Berlaku sampai", dan "Aksi". Hash kredensial tidak pernah ditampilkan.

### Membuat kredensial

1. Pilih "Buat kredensial". Tombol ini nonaktif bila sudah ada 2 kredensial aktif, dengan keterangan "Client ini sudah punya 2 kredensial aktif. Cabut salah satu sebelum membuat yang baru."
2. Pilih "Jenis kredensial": "OAuth2 client credentials" (bawaan) atau "API key".
3. Pilih "Masa berlaku": 365, 180, 90, atau 30 hari. 365 hari adalah bawaan dan batas atas di server. Server menolak masa berlaku yang sudah lewat atau lebih dari 365 hari ke depan.
4. Pilih "Buat kredensial".

Dialog "Kredensial baru untuk ..." menampilkan "Client ID" dan "Client secret". Secret hanya tampil satu kali dan tidak bisa dilihat lagi setelah dialog ditutup. Salin, simpan di tempat aman, lalu pilih "Sudah saya simpan". Bila secret hilang, cabut kredensial itu dan buat yang baru.

Membuat kredensial meminta verifikasi ulang MFA bila akun Anda memakai TOTP.

### Mencabut kredensial

1. Pilih "Cabut" pada kredensial berstatus "Aktif".
2. Dialog "Cabut kredensial?" menjelaskan akibatnya. Request baru dengan kredensial itu ditolak dengan 401, tanpa menunggu token kedaluwarsa. Kredensial lain milik client yang sama tetap berjalan.
3. Isi alasan (10 sampai 500 karakter) dan konfirmasi dengan "Cabut kredensial".

Pencabutan tidak bisa dibatalkan. Kredensial yang sudah dicabut tidak bisa diaktifkan lagi, dan sistem menolak dengan 409. Untuk menggantinya, buat kredensial baru.

## Masalah yang sering muncul

| Pesan atau gejala | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Nama client ini sudah dipakai. Pilih nama lain." | Nama sudah ada. | Pakai nama lain. |
| "Burst harus bilangan bulat 1 sampai 1000." | Burst di luar rentang. | Perbaiki nilai. |
| "Isi ulang harus ... per detik." | Isi ulang di luar 0,10 sampai 100,00. | Perbaiki nilai. |
| "Client ini sudah punya 2 kredensial aktif..." | Batas kredensial aktif tercapai (409). | Cabut satu kredensial dulu. |
| "Alamat webhook harus diawali https://." | Alamat tidak memakai https. | Perbaiki alamat. |
| Layar "Akses tidak diizinkan" | Peran Anda bukan platform admin atau client owner. | Hubungi platform admin. |
| Client "tidak ditemukan" | Client owner membuka client yang bukan milik akunnya. Server menjawab seolah client itu tidak ada. | Buka client dari daftar "Client dan kredensial". Bila daftar kosong, hubungi platform admin. |
| "Tindakan ini butuh verifikasi MFA..." | Kode MFA belum segar. | Masukkan kode di dialog verifikasi ulang. |
