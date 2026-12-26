---
title: Upstream dan downstream pool
sidebar_position: 13
---

Pool mengatur bagaimana request diteruskan ke provider. Upstream pool adalah satu akun provider: ia punya nama, memegang kuota dan laju untuk akun itu, dan bisa menyimpan secret sendiri. Downstream pool adalah antrean yang dipakai endpoint. Satu downstream pool melayani satu akun atau beberapa akun (maksimal 10) dari provider yang sama, dan memilih akun menurut strategi yang Anda tentukan. Menu "Upstream pool" dan "Downstream pool" (kelompok Konfigurasi) hanya tampil untuk `platform_admin`. Peran lain melihat "Akses tidak diizinkan". Operator bisa membaca pemakaian kuota di [Kuota, dashboard, dan ambang alert](pemantauan.md), tetapi tidak mengubah pool.

Urutan kerja yang disarankan: buat provider, lalu satu upstream pool untuk setiap akun provider itu, lalu downstream pool yang dikaitkan ke satu atau beberapa upstream pool, lalu endpoint yang memakai downstream pool.

## Upstream pool

"Upstream pool" menampilkan kolom "Nama", "Provider", "Kuota" (kuota harian, ditulis "N / hari"), "Status" ("Aktif" atau "Nonaktif"), "Kesehatan", dan "Aksi" ("Ubah", "Nonaktifkan" atau "Aktifkan"). Dua akun dari provider yang sama dibedakan lewat "Nama". Pilih "Tambah upstream pool" untuk membuat yang baru. Halaman form punya tab "Kuota dan laju" dan "Anti-pola", dan untuk pool yang sudah tersimpan juga tab "Secret akun" (lihat [Provider dan secret](provider-dan-secret.md)).

### Mengisi form

Setiap simpan menggantikan seluruh konfigurasi pool, jadi form selalu memuat semua isian. Tujuh isian di tabel pertama tidak punya nilai bawaan dan wajib diisi. Isian di tabel kedua punya nilai bawaan saat membuat pool baru.

| Isian | Tab | Aturan |
|---|---|---|
| "Nama akun" | "Kuota dan laju" | Opsional, 1 sampai 200 karakter, tidak boleh sama dengan nama akun lain. Kosong berarti nama lama dipakai terus, dan akun baru diberi nama upstream-ID. |
| "Provider" | "Kuota dan laju" | Wajib. Hanya provider yang sudah tersimpan. |
| "Kuota harian (request)" | "Kuota dan laju" | Bilangan bulat, minimal 1. |
| "Rate limit per jam (request)" | "Kuota dan laju" | Bilangan bulat, minimal 1. |
| "Porsi maksimal sync (%)" | "Kuota dan laju" | 0 sampai 100. Bila sync sepi, async boleh memakai sisanya. Sync di atas porsi ditolak 429. |
| "Ambang konkurensi (request)" | "Anti-pola" | Bilangan bulat, minimal 1. Jumlah maksimum request yang berjalan bersamaan ke upstream ini. |
| "Jeda minimum (ms)" | "Anti-pola" | Bilangan bulat 0 sampai 60.000. |
| "Jeda maksimum (ms)" | "Anti-pola" | Bilangan bulat 0 sampai 60.000, tidak boleh lebih kecil dari jeda minimum. |

Jeda acak antar-pengiriman dipilih di antara minimum dan maksimum. Jeda hanya berlaku untuk request async. Request sync tidak diacak dan tidak diberi jeda, tetapi tetap dihitung di kuota. Jeda minimum maupun maksimum juga tidak boleh melebihi 3.600.000 dibagi rate limit per jam (dalam ms), supaya rate limit per jam tetap bisa tercapai. Layar menampilkan batas hitungannya di pesan "Jeda paling lama ... ms agar rate limit per jam tercapai."

| Isian | Bawaan | Aturan |
|---|---|---|
| "Periode kuota" | "24 jam bergulir" | Pilihan "24 jam bergulir" atau "Hari kalender". "Hari kalender" mewajibkan alasan. |
| "Jam reset (0 sampai 23)" | 0 | Bilangan bulat 0 sampai 23. |
| "Zona waktu reset" | Asia/Jakarta | Server hanya menerima Asia/Jakarta, Asia/Pontianak, Asia/Makassar, Asia/Jayapura, dan UTC. |
| "Percobaan per request (1 sampai 5)" | 3 | Bilangan bulat 1 sampai 5. |
| "Dasar backoff (detik)" | 5 | Bilangan bulat 1 sampai 300. |
| "Batas atas backoff (detik)" | 300 | Bilangan bulat 1 sampai 3600, tidak boleh lebih kecil dari dasar backoff. |
| "Anggaran retry minimum per jam" | 20 | Bilangan bulat 0 sampai 10.000. |
| "Rasio anggaran retry (0 sampai 0,5)" | 0,1 | 0 sampai 0,5. |
| "Margin kuota (0,001 sampai 0,2)" | 0,01 | 0,001 sampai 0,2. |

Di bagian "Alasan", "Alasan perubahan" wajib saat mengubah pool yang sudah ada dan saat memakai "Hari kalender", 10 sampai 500 karakter. Alasan dicatat di audit konfigurasi. Setelah disimpan muncul "Upstream pool disimpan."

Bila ada isian yang tidak sah, layar menampilkan "N isian perlu diperbaiki" dan membuka tab tempat isian itu berada. Bila server menolak isian yang tidak ada di form, muncul "Server menolak N isian lain yang tidak ada di form ini."

### Kesehatan akun

Router mencatat keadaan setiap akun dari hasil panggilannya ke provider. Kolom "Kesehatan" di daftar, dan isian "Kesehatan akun" di form pool yang sudah tersimpan, menampilkan keadaan itu beserta penyebab terakhirnya. Layar ini hanya untuk `platform_admin`. Operator membaca keadaan yang sama di kolom "Status akun" pada [Dashboard](pemantauan.md).

| Label | Artinya |
|---|---|
| "Sehat" | Akun menerima request seperti biasa. |
| "Istirahat sampai ..." | Provider membalas 429 atau kuota provider habis. Akun tidak dipilih sampai waktu itu. |
| "Terbuka sampai ..." | Pemutus sirkuit terbuka setelah autentikasi ditolak atau kegagalan sementara berulang. Akun tidak dipilih sampai waktu itu. |
| "Setengah terbuka" | Satu request sedang menguji akun. Request lain tidak dikirim ke sana. |
| "Status tidak tersedia" | Keadaan tidak bisa dibaca saat ini (misalnya Redis tidak tersedia). Bagian layar lain tetap bisa dipakai. |

Label menampilkan keadaan yang tersimpan, dan keadaan itu hanya berubah oleh lalu lintas. Setelah batas waktu "Istirahat" atau "Terbuka" lewat, label tetap bisa menunjukkan keadaan itu (tampil sebagai "Istirahat selesai" atau "Terbuka, menunggu uji coba"), padahal pemilihan akun sudah memperlakukan akun itu sebagai tersedia: request berikutnya masuk, dan hasilnya menutup atau membuka lagi akun itu. Menulis atau menghapus secret akun mengulang keadaan akun dari awal.

Kesehatan hanya memengaruhi downstream pool dengan dua akun aktif atau lebih. Downstream pool dengan satu akun tidak membaca keadaan ini dan berjalan seperti sebelumnya.

### Mengganti nama akun

Ubah isian "Nama akun", isi "Alasan perubahan", lalu simpan. Nama tampil di daftar, di pilihan akun pada downstream pool, dan di [Dashboard](pemantauan.md). Nama yang sudah dipakai akun lain ditolak dengan "Nama ini sudah dipakai akun lain."

### Menonaktifkan dan mengaktifkan upstream pool

"Nonaktifkan" membuka dialog "Nonaktifkan upstream pool?" dengan "Perkiraan terdampak", yang dihitung saat dialog dibuka. Dialog menyebut:

- Berapa request yang sudah diteruskan ke pool ini tetapi belum dicoba, yang akan dibatalkan (cancelled). Request ini belum pernah dikirim ke provider dan tidak memakai kuota.
- Berapa request yang menunggu percobaan ulang, yang akan ditandai gagal (failed) dan tidak dicoba lagi. Kuota yang sudah terpakai tidak dikembalikan.
- Berapa request yang menunggu dan akan dipindah ke akun aktif lain pada downstream pool yang sama. Request ini tidak dibatalkan dan tetap diproses. Angka ini hanya muncul bila ada, dan tidak ikut dihitung di dua angka di atas.
- Berapa downstream pool yang memakai pool ini.

Pemindahan hanya terjadi bila downstream pool request itu masih punya rute aktif lain: sakelar "Aktif di pool ini" hidup dan akunnya aktif. Bila tidak ada, request diperlakukan seperti dijelaskan di atas (dibatalkan atau digagalkan). Pemindahan tidak membuat percobaan baru dan tidak mengembalikan kuota yang sudah terpakai. Request yang sedang berjalan di akun itu diselesaikan seperti biasa.

Paling lambat 30 detik setelah konfirmasi, request baru dari downstream pool yang memakai pool ini tidak lagi diteruskan ke pool ini. Request itu dilayani upstream pool aktif lain. Bila ini upstream pool aktif terakhir untuk minimal satu downstream pool, dialog memberi peringatan: request baru ke downstream pool itu ditolak dengan 503. Request menunggu yang belum diteruskan tidak dibatalkan. Request itu tetap menunggu, masih bisa dibatalkan client, dan diproses bila ada upstream pool aktif sebelum TTL habis. Bila tidak ada, request berakhir kedaluwarsa (expired). Untuk menghentikan request yang menunggu, nonaktifkan downstream pool.

Isi "Alasan penonaktifan", 10 sampai 500 karakter, lalu pilih "Nonaktifkan pool". Hasil tampil sebagai "Upstream pool ... dinonaktifkan: N dibatalkan, M digagalkan." dan, bila ada request yang dipindah, ditambah "K dipindahkan ke akun lain." Aksi tercatat di audit konfigurasi. "Aktifkan" berlaku langsung ("Upstream pool ... diaktifkan.") dan hanya untuk request baru.

## Downstream pool

"Downstream pool" menampilkan kolom "Nama", "Upstream pool" (nama akun yang dilayani, dan strategi bila ada dua akun atau lebih), "TTL antrean", "Status", dan "Aksi" ("Buka", "Nonaktifkan" atau "Aktifkan"). Pilih "Tambah downstream pool" untuk membuat yang baru. Menyimpan pool dari konsol selalu mengirim seluruh daftar akun dan strateginya, jadi pool dengan beberapa akun tidak pernah diciutkan menjadi satu akun.

### Mengisi form

| Isian | Aturan |
|---|---|
| "Nama" | Wajib, paling panjang 200 karakter. |
| "Akun N" | Wajib, pilih satu upstream pool (ditulis nama akun dan provider-nya). Satu akun tidak boleh dipilih dua kali, dan semua akun dalam satu pool harus dari provider yang sama. |
| "TTL antrean (jam)" | Opsional. Kosong berarti 24 jam. Harus lebih dari 0 (boleh pecahan), dan server menolak hasil konversi detik di luar 1 sampai 2.147.483.647. Perubahan hanya berlaku untuk request baru. |
| "Jenis alokasi" | "Tanpa alokasi" (bawaan), "Jumlah tetap per periode", atau "Persen dari kuota efektif". |
| "Jumlah request per periode" | Muncul untuk "Jumlah tetap per periode". Bilangan bulat, minimal 1. |
| "Persen kuota efektif (0,01 sampai 100)" | Muncul untuk "Persen dari kuota efektif". |
| "Sifat anggaran" | Wajib bila ada alokasi: "Reserved: hanya dipakai pemiliknya" atau "Shareable: boleh dipinjam downstream pool lain". |
| "Boleh meminjam sisa kuota dan anggaran shareable" | Kotak centang. |
| "Alasan perubahan" | Wajib saat mengubah pool yang sudah ada, 10 sampai 500 karakter. |

Tanpa alokasi, pool memakai sisa kuota dan boleh meminjam. Server menolak penyimpanan bila total alokasi downstream pool melebihi kuota efektif upstream pool, dengan pesan "Total alokasi melebihi kuota efektif sebanyak N request." Setelah disimpan muncul "Downstream pool ... disimpan." Pilih "Kembali ke daftar" untuk keluar.

### Beberapa akun dalam satu pool

Bagian "Rute akun" memuat satu baris per akun. Pool baru mulai dengan satu baris, dan di situ strategi tidak tampil. Pilih "Tambah akun" untuk menambah baris (maksimal 10, lalu tombolnya mati dan muncul "Maksimal 10 akun per pool."), dan "Hapus" pada sebuah baris untuk membuangnya. Bila tinggal satu baris, strategi tersembunyi lagi dan nilainya tetap tersimpan.

Setiap baris punya:

| Isian | Aturan |
|---|---|
| "Akun N" | Upstream pool yang dilayani baris ini. |
| "Prioritas akun N" | Hanya tampil bila strategi "Urutan prioritas" dan ada dua akun atau lebih. Bilangan bulat 1 sampai 100. Angka kecil dicoba lebih dulu. |
| "Bobot akun N" | Hanya tampil bila strategi "Berbobot" dan ada dua akun atau lebih. Bilangan bulat 1 sampai 1000. Bobot besar lebih sering dipilih. |
| "Aktif di pool ini" | Sakelar. Minimal satu akun harus aktif. |

Pilihan "Strategi pemilihan akun" (tampil dari dua akun):

| Strategi | Cara kerja |
|---|---|
| "Urutan prioritas" | Akun berprioritas 1 dicoba lebih dulu. Akun berikutnya dipakai hanya bila akun sebelumnya menolak (kuota habis, rate limit, atau sedang istirahat), jadi beban di atas kapasitas akun pertama melimpah ke akun kedua. |
| "Bergiliran (round robin)" | Akun dipakai bergiliran. Akun yang menolak dilewati. |
| "Berbobot" | Akun dipilih acak menurut bobot. Akun yang menolak dilewati. |

Satu request sync paling banyak dicoba di dua akun: bila akun pertama menjawab dengan penolakan eksplisit (rate limit, autentikasi ditolak, atau kuota provider habis), request dicoba satu kali lagi di akun lain. Percobaan ulang request async menghindari akun yang baru gagal bila ada akun lain.

Alokasi anggaran hanya untuk pool dengan satu akun. Dengan dua akun atau lebih, bagian "Alokasi anggaran" hanya menampilkan penjelasan, dan alokasi yang sebelumnya diisi pada akun pertama dihapus saat Anda menyimpan (layar memberi peringatan lebih dulu).

### Sakelar akun dan menonaktifkan upstream pool

Dua hal ini berbeda:

- Sakelar "Aktif di pool ini" hanya mengeluarkan satu akun dari rotasi satu downstream pool. Tidak ada request yang dibatalkan atau dipindah, dan akun itu tetap melayani downstream pool lain.
- "Nonaktifkan" pada upstream pool (K-20) mematikan akun itu untuk semua downstream pool. Request yang menunggu dipindah ke akun aktif lain bila ada, atau dibatalkan atau digagalkan bila tidak ada, seperti dijelaskan di [Menonaktifkan dan mengaktifkan upstream pool](#menonaktifkan-dan-mengaktifkan-upstream-pool).

### Bila semua akun sedang bermasalah

Pada pool dengan dua akun aktif atau lebih, request sync yang tidak mendapat akun dijawab menurut penyebabnya: 429 `quota_exhausted` bila kuota semua akun habis, 429 `sync_share_exhausted` bila ada akun yang menolak karena batas laju, dan 503 `service_unavailable` dengan `Retry-After` (waktu pulih tercepat) bila setiap akun yang masih punya kuota sedang istirahat atau terbuka. Request async tetap diterima dan menunggu di antrean sampai ada akun yang pulih atau TTL habis. Untuk memantau keadaan ini lihat [Dashboard](pemantauan.md).

### Menonaktifkan dan mengaktifkan downstream pool

"Nonaktifkan" membuka dialog "Nonaktifkan downstream pool?" dengan bagian "Dampak penonaktifan". Dialog menyebut:

- Berapa request yang masih mengantre, yang akan dibatalkan dengan alasan "pool nonaktif". Request ini tidak dikirim ke upstream pool dan tidak memakai kuota.
- Request yang sudah dikirim ke upstream pool tidak berubah. Client yang punya webhook menerima status "Dibatalkan" (cancelled), dan PoolRouter mengulang pengiriman untuk kegagalan sementara.
- Berapa request yang menunggu retry, yang akan digagalkan.

Request baru ke downstream pool yang nonaktif ditolak dengan 503. Isi "Alasan penonaktifan", 10 sampai 500 karakter, lalu pilih "Nonaktifkan pool". Hasil tampil sebagai "Downstream pool ... dinonaktifkan: N dibatalkan, M digagalkan." "Aktifkan" berlaku langsung dan hanya untuk request baru. Request yang sudah dibatalkan atau gagal tidak hidup lagi, dan client perlu mengirim request baru.

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Wajib diisi." | Isian wajib kosong. | Isi isian yang ditandai. |
| "Harus antara ... dan ..." | Nilai di luar rentang. | Isi nilai dalam rentang. |
| "Jeda maksimum tidak boleh lebih kecil dari jeda minimum." | Jeda terbalik. | Perbaiki dua nilai itu. |
| "Batas atas backoff tidak boleh lebih kecil dari ... detik (dasar backoff)." | Batas atas backoff di bawah dasar backoff. | Naikkan batas atas. |
| "Tulis alasan 10 sampai 500 karakter." | Alasan kosong atau di luar batas. | Perbaiki alasan. |
| "TTL harus bilangan lebih dari 0 jam, atau kosongkan." | TTL nol atau bukan angka. | Isi angka positif atau kosongkan. |
| "Total alokasi melebihi kuota efektif..." | Jumlah alokasi terlalu besar. | Kecilkan alokasi atau naikkan kuota upstream pool. |
| "Jumlah akun harus 1 sampai 10." | Daftar akun kosong atau lebih dari 10. | Tambah atau hapus baris. |
| "Akun ini sudah dipilih di baris lain." | Satu akun dipilih dua kali. | Pilih akun lain atau hapus barisnya. |
| "Semua akun dalam satu pool harus dari provider yang sama." | Dua akun berasal dari provider berbeda. | Ganti akun yang ditandai. |
| "Minimal satu akun harus aktif." | Semua sakelar "Aktif di pool ini" mati. | Hidupkan minimal satu. |
| "Akun ini tidak ditemukan. Pilih akun lain." | Akun dihapus sesudah daftar dimuat. | Muat ulang halaman dan pilih akun lain. |
| "Alokasi anggaran belum didukung untuk pool dengan dua akun atau lebih." | Server menolak alokasi pada pool multi akun. | Kosongkan alokasi, atau pakai satu akun. |
| "Server menolak nilai ini." | Server menolak isian di luar aturan layar, misalnya zona waktu yang tidak dikenal. | Periksa isian yang ditandai. |
