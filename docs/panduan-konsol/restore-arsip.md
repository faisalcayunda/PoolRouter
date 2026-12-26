---
title: Restore arsip log
sidebar_position: 15
---

Log transaksi lama dipindahkan dari data online ke arsip. Menu "Restore arsip" (kelompok Kepatuhan, judul layar "Restore arsip log") memulihkan sebagian log arsip itu supaya bisa dicari di [Pencarian log per NIK](audit-dan-nik.md). Menu ini hanya untuk peran `auditor`. Hasil restore hanya terlihat oleh auditor yang memintanya dan dihapus otomatis saat kedaluwarsa.

## Arsip tidak selalu aktif

Jalur arsip log mati secara bawaan. Jalur ini baru berjalan bila operator deployment mengisi seluruh variabel `POOLROUTER_ARSIP_*` (bucket penyimpanan objek, dua pasang kunci akses, dan kunci enkripsi arsip). Satu variabel terisi berarti semuanya wajib. Langkahnya ada di runbook `docs/runbook/arsip-log.md`. Tanyakan kepada operator deployment apakah arsip sudah dinyalakan di lingkungan Anda. Karena semua komponen memakai satu akun database, jalur arsip harus tetap mati di staging dan produksi (amandemen ADR-0001 bagian 7.2), jadi di sana layar ini wajar melaporkan layanan tidak tersedia.

## Membuat permintaan restore

1. Buka "Restore arsip". Bagian "Permintaan baru" ada di atas daftar.
2. Pilih "Provider" yang lognya mau dipulihkan.
3. Pilih "Rentang tanggal (WIB)". Kedua tanggal ikut dihitung.
4. Isi "NIK (opsional)" bila hanya satu NIK yang dibutuhkan. Diisi: hanya baris NIK itu yang dipulihkan. Kosong: semua baris dalam rentang. NIK tidak disimpan, tidak masuk ke URL, dan kolom ini dikosongkan setelah dikirim.
5. Isi "Alasan (10 sampai 500 karakter)", misalnya nomor tiket atau tujuan pemeriksaan. Alasan dicatat di audit akses.
6. Pilih "Minta restore". Bila akun Anda memakai TOTP dan kode terakhir lebih lama dari 15 menit, masukkan kode di dialog verifikasi ulang. Setelah diterima muncul "Permintaan restore masuk antrean".

Layar juga bisa dibuka dari tautan yang sudah mengisi tanggal dan provider (misalnya dari peringatan di pencarian NIK). Tautan seperti itu tidak pernah membawa NIK.

### Batas rentang

| Kondisi | Rentang paling panjang |
|---|---|
| Dengan NIK | 12 bulan |
| Tanpa NIK | 7 hari |

Angka ini bawaan dan berasal dari setelan platform. Bila server memakai angka lain, jawaban server yang berlaku. Rentang yang terlalu panjang ditolak dengan "Rentang terlalu panjang. Persempit tanggalnya." Pesan yang lebih spesifik adalah "Dengan NIK, rentang paling panjang N bulan." dan "Tanpa NIK, rentang paling panjang N hari."

Satu auditor paling banyak punya 5 permintaan aktif (berstatus antre, berjalan, atau siap) pada saat yang sama.

## Daftar permintaan

"Permintaan restore Anda" menampilkan permintaan Anda sendiri, yang terbaru di atas. Saring dengan "Status" ("Semua status" menampilkan semua). Pilih "Muat lebih banyak" untuk halaman berikutnya. Selama ada permintaan yang antre atau berjalan, daftar diperbarui otomatis tiap 10 detik.

| Kolom | Isi |
|---|---|
| "Rentang" | Tanggal awal sampai akhir yang diminta. |
| "Provider" | Provider yang dipilih. |
| "NIK" | NIK tersamar, atau "Semua baris" bila tanpa NIK. |
| "Status" | Lihat tabel berikut. |
| "Diminta" | Waktu permintaan dibuat. |
| "Kedaluwarsa" | Waktu hasil restore dihapus otomatis, atau "Belum ada". |
| "Baris dipulihkan" | Jumlah baris yang berhasil dipulihkan. |
| "Kode galat" | Hanya untuk permintaan yang gagal. |

| Status | Artinya |
|---|---|
| "Antre" | Permintaan menunggu giliran. |
| "Berjalan" | Pemulihan sedang berlangsung. |
| "Siap dicari" | Baris sudah bisa dicari di "Pencarian log per NIK". Cari barisnya di sana selama belum kedaluwarsa. |
| "Gagal" | Pemulihan gagal. Lihat "Kode galat". |
| "Kedaluwarsa" | Hasil restore sudah dihapus. Buat permintaan baru bila masih dibutuhkan. |

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Pilih provider dari daftar." | Provider belum dipilih. | Pilih provider. |
| "NIK harus 16 digit angka, atau kosongkan." | NIK tidak sah. | Perbaiki, atau kosongkan untuk semua baris. |
| "Alasan harus 10 sampai 500 karakter." | Alasan kosong atau di luar batas. | Perbaiki alasan. |
| "Provider ini tidak dikenal. Pilih provider lain dari daftar." | Provider tidak ditemukan server. | Pilih provider lain. |
| "Anda sudah mencapai batas permintaan restore aktif (antre, berjalan, atau siap)..." | Sudah 5 permintaan aktif. | Tunggu salah satunya selesai atau kedaluwarsa. |
| "Sebagian arsip dalam rentang ini memakai versi kunci NIK yang tidak dipegang server. Persempit rentang, atau minta platform admin memasang versi kunci itu." | Arsip lama dibuat dengan versi kunci NIK yang tidak ada di server. | Persempit rentang, atau minta platform admin memasang versi kunci itu. |
| "Layanan restore belum tersedia. Coba lagi nanti, atau hubungi platform admin bila berulang." | Server menjawab 503 (layanan tidak tersedia). | Coba lagi nanti, lalu hubungi platform admin atau operator deployment bila berulang. |
| "Tidak ada permintaan dengan status ini." | Saringan status tidak cocok dengan permintaan mana pun. | Pilih "Semua status". |
