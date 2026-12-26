-- BERKAS HASIL RAKITAN (scripts/rakit-lua.sh), JANGAN DISUNTING.
-- Sumber: sehat_catat.lua di direktori ini, dengan potongan disisipkan pada baris `-- sisip:`.
-- Bentuk inilah yang dimuat ke Redis; berkas sumber tidak boleh dimuat langsung.
-- Buat ulang: make -C backend lua-rakit. Gate: make -C backend lua-rakit-check.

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

local siap = (function()
-- Potongan bersama: gerbang kesiapan Redis (ADR-0001 rev 15 §5a.2 butir 2).
--
-- BERKAS POTONGAN, bukan skrip. `scripts/rakit-lua.sh` menyisipkannya apa
-- adanya ke setiap skrip pada baris penanda `-- sisip: potongan/siap.lua
-- sebagai ...`; hasilnya ada di `rakitan/` dan itulah bentuk yang dimuat ke
-- Redis. Sandbox Redis tidak punya `dofile`, jadi berkas ini tidak pernah
-- dimuat sendiri (review 778f9fd, temuan blocking 2).
--
-- Setiap skrip kuota memanggil ini lebih dulu. Kunci `pr:siap` ditulis
-- controller sebagai langkah terakhir rebuild, berisi `run_id` Redis yang
-- sedang hidup. Pemanggil mengirim `run_id` yang dibacanya dari `INFO server`
-- saat (re)connect sebagai ARGV prefiks. Kalau nilai berbeda, Redis sudah
-- restart atau replika sudah dipromosikan, sehingga counter di memori belum
-- tentu mencerminkan PostgreSQL. Pemanggil memperlakukan `belum_siap` sebagai
-- "Redis tidak tersedia" (fail-closed, §5), bukan sebagai "kuota tersedia".
--
-- Kuncinya lewat `KEYS`, bukan konstanta di sini: aturan D1.7 menaruh
-- `pr:siap` sebagai `KEYS[1]` di setiap skrip, sehingga hash tag pool (bila
-- kelak dipakai) tetap satu jalur dengan kunci lain di skrip yang sama.
--
-- Karena disisipkan, isi berkas ini hanya boleh berisi fungsi dan konstanta,
-- tanpa efek samping dan tanpa bergantung pada ARGV global.

-- Mengembalikan `true` bila Redis siap untuk run_id ini, `false` bila belum.
local function siap(kunci, run_id)
  if kunci == nil or kunci == '' then
    return false
  end
  if run_id == nil or run_id == '' then
    return false
  end
  local nilai = redis.call('GET', kunci)
  if not nilai then
    return false
  end
  return nilai == run_id
end

-- Potongan ini disisipkan sebagai `local siap = (function() … end)()`, jadi
-- yang dikembalikan adalah fungsinya sendiri, bukan tabel.
return siap
end)()
local bersama = (function()
-- Potongan bersama: validasi argumen, jam Redis, dan jendela bergulir
-- (ADR-0001 rev 15 §5a.1 butir 1d).
--
-- BERKAS POTONGAN, bukan skrip. `scripts/rakit-lua.sh` menyisipkannya apa
-- adanya ke setiap skrip pada baris penanda `-- sisip: potongan/bersama.lua
-- sebagai bersama`; hasilnya ada di `rakitan/`. Sandbox Redis tidak punya
-- `dofile`, jadi berkas ini tidak pernah dimuat sendiri (review 778f9fd,
-- temuan blocking 2).
--
-- KUNCI LEWAT `KEYS`, bukan ARGV (D1.7). Setiap skrip menetapkan urutan
-- KEYS-nya di kepala berkas; potongan ini hanya menerima kunci yang sudah
-- dipilih pemanggil, sehingga tidak ada lagi `geser` ARGV yang harus dijaga
-- saat prefiks berubah.
--
-- §5a.1 butir 1d: periode dan nomor ember 10 menit dihitung SEKALI di Rust
-- dari `requested_at`, lalu dikirim sebagai argumen. Skrip tidak boleh
-- membaca jam untuk menentukan kunci. Kalau skrip yang menentukan kunci,
-- percobaan dengan `requested_at` 23:59:59,9 yang di-INCR pada 00:00:00,1
-- masuk ke periode berbeda dengan baris lognya, dan DQ-05 menjadi salah
-- positif di sekitar jam reset.
--
-- SATUAN `no_ember`. `no_ember` adalah NOMOR ember (`floor(unix/600)`), bukan
-- detik epoch dan bukan indeks cincin `nomor mod jumlah_ember` (D2.8). Jendela
-- bergulir adalah `no_ember - (jumlah_ember - 1) ..= no_ember`, yaitu
-- `jumlah_ember` ember dihitung dalam satuan ember. Mencampur satuan di sini
-- pernah membuat jendela menyempit dari 145 ember menjadi 145 detik (review
-- 778f9fd, temuan blocking 1). `batas_jendela` dan `di_jendela` di bawah
-- satu-satunya tempat aturan itu ditulis; skrip tidak boleh mengurangkan
-- sendiri.
--
-- JAM. Skrip memakai `redis.call('TIME')` untuk semua keputusan yang
-- bergantung pada waktu berjalan (skor slot, TAT GCRA), karena semuanya
-- dibandingkan dengan struktur data Redis yang sama dan Redis hanya punya satu
-- jam per instans. Asumsinya host disinkronkan NTP (addendum D3).

-- Bilangan bulat tanpa awalan nol (`-0` ditolak, `0` diterima).
local POLA_BULAT = '^%-?%d+$'

-- Nama field ember: `b<nomor ember>`.
local POLA_FIELD_EMBER = '^b(%d+)$'

local MODE = { bergulir = true, kalender = true }

-- Jam Redis dalam mikrodetik, satuan yang dipakai semua skor dan TAT.
local function mikro()
  -- `redis.call` mengembalikan SATU tabel, bukan beberapa nilai, jadi hasilnya
  -- dibaca per indeks.
  local t = redis.call('TIME')
  return tonumber(t[1]) * 1000000 + tonumber(t[2])
end

-- Bilangan bulat dari string, atau nil. `tonumber` tidak dipakai langsung
-- karena menerima `1.5`, `1e3`, dan spasi; semuanya harus ditolak.
local function bulat(nilai)
  if type(nilai) ~= 'string' then
    return nil
  end
  if not string.match(nilai, POLA_BULAT) then
    return nil
  end
  local n = tonumber(nilai)
  if n == nil or n ~= math.floor(n) then
    return nil
  end
  return n
end

-- Validasi bersama. Pemanggil Rust bergantung pada himpunan kode galat, bukan
-- pada urutannya. `kuota_efektif` harus bulat > 0, karena
-- `floor(kuota_harian × (1 − margin))` dengan `margin < 1` selalu > 0; nilai
-- tidak sah berarti bug konfigurasi, bukan kuota habis, jadi dilaporkan
-- sebagai galat, bukan penolakan.
--
-- `a` diisi pemanggil: `mode`, `kuota_efektif`, `jumlah_ember`, `no_ember`.
-- Field yang sah ditulis balik sebagai angka.
local function periksa(a)
  if MODE[a.mode] == nil then
    return 'mode_tidak_sah'
  end

  local kuota = bulat(a.kuota_efektif)
  if kuota == nil or kuota <= 0 then
    return 'kuota_efektif_tidak_sah'
  end
  a.kuota_efektif = kuota

  local ember = bulat(a.jumlah_ember)
  if ember == nil or ember < 1 then
    return 'jumlah_ember_tidak_sah'
  end
  a.jumlah_ember = ember

  local nomor = bulat(a.no_ember)
  if nomor == nil or nomor < 0 then
    return 'no_ember_tidak_sah'
  end
  a.no_ember = nomor

  return nil
end

-- Benar bila setiap kunci yang dikirim ada dan berbentuk string tidak kosong.
local function kunci_sah(...)
  local n = select('#', ...)
  if n == 0 then
    return false
  end
  for i = 1, n do
    local k = select(i, ...)
    if type(k) ~= 'string' or k == '' then
      return false
    end
  end
  return true
end

-- Batas bawah jendela bergulir dalam satuan ember: `jumlah_ember` ember
-- terakhir, termasuk ember berjalan (§5a.1 butir 1d). Dengan
-- `jumlah_ember = 145` batas ini berjarak tepat 24 jam dari awal ember
-- berjalan, jadi jendela tidak pernah lebih pendek dari 24 jam.
local function batas_jendela(a)
  return a.no_ember - (a.jumlah_ember - 1)
end

-- Benar bila field ember bernomor `n` dihitung pada jendela ini. Field dengan
-- nomor di luar rentang (lebih tua dari jendela, atau dari masa depan karena
-- jam pemanggil berbeda) tidak dihitung.
local function di_jendela(a, n)
  return n >= batas_jendela(a) and n <= a.no_ember
end

-- `terpakai` menurut §5a.1 butir 1b. `kalender`: counter per periode.
-- `bergulir`: jumlah ember di jendela. Keduanya angka, tidak pernah negatif.
local function terpakai(kunci_attempts, kunci_ember, a)
  if a.mode == 'kalender' then
    return tonumber(redis.call('GET', kunci_attempts) or '0')
  end
  local semua = redis.call('HGETALL', kunci_ember)
  local jumlah = 0
  for i = 1, #semua, 2 do
    local n = tonumber(string.match(semua[i], POLA_FIELD_EMBER))
    if n ~= nil and di_jendela(a, n) then
      jumlah = jumlah + tonumber(semua[i + 1])
    end
  end
  return jumlah
end

return {
  POLA_FIELD_EMBER = POLA_FIELD_EMBER,
  bulat = bulat,
  mikro = mikro,
  periksa = periksa,
  kunci_sah = kunci_sah,
  batas_jendela = batas_jendela,
  di_jendela = di_jendela,
  terpakai = terpakai
}
end)()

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
