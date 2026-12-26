# Runbook: arsip log transaksi dan restore untuk auditor

Pemilik: Platform dan SRE untuk bucket dan kunci; backend untuk kode. Dasar: ADR-0006 bagian 8 (D6), ADR-0001 bagian 7, `docs/db/skema-f1.md` bagian 3 butir 6 dan 7 dan bagian 7, `backend/README.md` bagian "Arsip log (BE-4)". Status: dibangun di BE-4; **belum dijalankan terhadap bucket produksi**. Retensi online 90 hari adalah **asumsi Q-02** (F1-T3 masih terbuka); angkanya setelan platform, bukan konstanta.

## Apa yang berjalan

| Bagian | Di mana | Peran database |
|---|---|---|
| Penjadwal arsip (`arsip_jadwal`, tiap 15 menit) | controller, hanya leader | `pr_controller` |
| Kedaluwarsa restore (`restore_kedaluwarsa`, tiap 10 menit, tidak bergantung pada jalur arsip) | controller, hanya leader | `pr_controller` |
| Job arsip: objek Parquet ke bucket, manifest, verifikasi, hapus online | worker, jalur arsip, consumer `pr.jobs.arsip` | `pr_job_arsip` |
| Pelepasan baris tahanan (hapus tahap kedua): baris yang ditahan data balikan dan sekarang tidak lagi ditahan | worker, pesan arsip yang sama; controller hanya menerbitkan provider-nya (`fn_arsip_lepas_kandidat`) | `pr_job_arsip` (hapus), `pr_controller` (baca daftar) |
| Restore: salin baris ke `arsip_pulih`, kedaluwarsakan | worker, jalur restore, polling tabel tiap 5 detik | `pr_restore` |
| `createArsipRestore`, `listArsipRestore`, `listProvidersAuditor`, `searchLogByNik` | webserver | `pr_admin_api` |

Jalur arsip di worker **mati** selama semua `POOLROUTER_ARSIP_*` kosong; log worker mencatat `jalur arsip mati` sekali. Tanpa jalur ini baris `transaction_log` tidak pernah dihapus dan `searchLogByNik` hanya melihat yang online.

## Menyalakan di lingkungan baru

1. Platform dan SRE menyiapkan bucket privat dan **dua** kredensial bucket yang berbeda (ADR-0006, amandemen bagian "Dua kredensial bucket"): `POOLROUTER_ARSIP_JOB_*` untuk jalur arsip (`PutObject`, `GetObject`, `HeadObject`) dan `POOLROUTER_ARSIP_RESTORE_*` untuk jalur restore (`GetObject` dan `HeadObject` saja). Beri juga `ListBucket` pada keduanya: tanpa itu S3 menjawab 403, bukan 404, untuk objek yang tidak ada, dan worker tidak bisa membedakan "objek hilang" dari "tidak boleh". **Tidak satu pun boleh `DeleteObject`**. Penghapusan di akhir masa arsip lewat lifecycle rule bucket.

   **Gerbang produksi** (selesai dan dicatat sebelum satu pun variabel `POOLROUTER_ARSIP_*` diisi; jalur arsip adalah satu-satunya yang menghapus baris online, dan objek di bucket adalah satu-satunya salinannya):

   - **Versioning bucket ON**. Ini jalur pemulihan: objek yang tertimpa atau terhapus lewat jalan lain bisa dikembalikan dari versi sebelumnya. Periksa: `aws s3api get-bucket-versioning --bucket <bucket>` menjawab `Status: Enabled`.
   - **Tidak ada `DeleteObject` untuk kedua kredensial**, juga tidak `DeleteObjectVersion`, `PutBucketVersioning`, `PutLifecycleConfiguration`, `PutBucketPolicy`. Periksa dengan kredensial itu sendiri, bukan dengan membaca kebijakannya: `aws s3api delete-object --bucket <bucket> --key _periksa/tidak-ada` harus menjawab `AccessDenied` untuk JOB dan untuk RESTORE (kunci yang tidak ada dipakai agar pemeriksaan tidak menyentuh data); `aws s3api put-object --bucket <bucket> --key _periksa/restore-put --body /dev/null` dengan kredensial RESTORE harus `AccessDenied`.
   - **Object lock** (mode compliance atau governance dengan retensi sepanjang masa arsip) bila platform mendukungnya. Jika tidak didukung, tulis alasannya di catatan gerbang; versioning dan ketiadaan `DeleteObject` tetap wajib. Object lock harus dipasang saat bucket dibuat di sebagian platform.
   - Lifecycle rule untuk akhir masa arsip dipasang oleh Platform dan SRE, bukan oleh kredensial worker.
2. Buat KEK arsip: `openssl rand -hex 32`. Simpan salinannya di pengelola secret **terpisah dari worker**: kehilangan KEK membuat semua arsip tidak bisa dibuka, dan tidak ada cara memulihkannya. Satu KEK simetris untuk dua jalur. Worker mendaftarkan sidik KEK-nya (`kek_id`) di basis data pada start pertama (`arsip_kek_sidik`, satu baris, tidak bisa diubah) dan menolak start bila KEK lain datang sesudahnya (`POOLROUTER_ARSIP_KEK ditolak`): ganti KEK hanya lewat prosedur rotasi, yang belum ada.
3. Isi variabel `POOLROUTER_ARSIP_*` (bucket, endpoint, region, dua pasang kredensial, KEK), `POOLROUTER_NIK_HMAC_KEY`, `POOLROUTER_ARSIP_IZINKAN_SATU_AKUN=ya` di file env worker (tabel di `backend/README.md`). **Hanya dev dan ci:** sejak satu akun database (ADR-0001 §7.2, amandemen 2026-11-19) hapus online tidak lagi dijaga hak DELETE satu role, jadi di staging dan prod jalur arsip harus tetap mati (jangan isi `POOLROUTER_ARSIP_*`) sampai guard hapus dirancang ulang; tanpa variabel itu worker menolak start. Satu terisi berarti semua wajib; worker menolak start dengan menyebut nama variabel yang kurang.
4. Jalankan `make compose-migrate`, lalu naikkan ulang worker. Migrasi `20261121000001` sampai `20261121000004`, `20261123000002` (sidik KEK), `20261124000001` (pelepasan baris tahanan), dan `20261125000001` (hapus pertama menunggu purge P-03, kunci baris pada pemeriksaan item) harus sudah terpasang (tiga dari `20261121*` yang terakhir adalah indeks `CONCURRENTLY`): tanpa yang pertama fungsi hapus online tidak ada, tanpa indeks `data_balikan_item` setiap baris yang dihapus memindai tabel itu. Worker mencocokkan `POOLROUTER_NIK_HMAC_KEY` dengan sidik yang tercatat di basis data (`nik_hmac_kunci_sidik`) dan menolak start bila beda; start pertama mendaftarkannya, jadi **jangan ganti kunci itu** sesudahnya.
5. Pantau satu siklus pertama (di bawah) sebelum percaya.

Dev: jalur arsip **mati** secara bawaan (grup `POOLROUTER_ARSIP_*` di `dev.env.example` kosong). Untuk menyalakannya: `COMPOSE_PROFILES=bundled-infra,objstore` menaikkan RustFS, membuat bucket `poolrouter-arsip-dev` (versioning ON), dua kebijakan dan dua pengguna (JOB: Put, Get, Head; RESTORE: Get, Head; tanpa Delete) lewat API admin RustFS, lalu `objstore-init` memeriksa bahwa put dengan kunci RESTORE dan delete dengan kunci mana pun ditolak (gagal bila tidak). Kunci root RustFS (`POOLROUTER_OBJSTORE_ROOT_*`) hanya dibaca compose, tidak oleh worker. Mengganti KEK arsip di volume dev yang sudah dipakai ditolak worker (sidik KEK); buang volume basis data dev bila memang mulai dari nol. Dan `sh scripts/dev-env.sh gen <out> --arsip` menulis file env dengan grup itu terisi (`from-dir` butuh `--arsip` juga, dan menolak KEK yang berkasnya hilang kecuali `--arsip-kek-baru`). Image MinIO resmi tidak bisa ditarik lagi (quay.io dan docker.io menjawab unauthorized, dicek 2026-11-18), jadi dev memakai RustFS dengan digest yang diambil dari registry; kode hanya memakai API S3.

## Memeriksa kesehatan

Sebagai superuser atau peran dengan hak baca (`audit_akses` dan `transaction_log` tidak terbaca `pr_admin_api`):

```sql
-- unit per status; online_dihapus adalah keadaan akhir
SELECT status, count(*), min(tanggal_wib), max(tanggal_wib) FROM arsip_manifest WHERE tabel_sumber = 'transaction_log' GROUP BY status;
-- baris yang seharusnya sudah diarsipkan: harus mendekati 0 sesudah beberapa siklus (baris yang ditahan data balikan
-- dan yang bertanda archived_at tetap online dan tidak dihitung di sini)
SELECT provider_id, count(*), min(requested_at) FROM transaction_log
 WHERE status_akses IS NOT NULL AND archived_at IS NULL
   AND requested_at < (fn_arsip_batas_tanggal()::timestamp AT TIME ZONE 'Asia/Jakarta') GROUP BY provider_id;
-- permintaan restore
SELECT status, count(*), min(diminta_at) FROM arsip_restore_permintaan GROUP BY status;
-- unit macet: baris selesai tanpa archived_at pada tanggal yang unitnya sudah online_dihapus atau objek_dihapus. Job tidak
-- memilih tanggal itu lagi (objek tidak pernah ditulis ulang) dan melaporkannya sekali per proses (`arsip: unit macet`)
SELECT l.provider_id, m.tanggal_wib, m.status, count(*)
  FROM transaction_log l
  JOIN arsip_manifest m ON m.tabel_sumber = 'transaction_log' AND m.provider_id = l.provider_id
                       AND m.tanggal_wib = (l.requested_at AT TIME ZONE 'Asia/Jakarta')::date AND m.status IN ('online_dihapus', 'objek_dihapus')
 WHERE l.status_akses IS NOT NULL AND l.archived_at IS NULL
 GROUP BY 1, 2, 3 ORDER BY 2;
-- baris yang ditahan data balikan di unit yang sudah selesai (online, bertanda archived_at) dan sudah boleh dilepas: harus 0 sesudah
-- satu-dua siklus 15 menit. Yang tidak nol terus-menerus: bucket tidak menjawab (HEAD objek gagal), atau baris menunggu fn_purge_p03
SELECT m.provider_id, m.tanggal_wib, m.jumlah_dikecualikan_h02 AS tertinggal_sejak_hapus_pertama,
       coalesce((SELECT sum(c.jumlah) FROM arsip_lepas_catatan c WHERE c.manifest_id = m.manifest_id), 0) AS sudah_dilepas
  FROM arsip_manifest m
 WHERE m.tabel_sumber = 'transaction_log' AND m.status = 'online_dihapus' AND m.jumlah_dikecualikan_h02 > 0;
-- siapa yang boleh dilepas sekarang (yang dilihat controller): fungsi yang sama dengan yang dipakai worker
SELECT * FROM fn_arsip_lepas_kandidat();
-- objek tanpa manifest yang menunjuknya (sisa percobaan yang gagal atau pekerja yang kalah): aman dibiarkan, dibersihkan lifecycle bucket
-- bandingkan daftar objek `arsip/transaction_log/` dengan SELECT objek_kunci FROM arsip_manifest
```

Log worker: `arsip: unit selesai` (provider, tanggal, baris, dihapus), `arsip: unit gagal`, `restore: siklus selesai`. Tidak ada NIK, payload, atau kunci di log; kunci dan nilai tidak pernah muncul di galat.

## Kegagalan dan tindakan

Pesan arsip selalu di-ack; kegagalan satu unit tidak masuk DLQ. Coba ulang terjadi karena controller menerbitkan ulang provider yang masih punya unit jatuh tempo tiap 15 menit.

| Gejala | Artinya | Tindakan |
|---|---|---|
| `arsip: unit gagal`, `penyimpanan`/`S3 tidak siap` | bucket, endpoint, atau kredensial | perbaiki; tidak ada yang terhapus. Unit lanjut sendiri |
| manifest `gagal_verifikasi` | objek yang baru ditulis tidak cocok dengan ringkasannya (terpotong, hilang, digest atau jumlah baris beda) atau tidak terbuka dengan KEK worker (satu sel dibuka sebelum `terverifikasi`) | tidak ada baris yang dilepas. Siklus berikutnya menulis objek **baru di bawah kunci baru** (`harian-<id percobaan>.parquet`; port tidak pernah menimpa) dan memperbarui manifest ke kunci itu; objek lama jadi yatim yang aman dibiarkan. Bila berulang, periksa bucket (versioning, kebijakan tulis) dan KEK. Penyimpanan yang **tidak menjawab** (timeout, 5xx) bukan putusan tentang objek: unit tetap `ditulis`/`terverifikasi` dan diperiksa lagi |
| `manifest berubah di bawah kaki (sekarang ...); berhenti tanpa menulis` | pekerja ini kehilangan kunci advisory-nya (koneksi putus, jeda panjang) dan pekerja lain sudah memindahkan unit | tidak ada yang rusak: pekerja berhenti sebelum menulis, dan manifest `online_dihapus` dibekukan trigger. Bila sering, periksa koneksi basis data worker |
| `arsip: unit macet: ada baris sesudah unit selesai` (sekali per proses) dan query unit macet di atas | ada baris bertanggal di hari yang sudah diarsipkan (isi susulan) | **objek tidak ditimpa**. Tanggal itu tidak dipilih lagi dan controller tidak menerbitkan provider hanya karenanya. Putuskan manual: arsipkan baris itu terpisah atau terima |
| `unit ...: objek sudah dihapus oleh lifecycle` | manifest `objek_dihapus` | akhir masa arsip; baris online yang tersisa harus ditangani manual |
| `unit ...: N baris online (K bertanda), manifest mencatat M; tanda dibatalkan, objek ditulis ulang` | jumlah baris berubah antara tulis dan tandai (baris susulan) | tanda `archived_at` dan penghitungan satu transaksi: dibatalkan, tidak ada yang dihapus, unit jadi `gagal_verifikasi` dan siklus berikutnya menulis objek baru yang memuat baris itu. Bila berulang, selidiki siapa yang menulis baris bertanggal lama |
| `fn_arsip_hapus_online` menolak (`check_violation`) | pemeriksaan di database menolak: manifest belum terverifikasi, tanggal dalam jendela online, atau jumlah baris berarsip tidak sama | ini sabuk pengaman terakhir; jangan dilewati. Lihat pesannya (tanpa data) |
| baris tertinggal online dengan `archived_at` terisi | ditahan H-02 (`fn_ditahan_data_balikan`: request `done` provider ber-data-balikan yang belum ada di batch `diterima`, **dengan atau tanpa item**) atau ditunjuk sebuah `data_balikan_item` di batch yang masih bisa dikirim (bukan `diterima`, bukan `gagal_permanen`) | `jumlah_dikecualikan_h02` di manifest mencatat berapa yang tertinggal pada hapus pertama. **Lepas sendiri** (keputusan owner 2026-11-18): controller menerbitkan provider yang punya unit `online_dihapus` dengan baris yang sudah boleh dilepas, worker memeriksa objeknya (HEAD, ukuran sama dengan manifest) lalu memanggil `fn_arsip_lepas_ditahan`; log `arsip: baris tahanan data balikan dilepas` (provider, tanggal, dilepas), dan `arsip_lepas_catatan` menyimpan berapa baris dan kapan. Baris yang request-nya belum dibersihkan `fn_purge_p03` menunggu, juga pada hapus pertama (kalau tidak, payload request itu tertinggal karena P-03 mengambil request lewat baris lognya). Sudah dilepas = baris ada di objek arsip; `searchLogByNik` mencarinya lewat restore. **Peringatan: mematikan `data_balikan_aktif` sebuah provider membuat pass pelepasan menghapus baris tahanannya begitu sudah diarsipkan, dan itu permanen untuk request tersebut.** Request yang lebih tua dari jendela online tidak akan pernah masuk batch bila flag dinyalakan lagi (penyusun butuh baris lognya, dan baris itu sudah tidak ada online); datanya hanya tinggal di objek arsip. Tanyakan owner sebelum mematikan flag pada provider yang masih punya request tertahan |
| `arsip: pelepasan baris tahanan gagal`, `objek tidak ada di penyimpan` atau `objek berukuran N byte, manifest mencatat M` | sebelum melepas, worker memeriksa objek yang dicatat manifest masih ada dengan ukuran yang sama | **tidak ada baris yang dilepas** untuk unit itu: baris online adalah salinan terakhir bila objeknya hilang. Periksa bucket (versioning bisa memulihkan versi sebelumnya) sebelum apa pun; unit dicoba lagi di siklus berikutnya |
| `fn_arsip_lepas_ditahan` menolak (`check_violation`) | manifest bukan `online_dihapus` (termasuk `objek_dihapus`), unit di dalam jendela online, atau pelepasan akan melebihi yang tertinggal pada hapus pertama | sabuk pengaman; jangan dilewati. Pesannya tanpa data |

Restore: `error_terakhir` berisi kode pendek, tidak pernah isi baris. `kek_tidak_membuka`: KEK worker bukan KEK yang menulis objek. `objek_tidak_terbaca` atau `penyimpanan_gagal`: bucket tidak terjangkau atau objek rusak. `kunci_objek_tidak_cocok`: manifest tidak menunjuk kunci milik unit itu. `objek_tidak_cocok_manifest`: objek di bucket bukan objek yang dicatat manifest (restore tanpa NIK memeriksa digest, ukuran, jumlah baris; dengan NIK memeriksa ukuran, dan tiap sel yang dibuka terautentikasi). `manifest_tanpa_versi_kunci`: manifest tanpa `kunci_hmac_versi`. `basis_data`, `audit_gagal`: lihat log. Permintaan `berjalan` lebih dari 60 menit dianggap yatim (crash) dan diambil lagi; menyalin barisnya idempoten.

## Restore untuk auditor

Auditor memanggil `createArsipRestore` (alasan 10 sampai 500 karakter, MFA segar). Dengan NIK rentang sampai 12 bulan dan hanya baris NIK itu yang dipulihkan; tanpa NIK sampai 7 hari dan semua baris (setelan `restore_rentang_dengan_nik_maks_bulan`, `restore_rentang_tanpa_nik_maks_hari`). Permintaan hanya menyimpan HMAC berkunci NIK per versi kunci dan empat digit terakhir. Status `antre`, `berjalan`, `siap`, `gagal`, `kedaluwarsa` terlihat lewat `listArsipRestore`. Saat `siap`, `searchLogByNik` menggabungkan barisnya (penanda `sumber: arsip`) selama 14 hari (`restore_masa_berlaku_hari`); sesudahnya baris dihapus dan HMAC dikosongkan. Hanya pemintanya yang melihat hasilnya. Satu auditor paling banyak punya 5 permintaan `antre`/`berjalan`/`siap` sekaligus (setelan `restore_aktif_maks_per_auditor`); yang keenam dijawab 409 `batas_restore_aktif` sampai satu `gagal` atau `kedaluwarsa`. Konsol mengisi pilihan provider dari `listProvidersAuditor` (id dan nama). Kedaluwarsa (restore `siap` lewat masa berlaku, `gagal` lebih dari 14 hari) dijalankan **controller** tiap 10 menit lewat `fn_arsip_pulih_kedaluwarsa`, jadi tidak bergantung pada jalur arsip worker; loop restore worker juga masih melakukannya (idempoten). Operator tidak punya akses arsip. Setiap permintaan menulis `minta_restore` dan `restore_arsip`, setiap pencarian yang menyentuh hasil menulis satu baris `cari_nik` dengan `sumber = arsip` per restore.

`409 kunci_hmac_tidak_tersedia`: ada objek dalam rentang yang di-hash dengan versi kunci NIK yang tidak dipegang server. Persempit rentang atau pasang versi kunci itu (rotasi kunci NIK belum dibangun; saat ini hanya versi 1).

## Mengubah retensi

Hanya lewat fungsi yang mencatat siapa dan mengapa (`UPDATE` langsung ke `retensi_online_hari` ditolak trigger, juga untuk owner):

```sql
SELECT fn_arsip_ubah_retensi('<pengguna_id platform_admin aktif>', 120, 'Alasan 10 sampai 500 karakter, mis. rujukan tiket');  -- 30 sampai 3650; mengembalikan nilai lama
```

Menulis satu baris `audit_konfigurasi` (`konfigurasi_platform`, `ubah`, nilai lama dan baru, alasan, pelaku). Memperpanjang jendela tidak mengembalikan baris yang sudah diarsipkan; memperpendek membuat siklus berikutnya mengarsipkan yang baru jatuh tempo, dan baris online dihapus. Belum ada operasi admin API untuk ini. Jawaban owner untuk Q-02 mengganti angka 90 di migrasi sebagai benih; baris yang sudah ada tetap.

## Batas yang diketahui

- **KEK simetris, satu proses, dua kredensial bucket.** Objek disegel dengan satu KEK simetris (`PembungkusKekAwal`) dan job arsip serta restore berjalan di satu proses worker, jadi pemisahan "job arsip tidak bisa membaca arsip, hanya restore yang bisa" (pasangan kunci publik dan privat, split worker) **belum ada**; itu butuh dua deployment dan ditunda (ADR-0006, amandemen). Yang berlaku: dua kredensial bucket (jalur restore tidak bisa menulis; tidak ada yang bisa menghapus), tipe di kode yang membuat jalur restore tidak punya `put`, dan versioning bucket sebagai jalur pemulihan. Rancangan split ada di tag Shaal (lihat `arsip-branch-shaal.md`).
- **Rotasi KEK belum dibangun.** Manifest mencatat `nik_kek_id`; membungkus ulang DEK saat rotasi adalah pekerjaan terpisah.
- **Satu objek per (provider, hari) di memori, satu unit per proses worker.** Provider-hari penuh payload sekitar 3 GB, dan baris yang dibaca serta objek tersegel hidup bersamaan, jadi rencanakan memori container worker untuk beberapa kali provider-hari terbesar (perkiraan, belum diukur). Konsumer antrean arsip memakai prefetch 1 (bukan 4 seperti konsumer upstream): satu pesan, satu provider, satu unit pada satu waktu; loop restore berjalan di sebelahnya dan menahan paling banyak satu objek. Penulisan bertahap (multipart dari aliran baris) adalah jalur peningkatan bila ada provider yang melewatinya.
- **Objek yatim.** Port tidak pernah menimpa dan tidak punya hapus, jadi setiap percobaan yang gagal diperiksa meninggalkan objeknya (kunci `harian-<id percobaan>`). Dibersihkan lifecycle bucket; manifest menunjuk satu objek yang sah. `If-None-Match: *` (S3 `PutMode::Create`) dipakai pada tiap tulis; uji S3 terhadap RustFS menunjukkan apakah bucket tertentu menghormatinya (OBS Huawei belum diuji).
- **Hanya `transaction_log`.** `request`, `request_status_history`, `webhook_log`, dan `audit_akses` tidak diarsipkan (di luar ruang lingkup BE-4).
- **Metrik** (ADR-0006 bagian 11), tanpa label selain `hasil`, tidak pernah NIK, HMAC, atau id: `poolrouter_arsip_job_total{hasil=selesai|dilewati|gagal}` (worker, satu per unit), `poolrouter_restore_total{hasil=siap|gagal|kedaluwarsa}` (worker restore dan controller untuk kedaluwarsa), dan gauge `poolrouter_arsip_tertunda_hari` (controller leader tiap 15 menit: umur dalam hari unit jatuh tempo tertua yang belum selesai, 0 bila tidak ada). Alert `PoolRouterArsipTertunda` (`deploy/compose/monitoring/aturan.yml`) menyala bila gauge itu lebih dari 2 selama satu jam: angka tetap, bukan ambang admin (`ambang_alert.*` belum punya nama untuk ini). Di lingkungan yang jalur arsipnya sengaja mati, baris lebih tua dari retensi tidak pernah diarsipkan, jadi alert ini menyala terus: bungkam di Alertmanager untuk lingkungan itu. Gauge baru ada sesudah siklus controller pertama; worker dengan jalur arsip mati tidak mengeluarkan dua counter lainnya. Pelepasan baris tahanan tidak punya counter sendiri: lihat `arsip_lepas_catatan` dan lognya.
- **Pencadangan.** `arsip_pulih` dan manifest ada di database dan ikut pgBackRest; objek di bucket **tidak** (daya tahan bucket urusan Platform dan SRE).

## Rollback

Bila `20261125000001` terpasang, rollback-nya (`backend/db/rollback/20261125000001_f1_arsip_lepas_susulan.down.sql`; hanya mengembalikan dua fungsi, tidak menolak) jalan paling dulu. Bila `20261124000001` terpasang, rollback-nya (`backend/db/rollback/20261124000001_f1_arsip_lepas_ditahan.down.sql`) jalan berikutnya: ia ditolak selama `arsip_lepas_catatan` berisi (satu-satunya catatan pelepasan) atau ada `data_balikan_item` yang menunjuk baris yang sudah dilepas, dan dengan `SET poolrouter.izinkan_hapus_data_f1_arsip = 'ya'` (persetujuan owner) membuang tabel itu dan memasang FK item kembali `NOT VALID`. Baris yang sudah dilepas tidak kembali online. Lalu tiga rollback indeks, masing-masing di luar transaksi (`20261121000004`, `000003`, `000002`; `DROP INDEX CONCURRENTLY IF EXISTS`, juga membuang indeks INVALID sisa build yang gagal), lalu `backend/db/rollback/20261121000001_f1_arsip_pipeline.down.sql`. Ditolak selama ada unit `online_dihapus` (baris online sudah dihapus sehingga FK `request_final_log_fk` tidak bisa dipasang lagi) atau baris audit `cari_nik` dari arsip. Override: `SET poolrouter.izinkan_hapus_data_f1_arsip = 'ya'` hanya sesudah persetujuan owner; constraint dipasang `NOT VALID`. Matikan jalur arsip lebih dulu (kosongkan `POOLROUTER_ARSIP_*`) dan jangan pernah hapus objek bucket yang manifestnya `online_dihapus`: itu satu-satunya salinan barisnya.

## Migrasi lokal yang gagal

- **Checksum `20261121000001` tidak cocok** (basis data lokal sudah memasang salinan lama berkas itu, sebelum berkasnya berubah): **reset basis data lokal itu** (buang volume atau `DROP DATABASE`, lalu migrasi dari kosong). Jangan menambal checksum di `_sqlx_migrations`: tidak ada yang menjamin skema yang sudah terpasang sama dengan berkas yang sekarang, dan penjaga skema serta rollback mengandaikan keduanya sama. Ini hanya berlaku untuk basis data lokal atau uji; di lingkungan bersama berkas yang sudah terpasang tidak diubah, perubahan masuk sebagai migrasi baru.
- **Checksum `20261122000001` tidak cocok** (hanya terjadi bila berkasnya diubah sesudah terpasang): hanya untuk **edit komentar** (tidak ada pernyataan SQL yang berubah, mis. memperbaiki komentar yang tidak benar lagi), hitung SHA-384 isi berkas persis seperti sqlx 0.9 (`Sha384::digest` atas isi berkas, `sqlx-core/src/migrate/migration.rs`; `shasum -a 384 <berkas>`) dan perbarui satu baris itu di basis data lokal: `UPDATE _sqlx_migrations SET checksum = decode('<hex>', 'hex') WHERE version = 20261122000001`. Bandingkan lebih dulu: `shasum -a 384` berkas lama harus sama dengan `encode(checksum, 'hex')` di baris itu. Perubahan semantik pada migrasi yang sudah terpasang tidak pernah boleh ditambal begini (lihat butir pertama); di lingkungan bersama berkas terpasang tidak diubah sama sekali.
- **Indeks `CONCURRENTLY` meninggalkan indeks INVALID** (build terputus atau gagal; `20261121000002` sampai `000004`): `migrate` lalu gagal di setiap `up`, karena `CREATE INDEX CONCURRENTLY IF NOT EXISTS` melihat nama itu sudah ada. Periksa: `SELECT c.relname FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid WHERE NOT i.indisvalid;`. Jalankan **berkas rollback yang cocok** untuk indeks itu (`backend/db/rollback/20261121000002_*.down.sql`, `...003_*`, `...004_*`; masing-masing di luar transaksi, `DROP INDEX CONCURRENTLY IF EXISTS` juga membuang yang INVALID), lalu `make compose-migrate` lagi.
