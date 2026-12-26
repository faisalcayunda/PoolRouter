# ADR-0012: Pemberian peran admin tanpa penyetuju (pemisahan tugas A-02 dilonggarkan)

**Ringkasan:** Owner memutuskan (2026-11-17) bahwa satu platform admin aktif boleh memberikan peran apa pun (`platform_admin`, `client_owner`, `operator`, `auditor`) kepada pengguna mana pun, termasuk dirinya sendiri, tanpa platform admin kedua sebagai penyetuju. Aturan A-02 yang mewajibkan penyetuju untuk peran auditor dan operator, melarang pemberian peran kepada diri sendiri, dan ditegakkan juga oleh constraint basis data `peran_pemisahan_tugas`, tidak berlaku lagi. Alasan (`alasan`) tetap wajib, baris audit `ubah_peran` dan `audit_konfigurasi` tetap ditulis, dan sesi target tetap dicabut. Aturan PoC bahwa pemberian auditor di lingkungan `poc` membutuhkan `berlaku_sampai` bukan bagian keputusan ini. Implementasi (kode, migrasi 20261119000001, CLI, seed) sudah ada.

- **Pemilik:** owner PoolRouter
- **Tanggal:** 2026-11-17
- **Status:** Diimplementasikan dengan migrasi 20261119000001 (`backend/migrations/20261119000001_relax_peran_pemisahan_tugas.sql`, rollback di `backend/db/rollback/`). Diputuskan owner 2026-11-17.
- **Hubungan dengan ADR lain:** menggantikan aturan A-02 di ADR-0003 §3.6c dan butir "Pemisahan tugas (A-02)" di ADR-0001 baris 660. Tidak mengubah ADR-0011; butir 12 di sana (peran tidak diambil dari klaim IdP) tetap berlaku, tetapi alasannya yang menyebut "tanpa penyetuju (aturan A-02)" kini berlaku untuk semua jalur pemberian peran.
- **Nomor:** 0012 dipakai karena 0011 sudah terisi di repo ini. Seperti di ADR-0011 §1, bahwa 0012 belum dipakai di repo KB internal belum diperiksa.
- **Acuan:** ADR-0003 §3.6c (C-07, SPTJM), ADR-0001 baris 660, keputusan Operator 10 November 2026 (ARC-238), TM-0001 TM-20.

## 1. Konteks

Aturan lama terdiri dari beberapa lapis yang saling menguatkan:

- ADR-0003 §3.6c menyatakan bahwa platform admin tidak bisa memberi dirinya peran auditor, dan bahwa peran auditor dan operator diberikan admin lain atas persetujuan platform admin aktif lain, dengan penanggung jawab (penandatangan SPTJM, peran organisasi ORG) dibuktikan lewat rujukan SPTJM di `--alasan` (`docs/adr/0003-stack-web-ui.md` baris 224). ADR-0001 baris 660 memuat rumusan yang sama untuk Admin API.
- `Peran::butuh_persetujuan` di `backend/crates/core/src/audit.rs` (baris 62 sampai 64) bernilai true untuk `auditor` dan `operator`. Komentar di atasnya menyebut penyetuju adalah platform admin aktif lain dan SPTJM dibuktikan di `alasan` (keputusan Operator 10 November 2026, ARC-238).
- `periksa_pemberian` di `backend/crates/core/src/admin/kelola_pengguna.rs` (baris 528 sampai 553) menolak pemberian kepada diri sendiri (`PeranDiriSendiri`), menolak tanpa penyetuju (`PenyetujuWajib`), dan menolak penyetuju yang sama dengan pelaku atau target (`PenyetujuTidakSah`).
- Constraint `peran_pemisahan_tugas` pada tabel `admin_user_peran` (`backend/migrations/20261103000001_config.sql` baris 44 sampai 50) mewajibkan `disetujui_oleh` terisi dan berbeda dari `diajukan_oleh` dan `pengguna_id` untuk peran `auditor` dan `operator`. Uji constraint ada di `backend/db/test/20_constraints.sql` baris 268 sampai 277.
- Seed dev memakai pengguna `seed-penyetuju` (`SEED_PENYETUJU`, `kelola_pengguna.rs` baris 47) supaya constraint terpenuhi, dan CLI menerima opsi `--disetujui-oleh` (`backend/crates/cli/src/lib.rs` baris 37, 250, 263).

Tujuan aturan itu adalah mencegah satu orang menaikkan haknya sendiri ke peran yang membuka data sensitif, dengan menuntut orang kedua yang tercatat. Owner menilai beban itu tidak sepadan untuk jumlah pengguna dan model operasi saat ini, dan memutuskan melonggarkannya.

## 2. Keputusan

1. Satu platform admin aktif boleh memberikan peran apa pun kepada pengguna mana pun, termasuk dirinya sendiri, tanpa platform admin kedua.
2. Tidak ada penyetuju di lapisan mana pun: `Peran::butuh_persetujuan` dan pemeriksaan penyetuju di `periksa_pemberian` dihapus atau selalu lolos, constraint `peran_pemisahan_tugas` dilonggarkan lewat migrasi baru, dan opsi `--disetujui-oleh` serta pengguna `seed-penyetuju` tidak diperlukan lagi.
3. Alasan (`alasan`) tetap wajib untuk setiap perubahan peran. Untuk auditor dan operator, rujukan SPTJM atau NDA di alasan tetap menjadi cara membuktikan penanggung jawab organisasi (ADR-0003 §3.6c), tetapi sistem tidak memeriksa orang kedua.
4. Setiap perubahan peran tetap menulis satu baris `audit_akses` dengan `aksi = ubah_peran` dan satu baris `audit_konfigurasi`, dan tetap mencabut semua sesi target dalam transaksi yang sama. Pelaku tetap harus platform admin aktif.
5. Aturan bahwa pemberian peran auditor di lingkungan `poc` membutuhkan `berlaku_sampai` di masa depan tidak termasuk keputusan ini. Pada kode saat ini aturan itu ada di `periksa_pemberian` (`kelola_pengguna.rs` baris 547) dan tidak bergantung pada penyetuju, jadi tetap berlaku kecuali implementasi pekerjaan terkait mengubahnya secara eksplisit.

## 3. Teks yang digantikan

| Teks lama | Lokasi | Status |
|---|---|---|
| "contract §8.1 A-02 tetap berlaku: platform admin tidak bisa memberi dirinya peran auditor, peran auditor dan operator diberikan admin lain atas persetujuan platform admin aktif lain, dengan penanggung jawab (penandatangan SPTJM, peran organisasi ORG) dibuktikan lewat rujukan SPTJM di `--alasan`" | ADR-0003 §3.6c, konteks, baris 224 | Digantikan (butir 1 dan 2). Penegasan SPTJM di `--alasan` dipertahankan (butir 3) |
| "Ditolak bila pelaku tidak aktif atau bukan platform admin, atau bila pelaku memberi dirinya peran auditor (A-02)" | ADR-0003 §3.6c, baris 234 | Klausa terakhir (larangan memberi diri sendiri) digantikan; syarat pelaku aktif dan platform admin tetap |
| Opsi A dan B di tabel §3.6c yang menyebut "aturan A-02" sebagai kelebihan jalur CLI | ADR-0003 §3.6c, baris 228 dan 229 | Tidak berlaku sebagai argumen; pilihan A tetap |
| "Pemisahan tugas (A-02): pemberian peran auditor atau operator diajukan platform admin dan disetujui platform admin aktif lain ... Admin API menolak jika penyetuju sama dengan pengaju atau dengan penerima peran." | ADR-0001, baris 660 | Digantikan. Kalimat "Semua perubahan peran dicatat (`audit_akses.aksi = ubah_peran`)" tetap benar |
| TM-20: "Platform admin memberi dirinya peran auditor", kontrol "A-02 di CLI dan API", uji "pelaku = penerima, ditolak" | `docs/threat-model/tm-0001-f0.md` baris 51 | Kontrol tidak berlaku lagi; ancaman menjadi risiko sisa (§6) |
| "`admin_user_peran` menegakkan A-02 lewat CHECK" | `docs/db/skema-f0.md` baris 51 | Tidak berlaku setelah migrasi pelonggaran |
| Komentar header dan `butuh_persetujuan` yang menyebut penyetuju | `kelola_pengguna.rs` baris 11 sampai 16, `audit.rs` baris 58 sampai 64 | Diubah oleh pekerjaan terkait |

Pencarian `penyetuju`, `A-02`, `SPTJM`, `pemisahan tugas`, `disetujui-oleh`, dan `butuh_persetujuan` di `backend/openapi/DESIGN.md` tidak menghasilkan kecocokan, dan di `docs/runbook/` tidak ada pernyataan aturan dua orang. ADR-0003 baris 177 menyebut "perubahan peran (A-02) mencabut semua sesi"; bagian pencabutan sesi tetap berlaku (butir 4). Rujukan SPTJM di ADR-0006 baris 222 menyangkut kanal penyerahan kode pendaftaran MFA, bukan aturan penyetuju, dan tidak diubah.

## 4. Alternatif yang ditolak

| Opsi | Alasan ditolak |
|---|---|
| Mempertahankan A-02 apa adanya | Ditolak owner |
| Melonggarkan hanya untuk `platform_admin` dan `client_owner`, penyetuju tetap wajib untuk `auditor` dan `operator` | Ditolak owner; keputusan berlaku untuk keempat peran |

## 5. Konsekuensi

- Seed dev tidak lagi membutuhkan admin kedua untuk pemberian peran. Pengguna `seed-penyetuju` dan konstanta `SEED_PENYETUJU` tetap ada sebagai platform admin kedua untuk uji yang butuh dua admin (misalnya `mfa reset`), dan tidak menyetujui apa pun.
- Opsi CLI `--disetujui-oleh` dihapus dan ditolak sebagai opsi yang tidak dikenal. Opsi `--oleh` (pelaku) dan `--alasan` tetap.
- Migrasi baru melonggarkan atau menghapus constraint `peran_pemisahan_tugas`, termasuk skrip rollback dan perubahan uji di `backend/db/test/20_constraints.sql`. Kolom `disetujui_oleh` dan `diajukan_oleh` tidak dihapus oleh keputusan ini. Pekerjaan terkait yang mengerjakannya.
- Kode `periksa_pemberian`, `Peran::butuh_persetujuan`, galat `PenyetujuWajib`, `PenyetujuTidakSah`, dan `PeranDiriSendiri`, serta uji `a02_auditor_dan_operator_wajib_penyetuju_yang_berbeda` diubah oleh pekerjaan terkait.
- Bootstrap platform admin pertama lewat `backend-cli bootstrap` tidak berubah; ADR-0013 menambah jalur dari environment lewat job `migrate`.
- Dokumen lama tidak ditulis ulang. Penunjuk ke ADR ini ditambahkan di tempat A-02 dinyatakan.

## 6. Risiko sisa yang diterima

Satu akun platform admin dapat menjadikan dirinya auditor lalu membaca NIK utuh, payload, dan ekspor log, dengan alasan dan jejak audit tetapi tanpa orang kedua yang mengetahuinya sebelum kejadian. Pengambilalihan satu akun platform admin kini cukup untuk membuka akses auditor.

Termasuk di dalamnya: seorang platform admin dapat mengambil alih akun platform admin lain lewat `resetUserMfa` lalu `resetUserPassword`, dan tindakan itu tercatat di audit (`reset_mfa` di `audit_akses`, `ubah` di `audit_konfigurasi`); ini diterima di bawah ADR-0012.

Kontrol kompensasi yang disarankan: alert Prometheus pada pemberian peran auditor. Alert itu tidak bisa berbasis counter yang dinaikkan saat pemberian terjadi, karena pemberian peran lewat `backend-cli` berjalan di proses singkat yang tidak pernah di-scrape Prometheus. (Catatan 2026-11-18: sejak `f2e1453` pemberian juga berjalan di webserver lewat `grantUserRole`, jadi counter bisa dinaikkan di sana, tetapi hanya untuk jalur API; CLI tetap tidak terjangkau, jadi kesimpulan di bawah tidak berubah.) Bentuk yang benar adalah gauge yang diturunkan dari basis data (misalnya jumlah baris `audit_akses` dengan `aksi = ubah_peran` untuk peran auditor dalam jendela waktu terakhir) oleh job controller `metrik_platform`, lalu alert di atasnya. Ini direncanakan sebagai tindak lanjut dan belum ada. Sampai itu ada, pendeteksian bergantung pada pembacaan `audit_akses` dengan `aksi = ubah_peran`.

## Riwayat revisi

| Rev | Tanggal | Perubahan |
|---|---|---|
| 1 | 2026-11-17 | Versi pertama. Keputusan owner 2026-11-17. |
| 2 | 2026-11-17 | Status menjadi diimplementasikan (migrasi 20261119000001). Bagian 6 dikoreksi: alert kompensasi berupa gauge dari basis data lewat `metrik_platform`, bukan counter, karena `backend-cli` tidak di-scrape. |
| 3 | 2026-11-18 | Catatan: pemberian peran kini juga berjalan di webserver (`grantUserRole`, `f2e1453`). Bagian 6 tetap benar karena gauge dari basis data mencakup kedua jalur. |
