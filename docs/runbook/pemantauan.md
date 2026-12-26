# Runbook: pemantauan rute multi akun (metrik dan alert)

Runbook ini menjelaskan metrik, panel dasbor, dan alert untuk downstream pool dengan beberapa akun (ADR-0014 D10). Katalog metrik lengkap ada di `backend/openapi/DESIGN.md`. Alert DLQ dan ambang lain dibahas di `docs/runbook/dlq.md`. Urutan rilis dan rollback ada di `docs/runbook/deploy.md`.

Satu akun adalah satu upstream pool. Kesehatan akun disimpan di Redis (`pr:sehat:{<upstream_pool_id>}`) dan hanya dibaca oleh downstream pool dengan dua rute aktif atau lebih. Downstream pool dengan satu rute berjalan seperti sebelumnya dan tidak memengaruhi metrik di bawah.

## Metrik

| Metrik | Jenis | Label | Sumber |
|---|---|---|---|
| `poolrouter_akun_keadaan` | gauge 0 atau 1 | `upstream_pool_id`, `keadaan` (`tertutup`, `istirahat`, `terbuka`, `setengah_terbuka`) | controller leader, tiap 10 detik |
| `poolrouter_akun_transisi_total` | counter | `upstream_pool_id`, `ke`, `sebab` | webserver dan worker |
| `poolrouter_rute_pilih_total` | counter | `downstream_pool_id`, `upstream_pool_id`, `peran` (`utama`, `limpahan`, `probe`) | webserver dan dispatcher |
| `poolrouter_rute_akun_tersedia` | gauge | `downstream_pool_id` | controller leader, tiap 10 detik |
| `poolrouter_sync_tanpa_akun_total` | counter | `downstream_pool_id`, `kode` | webserver |

Hanya UUID dan himpunan tertutup yang dipakai sebagai label. Gauge dari controller dibaca lewat join `poolrouter_controller_leader == 1`, seperti gauge job lain (lihat `docs/runbook/dlq.md`, bagian Metrik).

`poolrouter_rute_akun_tersedia` menghitung rute aktif (sakelar rute hidup, upstream pool aktif, downstream pool aktif) yang akunnya bisa menerima request sekarang. Akun `tertutup` dan `setengah_terbuka` dihitung. Akun `istirahat` atau `terbuka` dihitung setelah batas waktunya lewat, karena request berikutnya menjadi probe. Nilainya `NaN` untuk downstream pool satu rute dan bila Redis tidak terbaca.

## Dasbor admin

Layar "Dashboard" di konsol menampilkan "Status akun" dan "Rute dipilih" per akun, dengan nama dari `upstream_pool.nama` (lihat `docs/panduan-konsol/pemantauan.md`). Keadaan tersimpan per akun juga bisa dibaca lewat `getUpstreamPoolKesehatan` (tertutup, istirahat, terbuka, setengah_terbuka). Layar kesehatan per akun, termasuk penyebab terakhirnya, ada di daftar dan form upstream pool (`platform_admin`).

Label "Status akun" di dashboard polos ("Sehat", "Istirahat", "Terbuka", "Setengah terbuka"), tanpa batas waktu, karena dashboard tidak memuatnya. Daftar dan form upstream pool menampilkan batas waktunya ("Istirahat sampai ...", "Terbuka sampai ...") dan, sesudah batas itu lewat, "Istirahat selesai" atau "Terbuka, menunggu uji coba". Semua label menunjukkan keadaan yang tersimpan. Setelah masa istirahat atau masa terbuka lewat, label tetap menampilkan keadaan itu sampai ada lalu lintas yang menutup atau membukanya lagi, padahal pemilih rute sudah memperlakukan akun itu sebagai tersedia. Jadi label "Terbuka" belum tentu berarti akun itu ditolak sekarang. Pakai `poolrouter_rute_akun_tersedia` untuk keputusan operasional.

## PoolRouterSemuaAkunTerbuka

Aturan ada di `deploy/compose/monitoring/aturan.yml`:

```
min by (downstream_pool_id) (poolrouter_rute_akun_tersedia * on(instance) group_left() (poolrouter_controller_leader == 1)) == 0
```

dengan `for: 5m` dan `severity: critical`. Durasi dan tingkat keparahan adalah usulan; angka akhir ditetapkan Platform & SRE.

**Artinya.** Untuk satu downstream pool dengan dua rute aktif atau lebih, tidak ada akun yang bisa menerima request selama 5 menit berturut-turut. Request sync pool itu dijawab 503 `service_unavailable` dengan `Retry-After` sebesar waktu pulih tercepat (atau 429 bila penyebabnya kuota atau laju). Request async tetap diterima dan menunggu di antrean sampai TTL.

**Waktu menyala.** Gauge sudah menghitung akun tersedia begitu masa istirahat atau jeda buka lewat, jadi alert hanya menyala bila semua akun tetap di luar rotasi 5 menit tanpa putus. Untuk 5xx dan timeout, jeda buka tumbuh berlipat (30 detik, 60, 120, 240, ...), sehingga alert biasanya menyala sekitar 10 sampai 15 menit sesudah gangguan mulai. Untuk 401 dan 403 (jeda buka dasar 300 detik) lebih singkat. Jangan mengandalkan alert ini sebagai deteksi pertama; pantau `poolrouter_akun_keadaan` dan `poolrouter_sync_tanpa_akun_total` untuk sinyal lebih awal.

**Bukan penyebab.** Downstream pool satu rute tidak menerbitkan gauge ini, dan alert tidak menyala untuknya.

**Diagnosis.**

1. Baca keadaan tiap akun pool itu: buka "Dashboard" dan lihat kolom "Status akun" per akun (label polos). Untuk batas waktu dan penyebab terakhir tiap akun, buka form upstream pool (isian "Kesehatan akun").
2. Cocokkan penyebabnya:
   - rate limit dari provider: akun "Istirahat" (di form: "Istirahat sampai ..."); biasanya pulih sendiri.
   - kuota provider habis: akun "Istirahat" selama masa istirahat kuota; periksa kuota di sisi provider.
   - autentikasi ditolak (401 atau 403): akun langsung "Terbuka" (di form: "Terbuka sampai ..."). Periksa kunci akun di tab "Secret akun". Menulis atau menghapus override mengulang keadaan akun dari awal.
   - kegagalan sementara berulang (timeout, koneksi, 5xx): gangguan di provider atau jaringan egress.
3. Bila semua akun gagal karena sebab yang sama (provider padam), tidak ada yang perlu diubah di PoolRouter. Request async menunggu sampai provider pulih.
4. Bila hanya satu penyebab yang bisa diperbaiki (misalnya kunci kedaluwarsa), ganti secret akun itu. Akun akan menerima satu probe pada request berikutnya.

**Redis.** Bila Redis tidak tersedia, gauge menjadi `NaN` dan alert tidak menyala; sync gagal dengan 503 `Retry-After: 5` (fail-closed) dan alert Redis yang berlaku. Kunci kesehatan yang hilang (failover atau flush) membuat semua akun dianggap sehat; akun yang rusak menerima satu panggilan buruk lagi lalu terbuka kembali.
