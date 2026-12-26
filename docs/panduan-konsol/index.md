---
title: Panduan konsol admin
sidebar_position: 0
---

Panduan ini untuk orang yang memakai konsol admin PoolRouter di peramban. Isinya menjelaskan cara masuk, peran yang ada, dan satu halaman panduan untuk setiap layar. Panduan integrasi bagi tim client (memanggil API PoolRouter) ada di tempat lain dan tidak dibahas di sini.

## Mulai dari mana

1. Minta akun kepada platform admin, atau, untuk deployment yang baru dibuat, kepada operator yang memasangnya.
2. Masuk, lihat [Masuk ke konsol admin](konsol-masuk.md).
3. Cari tahu peran Anda dari tabel di bawah, lalu buka halaman panduan untuk menu yang tampil di sisi kiri.
4. Ganti kata sandi bila perlu dan pertimbangkan [verifikasi dua langkah](verifikasi-dua-langkah.md). Lihat [Akun, bahasa, dan sesi](akun-dan-sesi.md).

### Login pertama platform admin

Platform admin pertama tidak dibuat dari konsol. Job `migrate` pada deployment membuatnya dari variabel `POOLROUTER_BOOTSTRAP_ADMIN_USERNAME` dan `POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD`, dan hanya bila belum ada satu pun akun admin. Kata sandi itu minimal 15 karakter. Operator yang menjalankan deployment memberi Anda nama pengguna dan kata sandinya, lalu menghapus kedua variabel itu dari file env (lihat runbook deploy).

Akun pertama ini tidak dipaksa mengganti kata sandi saat masuk. Pemaksaan hanya berlaku untuk akun yang dibuat atau direset dari layar "Pengguna dan peran": akun seperti itu melihat layar "Ganti kata sandi sementara" sebelum bisa memakai menu lain. Karena kata sandi akun pertama pernah tersimpan di file env, ganti sendiri dari "Keamanan akun" setelah masuk.

Akun pertama hanya memegang peran `platform_admin`. Menu platform admin tidak memuat log transaksi maupun layar auditor, jadi buat akun terpisah untuk operator dan auditor lewat [Mengelola pengguna dan peran](kelola-pengguna.md).

## Peran

Ada empat peran. Menu yang tampil di konsol mengikuti peran Anda, dan API tetap menolak tindakan di luar peran itu dengan "Akses tidak diizinkan" (403). Percobaan yang ditolak dicatat.

| Peran | Untuk siapa | Yang tampil di menu |
|---|---|---|
| `platform_admin` | Pengelola konfigurasi platform | Pemantauan: "Kuota", "Dashboard", "Ambang alert". Konfigurasi: "Provider", "Endpoint", "Secret", "Upstream pool", "Downstream pool", "Allowlist webhook". Client: "Client dan kredensial". Kepatuhan: "Pengguna dan peran". |
| `operator` | Pemantau operasional harian | Pemantauan: "Log transaksi", "Kuota", "Dashboard", "Ambang alert" (ambang hanya bisa dibaca). |
| `auditor` | Pemeriksa data dan akses | Pemantauan: "Log transaksi". Kepatuhan: "Audit akses", "Pencarian log per NIK", "Restore arsip". |
| `client_owner` | Pemilik satu client (aplikasi pemanggil) | Client: "Client dan kredensial", terbatas pada client milik akunnya. |

Semua peran juga punya menu akun di dasar menu: "Keamanan akun", "Bahasa", dan "Keluar".

Layar pertama yang terbuka setelah masuk adalah item pertama menu Anda: "Kuota" untuk platform admin, "Log transaksi" untuk operator dan auditor, "Client dan kredensial" untuk client owner.

Satu akun bisa memegang lebih dari satu peran, tetapi konsol hanya menampilkan menu satu peran, dengan urutan prioritas `platform_admin`, `auditor`, `operator`, `client_owner`. Menu peran lain tidak muncul di akun yang sama.

### Siapa boleh apa

| Area | platform_admin | operator | auditor | client_owner |
|---|---|---|---|---|
| Kuota, Dashboard | Lihat | Lihat | Tidak | Tidak |
| Ambang alert | Lihat dan ubah | Lihat | Tidak | Tidak |
| Log transaksi | Tidak | Lihat (NIK tersamar) | Lihat (NIK tersamar), buka payload | Tidak |
| Pencarian NIK, audit akses, restore arsip | Tidak | Tidak | Ya | Tidak |
| Provider, endpoint, secret, pool, allowlist webhook | Lihat dan ubah | Tidak | Tidak | Tidak |
| Client (daftar, detail) | Lihat dan ubah | Tidak | Tidak | Lihat client sendiri |
| Kredensial client | Buat, cabut | Tidak | Tidak | Buat dan cabut untuk client sendiri |
| Webhook client | Ubah alamat, rotasi secret | Tidak | Tidak | Ubah alamat, rotasi secret untuk client sendiri |
| Pengguna dan peran | Ya | Tidak | Tidak | Tidak |

## Aturan yang sama di banyak layar

- Alasan. Hampir semua perubahan konfigurasi dan semua pembukaan data sensitif meminta alasan 10 sampai 500 karakter. Alasan masuk ke audit.
- Secret tampil sekali. Secret kredensial client, secret webhook, dan kata sandi sementara hanya ditampilkan satu kali saat dibuat. Salin sebelum menutup dialog. Nilai secret provider tidak pernah ditampilkan sama sekali.
- Verifikasi ulang MFA. Bila akun Anda memakai TOTP, sejumlah operasi sensitif meminta kode yang masih segar (15 menit). Daftar lengkapnya ada di [Verifikasi dua langkah](verifikasi-dua-langkah.md).
- Menonaktifkan sesuatu. Menonaktifkan client, kredensial, provider, endpoint, atau pool menampilkan pratinjau dampak dan meminta alasan. Perubahan pada client, provider, endpoint, dan pool berlaku paling lambat 30 detik setelah Anda mengonfirmasi. Pencabutan kredensial berlaku segera (401), dan upstream pool yang bukan satu-satunya yang aktif tidak menolak request, melainkan dilewati dan request dialihkan ke upstream pool aktif lain.
- Waktu. Tanggal dan jam di layar memakai WIB.

## Daftar halaman

| Halaman | Isi | Peran |
|---|---|---|
| [Masuk ke konsol admin](konsol-masuk.md) | Layar masuk, mode kata sandi, SSO, umur sesi | Semua |
| [Verifikasi dua langkah (TOTP)](verifikasi-dua-langkah.md) | Mengaktifkan TOTP dan kode pemulihan | Semua |
| [Menautkan akun SSO](tautan-sso.md) | Menautkan akun ke identitas SSO | Semua |
| [Akun, bahasa, dan sesi](akun-dan-sesi.md) | Ganti kata sandi, bahasa tampilan, peringatan sesi | Semua |
| [Mengelola pengguna dan peran](kelola-pengguna.md) | Membuat akun, memberi dan mencabut peran | platform_admin |
| [Menyiapkan SSO (operator)](operator-sso.md) | Variabel dan urutan kerja SSO | Operator deployment |
| [Log transaksi](log-transaksi.md) | Mencari transaksi, membuka payload | operator, auditor |
| [Kuota, dashboard, dan ambang alert](pemantauan.md) | Pemantauan kuota dan kesehatan sistem | platform_admin, operator |
| [Client dan kredensial](client-dan-kredensial.md) | Client, limiter, kredensial, endpoint yang boleh diakses | platform_admin, client_owner |
| [Webhook client dan allowlist](webhook.md) | Alamat webhook, secret tanda tangan, daftar domain | platform_admin, client_owner |
| [Provider dan secret](provider-dan-secret.md) | Provider, template, parameter, secret | platform_admin |
| [Endpoint](endpoint.md) | Endpoint, parameter literal, kontrak metadata | platform_admin |
| [Upstream dan downstream pool](pool.md) | Akun, strategi pemilihan akun, kuota, rate limit, retry, alokasi, kesehatan akun | platform_admin |
| [Audit akses dan pencarian NIK](audit-dan-nik.md) | Membaca audit, mencari log per NIK, ekspor | auditor |
| [Restore arsip log](restore-arsip.md) | Memulihkan log lama dari arsip | auditor |
