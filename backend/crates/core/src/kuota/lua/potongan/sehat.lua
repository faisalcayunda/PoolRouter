-- Potongan gerbang kesehatan akun (ADR-0014 D4): membaca `pr:sehat:{<pool>}` di dalam EVAL token dan intake yang sama
-- dengan pemberian token, supaya probe half-open atomik dengan token yang diberikan.
--
-- BERKAS POTONGAN, bukan skrip. `scripts/rakit-lua.sh` menyisipkannya apa adanya pada baris penanda
-- `-- sisip: potongan/sehat.lua sebagai sehat`; hasilnya ada di `rakitan/`. Sandbox Redis tidak punya `dofile`.
--
-- Hanya `kuota_ambil_token_rute.lua` dan `kuota_intake_rute.lua` yang menyisipkannya; skrip F0 dan F1 tidak. Keadaan
-- kesehatan hanya bisa MENOLAK (R-2): tidak ada jalur di sini yang memberi token, dan gerbang F0 tetap berjalan sesudahnya.
--
-- Medan hash yang dibaca (ditulis `sehat_catat.lua`): `k` keadaan, `s` sampai (mikrodetik Redis), `p` member probe.
-- Kunci yang tidak ada, `tertutup`, dan nilai `k` yang tidak dikenal semuanya berarti "lanjut ke gerbang F0".
--
-- Kembalian gerbang token: `(tolak, calon_probe)`. `tolak` nil atau tabel balasan lengkap; `calon_probe` benar bila
-- request ini boleh menjadi probe, yaitu bila SEMUA gerbang F0 lolos (kerangka memanggil `catat_probe` hanya sesudah `ok`).

local JAM_MS = 3600000

local function baca(kunci)
  -- HMGET mengembalikan `false` untuk medan yang tidak ada.
  local f = redis.call('HMGET', kunci, 'k', 's', 'p')
  return { k = f[1] or nil, s = tonumber(f[2] or '0') or 0, p = f[3] or nil }
end

-- Balasan token yang ditolak kesehatan: bentuk tujuh elemen yang sama dengan penolakan token lain, `tunggu` di tempat
-- biasa (indeks 5). Tidak ada TAT, slot, atau counter yang disentuh.
local function tolak(tunggu)
  return { 'akun_istirahat', 0, 0, 0, tunggu, 0, 0 }
end

-- D4 butir 2.
--   tertutup / tanpa kunci : lanjut.
--   istirahat              : sebelum `s` ditolak; sesudahnya lanjut, bukan probe.
--   terbuka                : sebelum `s` ditolak; sesudahnya lanjut sebagai calon probe.
--   setengah_terbuka       : ditolak selama slot member `p` masih hidup (skor > sekarang), dengan `tunggu` = sisa umur
--                            slot itu; sesudahnya (probe mati atau selesai) lanjut sebagai calon probe.
-- Skor slot dibandingkan dengan `sekarang`, bukan sekadar ada atau tidaknya member: pembersihan slot kedaluwarsa F0
-- (`ZREMRANGEBYSCORE`) baru berjalan sesudah gerbang ini.
local function gerbang_token(kunci_sehat, kunci_slot, sekarang)
  if not bersama.kunci_sah(kunci_sehat) then
    return { 'kunci_tidak_sah' }, false
  end
  local st = baca(kunci_sehat)
  if st.k == 'istirahat' then
    if sekarang < st.s then
      return tolak(st.s - sekarang), false
    end
    return nil, false
  end
  if st.k == 'terbuka' then
    if sekarang < st.s then
      return tolak(st.s - sekarang), false
    end
    return nil, true
  end
  if st.k == 'setengah_terbuka' then
    if st.p ~= nil then
      local skor = tonumber(redis.call('ZSCORE', kunci_slot, st.p) or '0') or 0
      if skor > sekarang then
        return tolak(skor - sekarang), false
      end
    end
    return nil, true
  end
  return nil, false
end

-- D4 butir 4: intake menolak hanya `terbuka` sebelum `s`, bukan `istirahat`, dan menolak tanpa `INCR antre`. Balasannya
-- `{'akun_terbuka', tunggu_mikro}`. Mengembalikan nil bila intake boleh lanjut ke gerbang F0.
local function gerbang_intake(kunci_sehat, sekarang)
  if not bersama.kunci_sah(kunci_sehat) then
    return { 'kunci_tidak_sah' }
  end
  local st = baca(kunci_sehat)
  if st.k == 'terbuka' and sekarang < st.s then
    return { 'akun_terbuka', st.s - sekarang }
  end
  return nil
end

-- Dipanggil kerangka SESUDAH token diberikan, di EVAL yang sama dengan `ZADD` slot: request ini menjadi probe. Hanya `k` dan
-- `p` ditulis; `s`, `b`, dan `a` tetap utuh supaya probe yang gagal bisa menggandakan jeda (`sehat_catat.lua`). TTL satu jam
-- melebihi umur slot probe (timeout + 60 detik), jadi kunci tidak hilang selagi probe berjalan.
local function catat_probe(kunci_sehat, member)
  redis.call('HSET', kunci_sehat, 'k', 'setengah_terbuka', 'p', member)
  redis.call('PEXPIRE', kunci_sehat, JAM_MS)
end

return {
  gerbang_token = gerbang_token,
  gerbang_intake = gerbang_intake,
  catat_probe = catat_probe
}
