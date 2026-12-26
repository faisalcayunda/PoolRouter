-- Gerbang intake untuk downstream pool dengan dua rute aktif atau lebih (ADR-0014 D4 butir 4): bentuk dan keputusan SAMA
-- dengan `kuota_intake.lua` (F0), ditambah satu penolakan kesehatan sebelum gerbang kuota: akun `terbuka` sebelum `s`
-- dijawab `akun_terbuka`, tanpa `INCR antre`. `istirahat` TIDAK menolak intake; itu hanya menolak token. F0 dan F1 tidak
-- diubah. Validasi ARGV disalin dari `kuota_intake.lua` karena skrip itu tidak memakai `kerangka`.
--
-- Async tidak pernah menolak karena kesehatan (D7 butir 1): pemanggil memperlakukan `akun_terbuka` sebagai preferensi
-- booking, bukan penolakan. Sync memperlakukannya sebagai penolakan kesehatan (D6).
--
-- KEYS: persis F0 (`kuota_intake.lua`), ditambah satu kunci:
--   5 pr:sehat:{<pool>}      hash kesehatan akun
--
-- ARGV: persis F0.
--
-- Kembalian: persis F0, ditambah
--   {'akun_terbuka', tunggu_mikro}          `terbuka` dengan `now < s`; `tunggu_mikro = s - now`

-- sisip: potongan/siap.lua sebagai siap
-- sisip: potongan/bersama.lua sebagai bersama
-- sisip: potongan/sehat.lua sebagai sehat
-- sisip: potongan/intake.lua sebagai intake

local run_id = ARGV[1]
if not siap(KEYS[1], run_id) then
  return { 'belum_siap' }
end
if not bersama.kunci_sah(KEYS[1], KEYS[2], KEYS[3], KEYS[4]) or #KEYS ~= 5 then
  return { 'kunci_tidak_sah' }
end

local a = {
  mode = ARGV[2],
  kuota_efektif = ARGV[5],
  jumlah_ember = ARGV[6],
  no_ember = ARGV[7]
}
local galat = bersama.periksa(a)
if galat then
  return { galat }
end

local sync = ARGV[3]
if sync ~= '0' and sync ~= '1' then
  return { 'sync_tidak_sah' }
end

-- Kesehatan akun sebelum gerbang kuota F0 (D4 butir 1).
local tolak = sehat.gerbang_intake(KEYS[5], bersama.mikro())
if tolak then
  return tolak
end

return intake.gerbang_intake(KEYS, { sync = sync, a = a })
