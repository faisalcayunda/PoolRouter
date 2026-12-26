-- Catat hasil sebuah panggilan ke akun (upstream pool) ke keadaan kesehatannya
-- (ADR-0014 D3). Keadaan hanya bisa MENOLAK pemberian token berikutnya
-- (`potongan/sehat.lua`, R-2); skrip ini tidak pernah memberi apa pun.
--
-- Dipanggil worker dan task sync webserver SESUDAH panggilan upstream kembali
-- (ada respons atau galat transport), best-effort. Percobaan yang ditutup
-- reconciler (`tidak_diketahui`) tidak pernah menjadi masukan (D3 butir 7).
--
-- KEYS:
--   1 pr:siap                gerbang kesiapan
--   2 pr:sehat:{<pool>}      hash keadaan akun
--
-- Medan hash (D3 butir 2): `k` keadaan (`tertutup` | `istirahat` | `terbuka` |
-- `setengah_terbuka`), `s` sampai (mikrodetik Redis), `g` gagal beruntun, `b`
-- jumlah buka beruntun, `a` alasan terakhir, `p` member probe. Kunci yang tidak
-- ada berarti `tertutup` dengan `g = 0` (Redis failover atau flush: setiap akun
-- yang rusak menerima satu panggilan buruk lagi, lalu terbuka kembali).
--
-- ARGV:
--   1  run_id               dicocokkan dengan KEYS[1]
--   2  member               `<request_id>:<nomor_percobaan>` dari panggilan ini
--   3  hasil                `ok` | `rate_limit` | `kuota_provider` | `auth` |
--                           `gagal_sementara` | `netral` (`kelas_sehat` di Rust)
--   4  retry_after_detik    bilangan bulat >= 0, atau `-1` bila tanpa header
--   5  istirahat_bawaan     detik, dipakai 429 tanpa Retry-After
--   6  istirahat_maks       detik, batas atas istirahat 429
--   7  istirahat_kuota      detik, istirahat kuota provider habis
--   8  ambang_gagal         gagal beruntun sebelum breaker terbuka
--   9  buka_dasar           detik, durasi buka pertama (5xx/timeout)
--   10 buka_auth            detik, durasi buka pertama (401/403)
--   11 buka_maks            detik, batas atas durasi buka
--   12 jitter_permil        800..1200, dari CSPRNG di Rust (Lua tidak punya
--                           sumber acak yang aman)
--
-- Kembalian:
--   {'belum_siap'} / {'kunci_tidak_sah'} / {<kode galat argumen>}
--   {'ok'}                         hasil dicatat, tanpa perubahan keadaan
--   {'ok', ke, sebab}              keadaan berubah; `ke` keadaan baru, `sebab`
--                                  `rate_limit` | `kuota_provider` | `auth` |
--                                  `gagal_beruntun` | `probe_gagal` | `probe_berhasil`
--
-- Probe: `setengah_terbuka` dengan `p` = member ini. Hasil dari member lain
-- adalah hasil terlambat dari sebelum breaker terbuka dan TIDAK mengubah
-- keadaan buka (D3 butir 3), kecuali `g` di `tertutup`/`istirahat`.
--
-- TTL (D3 butir 5): `(s - now) + 1 jam` untuk `istirahat` dan `terbuka`, 1 jam
-- untuk keadaan lain yang masih punya medan; kunci dihapus saat kembali
-- `tertutup` dengan `g = 0`.

-- sisip: potongan/siap.lua sebagai siap
-- sisip: potongan/bersama.lua sebagai bersama

local JAM_MS = 3600000

local run_id = ARGV[1]
if not siap(KEYS[1], run_id) then
  return { 'belum_siap' }
end
if not bersama.kunci_sah(KEYS[1], KEYS[2]) then
  return { 'kunci_tidak_sah' }
end

local member = ARGV[2]
if member == nil or member == '' then
  return { 'member_tidak_sah' }
end

local hasil = ARGV[3]
if hasil ~= 'ok' and hasil ~= 'rate_limit' and hasil ~= 'kuota_provider'
    and hasil ~= 'auth' and hasil ~= 'gagal_sementara' and hasil ~= 'netral' then
  return { 'hasil_tidak_sah' }
end

local retry_after = bersama.bulat(ARGV[4])
if retry_after == nil or retry_after < -1 then
  return { 'retry_after_tidak_sah' }
end

local konf = {}
for i, nama in ipairs({ 'bawaan', 'maks', 'kuota', 'ambang', 'dasar', 'auth', 'buka_maks' }) do
  local n = bersama.bulat(ARGV[4 + i])
  if n == nil or n < 1 then
    return { 'konfigurasi_tidak_sah' }
  end
  konf[nama] = n
end

local jitter = bersama.bulat(ARGV[12])
if jitter == nil or jitter < 800 or jitter > 1200 then
  return { 'jitter_tidak_sah' }
end

local kunci = KEYS[2]
local sekarang = bersama.mikro()

-- Keadaan tersimpan. HMGET mengembalikan `false` untuk medan yang tidak ada.
local f = redis.call('HMGET', kunci, 'k', 's', 'g', 'b', 'a', 'p')
local st = {
  k = f[1] or 'tertutup',
  s = tonumber(f[2] or '0') or 0,
  g = tonumber(f[3] or '0') or 0,
  b = tonumber(f[4] or '0') or 0,
  a = f[5] or nil,
  p = f[6] or nil
}
-- Istirahat yang sudah lewat sama dengan tertutup: gerbang token juga
-- meloloskannya tanpa menjadikannya probe.
if st.k == 'istirahat' and sekarang >= st.s then
  st.k = 'tertutup'
  st.a = nil
end

local probe = (st.k == 'setengah_terbuka' and st.p == member)

local function angka(n)
  return string.format('%.0f', n)
end

-- Tulis keadaan, atau hapus kunci bila sudah tertutup tanpa gagal beruntun.
local function tulis()
  redis.call('DEL', kunci)
  if st.k == 'tertutup' and st.g == 0 then
    return
  end
  local args = { 'k', st.k, 's', angka(st.s), 'g', angka(st.g), 'b', angka(st.b) }
  if st.a ~= nil then
    args[#args + 1] = 'a'
    args[#args + 1] = st.a
  end
  if st.p ~= nil then
    args[#args + 1] = 'p'
    args[#args + 1] = st.p
  end
  redis.call('HSET', kunci, unpack(args))
  local ttl = JAM_MS
  if st.k == 'istirahat' or st.k == 'terbuka' then
    ttl = math.max(0, math.floor((st.s - sekarang) / 1000)) + JAM_MS
  end
  redis.call('PEXPIRE', kunci, ttl)
end

-- Durasi buka sesudah `b` kali buka beruntun: `dasar x 2^(b-1)`, paling banyak
-- `buka_maks`, lalu jitter. Penggandaan berhenti di batas, tanpa pangkat besar.
local function durasi_buka(dasar, b)
  local d = dasar
  for _ = 2, b do
    if d >= konf.buka_maks then
      break
    end
    d = d * 2
  end
  if d > konf.buka_maks then
    d = konf.buka_maks
  end
  return d * 1000000 * jitter / 1000
end

-- Dari `istirahat` yang masih berjalan, `s` tidak pernah lebih pendek dari sisa istirahat: rentetan 5xx atau 401 tidak
-- boleh memendekkan istirahat 429 yang lebih panjang (sama seperti `istirahat` yang tidak memendekkan dirinya sendiri).
local function buka(dasar, b, alasan)
  local baru = sekarang + durasi_buka(dasar, b)
  if st.k == 'istirahat' and st.s > baru then
    baru = st.s
  end
  st.k = 'terbuka'
  st.b = b
  st.g = 0
  st.p = nil
  st.a = alasan
  st.s = baru
end

local function istirahat(detik, alasan)
  local baru = sekarang + detik * 1000000
  if st.k == 'istirahat' and st.s > baru then
    baru = st.s
    alasan = st.a
  end
  st.k = 'istirahat'
  st.s = baru
  st.a = alasan
  st.b = 0
  st.p = nil
end

local function lepas_probe(ke)
  redis.call('DEL', kunci)
  return { 'ok', ke, 'probe_berhasil' }
end

-- Keadaan buka (terbuka, setengah_terbuka) tanpa probe: hasil terlambat.
local buka_aktif = (st.k == 'terbuka' or st.k == 'setengah_terbuka')

if hasil == 'ok' or hasil == 'netral' then
  if probe then
    return lepas_probe('tertutup')
  end
  if hasil == 'ok' and st.k == 'tertutup' then
    st.g = 0
    tulis()
  end
  return { 'ok' }
end

if hasil == 'rate_limit' or hasil == 'kuota_provider' then
  if buka_aktif and not probe then
    return { 'ok' }
  end
  local detik
  if hasil == 'rate_limit' then
    detik = retry_after
    if detik < 0 then
      detik = konf.bawaan
    end
    detik = math.min(math.max(detik, 1), konf.maks)
  else
    detik = konf.kuota
  end
  local dari = st.k
  istirahat(detik, hasil)
  tulis()
  if dari == 'istirahat' then
    return { 'ok' }
  end
  return { 'ok', 'istirahat', hasil }
end

if hasil == 'auth' then
  if buka_aktif and not probe then
    return { 'ok' }
  end
  buka(konf.auth, st.b + 1, 'auth')
  tulis()
  return { 'ok', 'terbuka', probe and 'probe_gagal' or 'auth' }
end

-- hasil == 'gagal_sementara'
if probe then
  -- Probe yang gagal: durasi digandakan. Dasarnya mengikuti alasan buka asal,
  -- supaya breaker yang dibuka 401 tidak memendek karena probe-nya kena 5xx.
  local dasar = konf.dasar
  if st.a == 'auth' then
    dasar = konf.auth
  end
  buka(dasar, st.b + 1, st.a or 'gagal_sementara')
  tulis()
  return { 'ok', 'terbuka', 'probe_gagal' }
end
if buka_aktif then
  return { 'ok' }
end
st.g = st.g + 1
if st.g >= konf.ambang then
  buka(konf.dasar, 1, 'gagal_sementara')
  tulis()
  return { 'ok', 'terbuka', 'gagal_beruntun' }
end
tulis()
return { 'ok' }
