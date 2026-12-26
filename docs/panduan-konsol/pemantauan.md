---
title: Kuota, dashboard, dan ambang alert
sidebar_position: 8
---

Tiga menu di kelompok Pemantauan ini untuk membaca kondisi PoolRouter: "Kuota", "Dashboard", dan "Ambang alert". Platform admin dan operator bisa membukanya. Semuanya hanya baca, kecuali "Ambang alert" yang bisa diubah platform admin. Auditor dan client owner tidak melihat menu ini.

## Kuota

"Kuota" menampilkan pemakaian kuota setiap upstream pool pada saat ini. Angkanya dihitung dari database dari jumlah percobaan ke provider, bukan dari log transaksi, jadi selisih kecil dengan log transaksi bisa terjadi. Layar mengatakannya sendiri: "Angka dihitung dari jumlah percobaan ke Dukcapil. Selisih kecil dengan log transaksi bisa terjadi."

Untuk setiap pool ada tiga bagian:

| Bagian | Artinya |
|---|---|
| "Hari ini" | Kuota harian yang terpakai, sisanya, dan jam reset ("reset ..."). |
| "Jam berjalan" | Pemakaian terhadap rate limit per jam, untuk jam yang sedang berjalan. |
| "Porsi sync" | Request sync yang terpakai dibanding batas per jam. Penanda "Aman" tampil di bawah 80 persen, "Hampir habis" mulai 80 persen, dan "Habis" mulai 100 persen. Bila batasnya 0, pemakaian berapa pun sudah "Habis". |

Pemilih "Pool" di atas menyaring ke satu pool, dan "Semua" menampilkan semua pool. Bila ada lebih dari satu pool, setiap bagian diberi judul berisi nama pool dan waktu penghitungan. Pilih "Muat ulang" untuk membaca ulang. Bila pembacaan ulang gagal, angka lama tetap tampil dengan keterangan "Data lama ditampilkan. Terakhir dimuat ...".

Daftar pool di pemilih dan nama pool di judul diambil dari data upstream pool dan provider, yang hanya bisa dibaca platform admin. Pada akun operator, pemilih hanya berisi "Semua" dan pool diberi label 8 karakter awal ID-nya.

Bila belum ada upstream pool, layar menampilkan "Belum ada upstream pool" dengan tautan "Atur upstream pool". Pool dibuat oleh platform admin, lihat [Upstream dan downstream pool](pool.md).

## Dashboard

"Dashboard" (judul layar "Dashboard monitoring") menampilkan angka kesehatan sistem yang dibaca dari Prometheus. Layar ini tidak menyimpan angka sebelumnya: bila pembacaan gagal, tidak ada angka lama yang tersisa.

Pilih "Jendela waktu" "1 jam" atau "24 jam". Jendela memengaruhi percobaan, galat, pengiriman webhook, dan data balikan gagal permanen. Antrean, umur request tertua, DLQ, dan data balikan tertunda adalah nilai saat ini dan tidak berubah saat jendela diganti. Pilih "Muat ulang" untuk membaca ulang. Waktu penghitungan tampil di atas hasil.

| Bagian | Isi |
|---|---|
| "Upstream pool" | Per akun (nama akun): "Percobaan", "Galat per kelas", "Antrean per status" (Queued, Dispatched, In flight), "Request tertua", "Status akun", dan "Rute dipilih". |
| "Antrean pesan dan data balikan" | "Pesan di DLQ", "Data balikan tertunda", dan "Data balikan gagal permanen". |
| "Pengiriman webhook" | Jumlah pengiriman per hasil: "Terkirim", "Gagal: respons HTTP", "Gagal: jaringan", "Ditolak allowlist", "Gagal: internal". |

"Status akun" adalah nilai saat ini: "Sehat", "Istirahat", "Terbuka", atau "Setengah terbuka" (arti tiap label ada di [Upstream dan downstream pool](pool.md)). Dashboard tidak memuat batas waktunya, jadi labelnya polos tanpa kata "sampai". Batas waktu dan penyebab terakhir ada di daftar dan form upstream pool (hanya `platform_admin`). Label menunjukkan keadaan yang tersimpan, jadi "Istirahat" atau "Terbuka" bisa tetap tampil sesudah masa istirahatnya lewat, padahal pemilihan akun sudah memperlakukannya sebagai tersedia. "Rute dipilih" adalah berapa kali pemilih rute memberi token kepada akun itu dalam jendela waktu, pada downstream pool dengan dua rute aktif atau lebih. Bandingkan angkanya antar akun satu provider untuk melihat pembagian beban. Pool yang hanya melayani downstream pool satu akun tidak punya angka ini dan tampil "Data tidak tersedia". Bila semua akun sebuah downstream pool tidak bisa menerima request selama 5 menit, alert `PoolRouterSemuaAkunTerbuka` menyala (lihat [runbook pemantauan](../runbook/pemantauan.md)).

Kelas galat yang dihitung per pool: "Waktu habis", "Koneksi gagal", "Galat TLS", "Respons tidak valid", "Autentikasi ditolak", "Kuota provider habis", "Rate limit provider", "Gangguan sementara di provider", dan "Lainnya". Nilai yang tidak tersedia tampil "Data tidak tersedia", bukan 0. Kuota tidak diulang di sini, ada tautan "Buka halaman Kuota".

Bila layar menampilkan "Data monitoring tidak tersedia", Prometheus belum dikonfigurasi, tidak terjangkau, atau terlalu lambat (batas dua detik). Pilih "Coba lagi", dan hubungi tim platform bila berulang. Alamat Prometheus diatur operator deployment lewat `POOLROUTER_PROMETHEUS_URL`.

## Ambang alert

"Ambang alert" menampilkan lima nilai ambang yang dibaca aturan alert Prometheus. Daftarnya tetap lima, tidak bisa ditambah atau dihapus.

| Ambang | Satuan | Rentang yang diterima | Nilai awal |
|---|---|---|---|
| "Peringatan bila kuota terpakai mencapai" | rasio | 0,50 sampai 0,99 | 0,80 |
| "Kritis bila kuota terpakai mencapai" | rasio | 0,51 sampai 1,00 | 0,95 |
| "Alert bila pesan DLQ di atas" | pesan | 0 sampai 10.000 | 0 |
| "Alert bila sisa umur kredensial di bawah" | hari | 1 sampai 365 | 30 |
| "Alert bila admin dengan MFA aktif di bawah" | admin | 1 sampai 10 | 2 |

Nilai awal berasal dari migrasi database dan bisa sudah diubah di lingkungan Anda. Kolom "Nilai", "Batas bawah", "Batas atas", dan "Diubah" di layar menunjukkan keadaan sebenarnya. Operator hanya melihat daftar ini. Kolom "Aksi" dengan tombol "Ubah" hanya ada untuk platform admin.

### Mengubah ambang (platform admin)

1. Pilih "Ubah" pada baris ambang. Dialog "Ubah ambang: ..." terbuka.
2. Isi "Nilai baru". Ambang rasio ditulis paling banyak dua desimal, misalnya 0,85. Ambang lain berupa bilangan bulat.
3. Isi "Alasan perubahan", 10 sampai 500 karakter.
4. Pilih "Simpan ambang". Muncul "Ambang ... tersimpan."

Aturan yang diperiksa:

- Nilai harus berada di antara batas bawah dan batas atas pada tabel.
- "Peringatan bila kuota terpakai mencapai" harus lebih rendah dari ambang kritis, dan ambang kritis harus lebih tinggi dari peringatan.
- Alasan wajib.

Perubahan dicatat di audit konfigurasi dan hanya mengubah angka yang dibaca aturan alert. Nilai baru sampai ke aturan dalam sekitar 10 detik, lalu berlaku pada evaluasi aturan berikutnya. Build ini belum punya kanal notifikasi, jadi tidak ada email atau push yang terkirim saat alert menyala. Layar menampilkan pemberitahuan "Belum ada kanal notifikasi di build ini".

## Dashboard lalu lintas dan isu

Halaman Dashboard (untuk `platform_admin` dan `operator`) membaca agregat lalu lintas langsung dari PostgreSQL serta status kesehatan akun langsung dari Redis. Tersedia 5 jendela waktu (`15m`, `1h`, `6h`, `24h`, `7d`), filter opsional (`Client`, `Upstream pool`, `Endpoint`), serta refresh otomatis (`Mati`, `15s`, `30s`):

1. **Ringkasan KPI**: total permintaan, percobaan upstream, tingkat berhasil (%), galat upstream, penolakan gerbang, latensi p50/p95, dan antrean aktif.
2. **Grafik tren**: distribusi trafik & galat per bucket waktu serta tren latensi p50/p95.
3. **Kesehatan akun & lalu lintas upstream pool**: distribusi HTTP `2xx`/`4xx`/`5xx`/tanpa HTTP, p95, galat per kelas, antrean aktif, umur terlama, serta status circuit breaker Redis. Bila Redis tidak tersedia, banner peringatan muncul dan kolom kesehatan akun menampilkan "Data tidak tersedia" tanpa menggagalkan halaman.
4. **Rincian masalah**: breakdown per client, per status HTTP/error class, dan per alasan penolakan gerbang.
5. **Isu terbaru (30 terakhir)**: daftar kegagalan upstream dan penolakan gerbang terbaru; tautan ke detail transaksi (`/log/<kode>`) hanya ditampilkan untuk `operator`.

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Kuota belum bisa dimuat" | Pembacaan kuota gagal. | Pilih "Coba lagi". |
| "Data monitoring tidak tersedia" | Pembacaan PostgreSQL gagal atau timeout. | Pilih "Coba lagi", lalu hubungi tim platform bila berulang. |
| "Status kesehatan akun Redis sedang tidak tersedia" | Redis tidak merespons; metrik PostgreSQL tetap tampil. | Periksa konektivitas Redis bila berlanjut. |
| "Ambang belum tersedia" | Server tidak mengirim ambang. | Muat ulang halaman, atau hubungi platform admin. |
| "Peringatan harus di bawah kuota kritis (...)" | Urutan dua ambang kuota terbalik. | Ubah nilainya, atau ubah ambang kritis lebih dulu. |
| "Nilai harus antara ... dan ..." | Nilai di luar rentang. | Isi nilai dalam rentang. |

## PoolRouterSemuaAkunTerbuka

Penjelasan alert ini ada di [runbook pemantauan](../runbook/pemantauan.md#poolroutersemuaakunterbuka).
