---
title: Provider dan secret
sidebar_position: 11
---

Provider adalah API pihak ketiga yang dipanggil PoolRouter. Menu "Provider" dan "Secret" (kelompok Konfigurasi) dipakai untuk mendaftarkan provider, menyusun template request-nya, dan menyimpan kredensial yang dipakai template itu. Kedua menu ini hanya tampil untuk `platform_admin`. Peran lain melihat "Akses tidak diizinkan".

Urutan kerja yang disarankan untuk provider baru:

1. Buat secret yang dibutuhkan di "Secret" (misalnya `USER_ID`, `PASSWORD`, `IP_USER`).
2. Buat provider di "Provider": isi tab "Umum", lalu "Template", "Parameter", dan "Respons".
3. Buat endpoint yang memakai provider itu, lihat [Endpoint](endpoint.md).
4. Buat upstream pool untuk provider itu, satu per akun, lihat [Upstream dan downstream pool](pool.md). Bila tiap akun punya kunci sendiri, atur secret per akun di tab "Secret akun" (lihat bagian Secret per akun di bawah).

## Secret

"Secret" menyimpan kredensial provider. Nilai secret ditulis sekali dan tidak pernah bisa dilihat atau disalin lagi, hanya bisa diganti. Daftar menampilkan kolom "Nama", "Nilai" (selalu titik tersamar, dibaca "Tersamar" oleh pembaca layar), "Dipakai oleh" (jumlah provider, atau "Tidak dipakai"), "Diubah", dan "Aksi".

### Menambah secret

1. Pilih "Tambah secret".
2. Isi nama. Nama diawali huruf, lalu huruf, angka, atau garis bawah, paling panjang 64 karakter. Template merujuknya sebagai `secret.NAMA`.
3. Isi "Nilai". Kolom ini berupa kolom kata sandi dan wajib diisi.
4. Pilih "Simpan secret". Muncul "Secret ... tersimpan."

Nama yang sudah ada ditolak dengan "Secret dengan nama ini sudah ada. Pakai Ganti untuk mengganti nilainya."

### Mengganti nilai

Pilih "Ganti" pada baris secret. Dialog "Ganti secret ..." meminta "Nilai baru". Konfirmasi dengan "Simpan". Muncul "Nilai secret ... sudah diganti."

### Menghapus secret

Pilih tombol hapus pada baris secret, lalu konfirmasi "Hapus secret". Secret dihapus permanen, dan template yang merujuknya akan ditolak saat disimpan.

Secret yang masih dipakai provider aktif tidak bisa dihapus. Dialog "Secret masih dipakai" menyebut provider yang memakainya. Nonaktifkan atau ubah provider itu dulu, lalu hapus secret.

Menambah, mengganti, dan menghapus secret meminta verifikasi ulang MFA bila akun Anda memakai TOTP. Perubahan tercatat di audit konfigurasi dengan nama secret, tanpa nilainya.

### Secret per akun (override)

Secret di halaman "Secret" bernilai global: semua akun (upstream pool) dari provider memakainya. Bila dua akun memakai kunci berbeda, misalnya satu kunci API per akun, setiap akun menimpa secret global itu dengan nilainya sendiri. Template provider tetap sama dan hanya menyebut nama secret.

Kunci provider boleh berada di query alamat, misalnya `?key={{secret.GMAPS_KEY}}` atau `?access_token={{secret.MAPBOX_TOKEN}}`. Template header tidak didukung. Kunci di alamat tidak muncul di log, galat, atau metrik: alamat log memakai penanda secret.

Mengelola override:

1. Buka "Upstream pool", pilih "Ubah" pada akun, lalu buka tab "Secret akun". Tab ini hanya ada untuk pool yang sudah tersimpan.
2. Tabel memuat nama secret yang dirujuk template provider aktif, dan nama yang sudah ditimpa. Kolom "Sumber" berisi "Nilai global" atau "Override akun" (dengan versi dan waktu ubah). Kolom "Nilai" selalu berisi titik tersamar, dan pembaca layar membacanya "Tersamar".
3. Pilih "Ganti" pada sebuah nama, isi "Nilai baru", lalu "Simpan". Nilai ditulis sekali dan tidak bisa dilihat atau disalin lagi. Muncul "Override ... tersimpan untuk akun ini."
4. Pilih tombol hapus pada baris "Override akun", lalu konfirmasi "Hapus override". Akun kembali memakai nilai global. Muncul "Override ... dihapus. Akun memakai nilai global."

Nama yang bisa ditimpa hanya nama yang sudah ada di "Secret". Bila nama itu dihapus dari daftar global sesudah dialog dibuka, muncul "Secret global dengan nama ini sudah tidak ada. Muat ulang daftar." Secret global yang masih ditimpa sebuah akun tidak bisa dihapus.

Menulis atau menghapus override meminta verifikasi ulang MFA bila akun Anda memakai TOTP, dan mengulang keadaan kesehatan akun itu dari awal (lihat [Upstream dan downstream pool](pool.md)). Perubahan tercatat di audit konfigurasi dengan nama dan versi secret, tanpa nilainya.

## Daftar provider

"Provider" menampilkan kolom "Nama", "Versi", "Metode", "Status" ("Aktif" atau "Nonaktif"), dan "Aksi" ("Ubah"). Pilih "Tambah provider" untuk membuat yang baru. Bila daftar kosong, layar mengingatkan untuk menyiapkan secret lebih dulu dan menyediakan tautan "Buka menu Secret".

## Form provider

Form provider punya lima tab: "Umum", "Template", "Parameter", "Respons", dan "Endpoint". Setiap kali Anda menyimpan, PoolRouter membuat versi baru dari seluruh isian di semua tab, termasuk tab yang tidak Anda ubah. Versi lama tetap tersimpan, dan request yang sudah mengantre memakai versi saat ia masuk antrean. Perubahan berlaku untuk request baru. Tombol simpan di tab "Template" bernama "Simpan template", di tab "Parameter" "Simpan rule", dan di tab lain "Simpan perubahan" (untuk provider baru: "Simpan provider"). Saat menyimpan, pesan galat per isian membuka tab yang bersangkutan.

Membuat dan mengubah provider meminta verifikasi ulang MFA bila akun Anda memakai TOTP. Setelah berhasil muncul "Provider ... tersimpan sebagai versi ...".

### Tab "Umum"

| Isian | Aturan |
|---|---|
| "Nama provider" | Wajib dan unik. Nama yang sudah dipakai ditolak dengan "Nama ini sudah dipakai provider lain." |
| "Alamat endpoint (URL)" | Wajib dan harus diawali `https://` atau `http://`. Alamat `http://` hanya boleh dengan "Sertifikat sistem" (lihat peringatan di bawah). |
| "Metode" | "POST" atau "GET". |
| "Kepercayaan TLS" | "Sertifikat sistem", "CA kustom", "Pin SPKI", atau "Tanpa verifikasi (tidak aman)". |
| "Sertifikat CA kustom (PEM)" | Hanya untuk "CA kustom", dan wajib. Tempel satu sampai sepuluh blok `CERTIFICATE`, maksimal 64 KiB. Bukan secret: tersimpan di versi konfigurasi dan terlihat saat dibaca. |
| "Pin SPKI (base64 SHA-256)" | Hanya untuk "Pin SPKI", dan wajib. Satu pin per baris, tepat 32 byte dalam base64, tidak boleh dobel, paling banyak 10. Dicocokkan dengan sertifikat leaf, bukan intermediate. Satu pin saja diberi peringatan: disarankan dua pin (lama dan baru) supaya rotasi sertifikat tidak memutus provider. |
| "Mode log" | "Metadata saja" atau "Payload lengkap". |
| "Versi skema konfigurasi" | Untuk provider baru hanya "Versi 1 (F0)" yang ditawarkan. |
| "Alasan perubahan" | Hanya ada saat mengubah provider yang sudah ada. Wajib, 10 sampai 500 karakter. Dicatat di audit konfigurasi dan tidak disimpan di form. |

Isian TLS yang tidak dipakai oleh mode yang dipilih ditolak dengan "Isian ini tidak dipakai oleh mode kepercayaan TLS yang dipilih." Ini berlaku juga untuk "Tanpa verifikasi (tidak aman)", yang tidak memakai sertifikat CA maupun pin.

**Peringatan: "Tanpa verifikasi (tidak aman)" dan alamat `http://`.** Mode "Tanpa verifikasi (tidak aman)" tetap memakai TLS, tetapi PoolRouter tidak memeriksa sertifikat server maupun namanya, sehingga server provider tidak diautentikasi. Alamat `http://` tidak memakai TLS sama sekali. Pada keduanya, NIK dan kredensial provider dapat dibaca atau diubah oleh pihak yang berada di jalur jaringan. Pakai hanya untuk provider di jaringan privat yang Anda kendalikan, misalnya relay Dukcapil di jaringan internal, dan utamakan "CA kustom" atau "Pin SPKI" bila sertifikat provider tersedia. Alamat `http://` hanya diterima bersama "Sertifikat sistem". Form menampilkan peringatan "Koneksi tidak terenkripsi" dan mengirim "Sertifikat sistem" secara otomatis; bila isian dikirim langsung lewat API dengan mode lain, server menolaknya (422, kode `tidak_untuk_http`) pada isian "Kepercayaan TLS". Pengalihan (redirect) dari provider tidak pernah diikuti, dan PoolRouter hanya mau memanggil skema, host, dan port persis seperti pada alamat yang Anda simpan.

Di bagian "Status", provider yang sudah ada menampilkan tombol "Nonaktifkan provider" atau "Aktifkan provider". Menonaktifkan membuka dialog "Nonaktifkan provider?" dengan pratinjau dampak dan kolom alasan. Akibatnya: request baru yang memakai provider itu ditolak dengan 503, dan request yang menunggu di setiap upstream pool yang memakai provider itu ikut terdampak (dibatalkan atau digagalkan). Status aktif pool tidak berubah, dan rute langsung pulih begitu provider diaktifkan lagi. Mengaktifkan berlaku langsung untuk request yang masuk sesudahnya. Hasil penonaktifan tampil sebagai "Provider ... dinonaktifkan: N dibatalkan, M digagalkan."

### Tab "Template"

"Template body (JSON)" adalah isi request body yang dikirim ke provider. Variabel ditulis dengan kurung kurawal ganda, dengan salah satu dari empat awalan:

| Bentuk | Sumber nilai |
|---|---|
| `{{secret.NAMA}}` | Secret yang disimpan di menu "Secret". Nilainya tidak pernah tampil di template. |
| `{{input.NAMA}}` | Elemen yang dikirim client. Nama harus ada di tab "Parameter". |
| `{{endpoint.NAMA}}` | Parameter literal yang diatur per endpoint. Nama juga harus ada di tab "Parameter". |
| `{{system.kode_transaksi}}` | Diisi oleh gateway. Tidak perlu ada di tab "Parameter". Hanya kunci ini yang dikenal; `system.*` lain ditolak saat menyimpan. |

Kunci ditulis persis sesuai dokumentasi provider. Template wajib diisi, dan kurung kurawal placeholder-nya harus seimbang. Server memeriksa template saat disimpan:

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Kurung kurawal placeholder tidak seimbang di baris ..., kolom ..." | Jumlah `{{` dan `}}` tidak sama. | Perbaiki baris yang disebut. Ada tombol "Ke baris ...". |
| "Secret ... belum dibuat. Buat di menu Secret, lalu simpan template lagi." | Template merujuk secret yang belum ada. | Pilih "Buat secret ...", yang membuka menu Secret di tab baru. Template yang belum disimpan tetap ada. |
| "Parameter ... dirujuk template tetapi belum ada di daftar parameter." | `{{input.NAMA}}` atau `{{endpoint.NAMA}}` tidak ada di tab "Parameter". | Tambahkan parameter itu. |
| "Placeholder tidak dikenal. Awalan yang dikenal: input, endpoint, dan secret." | Awalan di luar yang dikenal. Pesan layar tidak menyebut `system`, tetapi `{{system.kode_transaksi}}` diterima server. | Perbaiki awalannya. |

### Tab "Parameter"

Tab ini mengatur parameter yang dikenal provider dan aturan validasinya. Pilih "Tambah parameter" untuk menambah, atau "Ubah" pada baris yang ada. Rule baru hanya berlaku untuk request baru, dan request yang sudah mengantre memakai rule saat masuk antrean.

| Isian | Aturan |
|---|---|
| "Nama parameter" | Ditulis persis seperti di dokumen provider, misalnya `USER_ID`. Tidak boleh sama dengan parameter lain ("Nama parameter sudah dipakai."). |
| "Nilai tetap (opsional)" | Kosongkan bila nilainya dikirim client atau ditetapkan nanti. Sistem tidak mengisi nilai bawaan. |
| "Wajib" | Kotak centang. Bila dicentang, client harus mengirim elemen ini dengan nilai; elemen yang hilang, `null`, atau kosong ditolak 422 dengan kode `wajib`. Bila tidak dicentang (bawaan), elemen boleh dihilangkan atau dikosongkan: PoolRouter mengirimkannya ke provider sebagai string kosong. **Tandai NIK sebagai "Wajib"**; tidak ada parameter yang ditandai otomatis. Provider yang disimpan sebelum isian ini ada terbaca tidak wajib. |
| "Jenis rule" | "Tanpa rule", "Regex", "Enum", "Panjang", atau "Format tanggal". Fungsi validasi kustom belum tersedia. |
| "Pola regex" | Contoh `^\d{16}$`. Sah-tidaknya pola diperiksa server saat disimpan. |
| "Nilai yang diizinkan" | Untuk "Enum", satu nilai per baris. |
| "Panjang minimum", "Panjang maksimum" | Bilangan bulat tidak negatif. Maksimum tidak boleh lebih kecil dari minimum. |
| "Format tanggal" | Contoh `yyyy-MM-dd`. |

Tabel parameter menampilkan kolom "Wajib" ("Ya" atau "Tidak") di samping "Jenis rule" dan "Nilai rule".

**Cara rule berlaku pada request.** Rule hanya diperiksa untuk nilai yang diisi. Elemen opsional yang hilang, `null`, atau kosong diterima tanpa memeriksa rule, sedangkan nilai yang diisi dan melanggar rule ditolak 422 sebelum kuota dipakai, untuk sync maupun async. Kode per field: `format` (Regex atau "Format tanggal"), `nilai_tidak_diizinkan` ("Enum"), `terlalu_pendek` atau `terlalu_panjang` ("Panjang", dengan `batas` berisi batas yang dilanggar). Nilai yang ditolak tidak pernah dikembalikan di pesan galat.

- "Regex": pola dicocokkan dengan seluruh nilai, jadi `\d{16}` dan `^\d{16}$` sama saja. Sintaks mengikuti Rust `regex`.
- "Enum": nilai harus sama persis (huruf besar-kecil dihitung) dengan salah satu nilai yang diizinkan.
- "Panjang": dihitung dalam karakter.
- "Format tanggal": hanya `yyyy`, `MM`, dan `dd`, masing-masing sekali, dipisah tanda baca (misalnya `yyyy-MM-dd` atau `dd/MM/yyyy`). Tahun empat digit, bulan dan hari dua digit dengan nol di depan, dan tanggalnya harus ada di kalender (`31/02/2024` ditolak). Format lain ditolak saat disimpan.

Dialog parameter ("Simpan parameter") hanya memperbarui daftar di layar, belum menyimpan ke server. Pilih "Simpan rule" di bawah daftar untuk menyimpan provider. Parameter bisa dihapus dari daftar dengan tombol hapus pada barisnya, dan perubahan itu juga baru tersimpan setelah "Simpan rule". Bila provider yang sudah ada diubah dari tab ini, isi "Alasan perubahan" di tab "Umum" lebih dulu.

### Tab "Respons"

"Skema respons (JSON format)" memetakan keluaran ke client: status dan skor per elemen yang dikirim. Isinya harus berupa objek JSON. Bila bukan, layar menampilkan "Isi harus berupa objek JSON (diawali kurung kurawal)." atau "JSON belum sah. Periksa tanda kutip, koma, dan kurung."

### Tab "Endpoint"

Tab ini hanya memberi informasi: parameter konstan disimpan per endpoint, bukan di provider. Pilih "Buka daftar endpoint" atau "Ubah di layar Endpoint" untuk mengubahnya. Bila provider belum punya endpoint, tab menyatakannya. Lihat [Endpoint](endpoint.md).

## Masalah yang sering muncul

| Pesan | Artinya | Yang perlu dilakukan |
|---|---|---|
| "Alamat harus diawali http:// atau https://." | URL tidak diawali `https://` atau `http://`. | Perbaiki alamat. |
| Isian "Kepercayaan TLS" ditolak saat alamat `http://` | Alamat `http://` hanya boleh dengan "Sertifikat sistem". | Pilih "Sertifikat sistem", atau ubah alamat menjadi `https://`. |
| "Alasan wajib diisi, 10 sampai 500 karakter." | Alasan kosong atau di luar batas saat mengubah provider. | Isi alasan di tab "Umum". |
| "Periksa N isian yang ditandai." | Ada isian tidak sah di satu atau beberapa tab. | Buka tab yang ditandai dan perbaiki. |
| "Isi harus berupa daftar JSON (diawali kurung siku)." | Isian "parameters" bukan daftar. | Pakai tab "Parameter" untuk mengatur parameter. |
| "Tindakan ini butuh verifikasi MFA..." | Kode MFA belum segar. | Masukkan kode di dialog verifikasi ulang. |
| "Nilai ini sudah dipakai. Pilih nilai lain." | Nama sudah ada. | Pakai nama lain. |
