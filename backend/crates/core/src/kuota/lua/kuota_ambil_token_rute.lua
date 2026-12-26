-- Gerbang M-02 untuk downstream pool dengan dua rute aktif atau lebih (ADR-0014 D4): bentuk dan keputusan SAMA dengan
-- `kuota_ambil_token.lua` (F0), ditambah gerbang kesehatan akun SEBELUM gerbang F0 dan pencatatan probe half-open di EVAL
-- yang sama dengan pemberian token. Dirakit dari `kerangka` yang sama; F0 dan F1 tidak diubah.
--
-- Tahap anggaran F1 TIDAK dirakit di sini (ADR-0014 D12, backlog): downstream pool multi rute dengan alokasi ditolak
-- admin API. Downstream pool dengan satu rute aktif tetap memakai `kuota_ambil_token.lua` (R-1).
--
-- KEYS: persis F0 (lihat `kuota_ambil_token.lua`), ditambah SATU kunci di ekor, sesudah kunci jendela:
--   6 + 2N  pr:sehat:{<pool>}      hash kesehatan akun (`sehat_catat.lua`)
--
-- ARGV: persis F0.
--
-- Kembalian: persis F0, ditambah dua hal.
--   {'akun_istirahat', 0, 0, 0, tunggu_mikro, 0, 0}   akun istirahat atau terbuka, atau probe sedang berjalan:
--                                                     `tunggu_mikro` = `s - now` (atau sisa umur slot probe). Tidak ada
--                                                     TAT, slot, atau counter yang disentuh.
--   {'ok', terpakai, slot_aktif, kedaluwarsa, 0, isi, isi_porsi, 1}   token diberikan SEBAGAI PROBE; balasan token biasa
--                                                     tidak punya elemen ke-8 (balasan sama persis dengan F0).
--
-- Probe tunggal (D4 butir 3): `terbuka` sesudah `s`, atau `setengah_terbuka` yang slot probe-nya sudah lewat, meloloskan
-- calon probe; bila semua gerbang F0 lolos, skrip menulis `k = setengah_terbuka, p = member` di EVAL yang sama dengan `ZADD`
-- slot. Dua pemanggil (replika webserver dan dispatcher) tidak bisa sama-sama menjadi probe.

-- sisip: potongan/siap.lua sebagai siap
-- sisip: potongan/bersama.lua sebagai bersama
-- sisip: potongan/sehat.lua sebagai sehat
-- sisip: potongan/ambil_token.lua sebagai ambil_token
-- sisip: potongan/kerangka.lua sebagai kerangka

-- Kunci kesehatan ada sesudah 5 kunci tetap dan 2N kunci jendela.
local function kunci_sehat(KEYS, o)
  return KEYS[5 + 2 * #o.jendela + 1]
end

return kerangka.jalankan(KEYS, ARGV, {
  jumlah_kunci_tambahan = 1,
  gerbang_sehat = function(K, o)
    return sehat.gerbang_token(kunci_sehat(K, o), K[4], o.sekarang())
  end,
  catat_probe = function(K, o, member)
    sehat.catat_probe(kunci_sehat(K, o), member)
  end
})
