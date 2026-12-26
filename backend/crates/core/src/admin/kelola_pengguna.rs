//! Layanan pengguna dan peran admin (ADR-0003 rev 6 §3.6c, spec f0-admin-api AC-39–AC-42, dan
//! docs/superpowers/specs/2026-11-18-user-management-design.md).
//!
//! Modul ini dipakai `backend-cli` dan handler admin API `/admin/v1/users`, supaya aturan peran,
//! audit, dan pencabutan sesi hanya ada di satu tempat. Setiap operasi tulis berjalan dalam satu
//! transaksi: efek, baris `audit_konfigurasi` (entitas `admin_user`), baris `audit_akses`
//! (`ubah_peran` untuk peran dan status aktif, `reset_mfa`, `tautkan_sso`, `lepas_sso`), serta
//! penghapusan sesi target ikut commit atau rollback bersama.
//!
//! Setiap panggilan membawa [`Pemanggil`]: siapa pelakunya ([`Rujukan`]: username dari `--oleh` di
//! CLI, id dari sesi di HTTP), dari mana ([`Jejak`]: sumber IP dan id sesi yang ditulis ke
//! `audit_akses`), dan jamnya. Pelaku di CLI dinyatakan lewat `--oleh`, tidak dibuktikan (risiko
//! sisa §3.6c), sehingga baris `audit_akses` dari jalur itu memakai penanda tetap
//! [`SUMBER_IP_CLI`] dan [`SESI_CLI`]; baris dari API membawa IP dan sesi yang sebenarnya.
//!
//! Satu platform_admin aktif boleh memberi peran apa pun, juga kepada dirinya sendiri, tanpa
//! penyetuju (ADR-0012, menggantikan A-02). "Penanggung jawab" (penandatangan SPTJM) adalah peran
//! organisasi BGN yang dibuktikan lewat rujukan SPTJM di `alasan`, bukan status di basis data
//! (keputusan Operator 10 November 2026, ARC-238); sistem tidak memeriksa orang kedua. Operasi baca
//! (`daftar`, `ambil_pengguna`) tidak butuh pelaku maupun alasan; operasi tulis butuh keduanya.
//!
//! Larangan aksi terhadap akun sendiri (nonaktifkan diri, cabut `platform_admin` sendiri, reset
//! kata sandi atau lepas SSO sendiri) hanya berlaku untuk jalur API ([`Jejak::batasi_diri_sendiri`]):
//! di sana pengaturan akun sendiri punya jalur sendiri di `/auth/me`. CLI tetap jalur darurat dan
//! tidak dibatasi selain oleh penjaga admin terakhir.
//!
//! Password tidak pernah masuk struktur audit, pesan galat, maupun `Debug`: modul ini hanya menerima
//! `&str` lalu langsung meng-hash-nya di luar transaksi, di thread blocking.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::admin::password::{
    GalatHash, HashGagal, KebijakanPassword, ParameterArgon2, hash_password,
};
use crate::audit::{
    AksesBaru, Aksi, AksiKonfigurasi, Alasan, AlasanTidakValid, EntitasKonfigurasi, GalatAudit,
    KonfigurasiBaru, Pelaku, Penulis, Peran,
};
use crate::config::Environment;

/// Nilai `audit_akses.sumber_ip` untuk aksi lewat CLI (kolom NOT NULL; CLI tidak punya IP klien).
pub const SUMBER_IP_CLI: &str = "cli";
/// Nilai `audit_akses.sesi_id` untuk aksi lewat CLI (kolom NOT NULL; CLI tidak punya sesi).
pub const SESI_CLI: &str = "cli";

/// Kunci advisory untuk menyerialkan bootstrap, supaya dua bootstrap bersamaan tidak sama-sama
/// melihat tabel kosong.
const KUNCI_BOOTSTRAP: i64 = 0x504f_4f4c_4253_5450; // "POOLBSTP"

/// Nama pengguna seed per peran (AC-42). Semuanya sintetis dan hanya ada di `dev`/`ci`.
pub const SEED_PLATFORM_ADMIN: &str = "seed-platform-admin";
/// Platform admin kedua untuk uji yang butuh dua admin (pelaku `mfa reset` tidak boleh sama dengan
/// targetnya; penjaga `AdminTerakhir`). Tidak menyetujui apa pun (ADR-0012).
pub const SEED_PENYETUJU: &str = "seed-penyetuju";
pub const SEED_OPERATOR: &str = "seed-operator";
pub const SEED_AUDITOR: &str = "seed-auditor";
pub const SEED_CLIENT_OWNER: &str = "seed-client-owner";
/// Platform admin yang juga auditor (uji e2e US-16, ADR-0003 §3.6c).
pub const SEED_ADMIN_AUDITOR: &str = "seed-admin-auditor";
/// Client sintetis tempat `seed-client-owner` terikat.
pub const SEED_CLIENT_NAMA: &str = "Client Sintetis Seed";

/// Alasan yang dicatat di audit untuk semua perubahan oleh `seed pengguna`.
const ALASAN_SEED: &str = "seed pengguna sintetis dev/ci (ADR-0003 §3.6c)";

/// Alasan yang ditulis server untuk penggantian kata sandi oleh pemiliknya sendiri (tidak ada
/// alasan dari pengguna: yang membuktikan adalah kata sandi lama).
const ALASAN_GANTI_PASSWORD: &str = "kata sandi diganti oleh pemilik akun (gantiPasswordMandiri)";

/// Panjang kata sandi sementara: 20 karakter base32, 100 bit, jauh di atas minimum 15 karakter.
const PANJANG_PASSWORD_SEMENTARA: usize = 20;

/// Dari mana sebuah operasi datang. Hanya mengubah penanda di baris audit dan larangan aksi diri.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cara {
    Cli,
    Api,
}

impl Cara {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Api => "api",
        }
    }
}

/// Jejak yang ditulis ke `audit_akses.sumber_ip` dan `audit_akses.sesi_id` oleh operasi pengguna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jejak {
    pub sumber_ip: String,
    pub sesi_id: String,
    pub cara: Cara,
}

impl Jejak {
    /// CLI: tidak ada IP klien dan tidak ada sesi; penanda tetap.
    pub fn cli() -> Self {
        Self {
            sumber_ip: SUMBER_IP_CLI.to_owned(),
            sesi_id: SESI_CLI.to_owned(),
            cara: Cara::Cli,
        }
    }

    /// API: IP klien dan id sesi admin dari permintaan (id sesi, bukan token cookie).
    pub fn api(sumber_ip: impl Into<String>, sesi_id: Uuid) -> Self {
        Self {
            sumber_ip: sumber_ip.into(),
            sesi_id: sesi_id.to_string(),
            cara: Cara::Api,
        }
    }

    /// Jalur admin API tidak boleh dipakai untuk aksi tertentu pada akun sendiri.
    fn batasi_diri_sendiri(&self) -> bool {
        self.cara == Cara::Api
    }

    /// Sesi yang dipertahankan saat operasi mencabut sesi pelaku sendiri (beri atau cabut peran
    /// pada diri sendiri). `None` untuk CLI: tidak ada sesi yang perlu dipertahankan.
    fn sesi_dipertahankan(&self) -> Option<Uuid> {
        Uuid::parse_str(&self.sesi_id).ok()
    }
}

/// Cara menunjuk pengguna: username (CLI) atau id (HTTP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rujukan<'a> {
    Username(&'a str),
    Id(Uuid),
}

impl Rujukan<'_> {
    /// Teks untuk pesan galat dan baris audit: username, atau id. Tidak pernah memuat password.
    fn tampil(&self) -> String {
        match self {
            Self::Username(u) => (*u).to_owned(),
            Self::Id(id) => id.to_string(),
        }
    }
}

/// Siapa bertindak, dari mana, dan kapan. `Copy`: dibuat sekali per perintah atau permintaan.
#[derive(Debug, Clone, Copy)]
pub struct Pemanggil<'a> {
    pub oleh: Rujukan<'a>,
    pub jejak: &'a Jejak,
    pub sekarang: DateTime<Utc>,
}

/// Kenapa sebuah operasi pengguna/peran ditolak. Pesan tidak pernah memuat password atau hash.
#[derive(Debug, thiserror::Error)]
pub enum GalatKelola {
    #[error("pelaku `{0}` tidak ditemukan")]
    PelakuTidakAda(String),
    #[error("pelaku `{0}` tidak aktif")]
    PelakuTidakAktif(String),
    #[error("pelaku `{0}` bukan platform admin aktif")]
    PelakuBukanAdmin(String),
    #[error("pengguna `{0}` tidak ditemukan")]
    TargetTidakAda(String),
    #[error("username `{0}` sudah dipakai")]
    UsernameDipakai(String),
    #[error("username wajib 3–100 karakter dari a-z, 0-9, titik, garis bawah, dan strip")]
    UsernameTidakValid,
    #[error("peran client_owner hanya untuk pengguna yang terikat client (--client saat buat)")]
    ClientOwnerTanpaClient,
    #[error("client `{0}` tidak ditemukan")]
    ClientTidakAda(Uuid),
    #[error("peran auditor di lingkungan poc wajib --berlaku-sampai (R-12)")]
    BerlakuSampaiWajib,
    #[error("--berlaku-sampai harus di masa depan")]
    BerlakuSampaiLewat,
    #[error(
        "peran platform_admin tidak boleh punya --berlaku-sampai (penjaga admin terakhir hanya \
         menghitung peran yang tidak kedaluwarsa)"
    )]
    BerlakuSampaiDilarang,
    #[error("pengguna sudah memegang peran {0}")]
    PeranSudahAda(Peran),
    /// Satu butir `peran` pada pembuatan pengguna ditolak. `indeks` adalah letaknya di daftar; `sebab`
    /// salah satu kesalahan yang sama dengan [`beri_peran`] (`PeranSudahAda` berarti peran ganda).
    #[error("peran ke-{indeks} ditolak: {sebab}")]
    PeranItem {
        indeks: usize,
        sebab: Box<GalatKelola>,
    },
    #[error("pengguna tidak memegang peran {0}")]
    PeranTidakAda(Peran),
    #[error("pengguna sudah {0}")]
    StatusSama(&'static str),
    #[error("pelaku tidak boleh menonaktifkan dirinya sendiri")]
    NonaktifkanDiriSendiri,
    #[error(
        "pelaku tidak boleh mencabut peran platform_admin miliknya sendiri lewat API (minta platform admin lain)"
    )]
    CabutAdminDiriSendiri,
    #[error(
        "pelaku tidak boleh melakukan ini pada akunnya sendiri (MFA, kata sandi, dan SSO sendiri diatur lewat pengaturan akun)"
    )]
    PelakuSamaDenganTarget,
    #[error("`{0}` tidak punya MFA (aktif maupun tertunda) untuk direset")]
    MfaTidakAda(String),
    #[error("subjek SSO harus 1 sampai 255 karakter, bukan spasi saja, tanpa karakter kontrol")]
    SsoSubjekTidakValid,
    #[error(
        "`{0}` sudah tertaut ke satu identitas SSO (lepas lebih dulu dengan `pengguna lepas-sso`)"
    )]
    SsoAkunSudahTertaut(String),
    #[error("identitas SSO itu sudah tertaut ke pengguna lain")]
    SsoIdentitasDipakai,
    #[error("`{0}` tidak punya tautan SSO untuk dilepas")]
    SsoTidakAda(String),
    #[error(
        "`{0}` adalah platform_admin aktif terakhir; mencabut peran atau menonaktifkannya \
         mengunci sistem. Angkat platform_admin lain terlebih dahulu"
    )]
    AdminTerakhir(String),
    #[error("bootstrap hanya boleh saat tabel pengguna kosong")]
    BootstrapDitolak,
    #[error("seed hanya boleh di POOLROUTER_ENV dev atau ci")]
    SeedDitolak,
    #[error(
        "pengguna seed `{0}` nonaktif; seed tidak mengaktifkannya kembali (pakai `pengguna aktifkan`)"
    )]
    SeedNonaktif(String),
    #[error("jalankan `seed pengguna` lebih dulu: seed-platform-admin belum ada")]
    SeedPenggunaBelumAda,
    #[error("kata sandi akun berubah setelah kata sandi lama diperiksa; tidak ada yang ditulis")]
    PasswordBerubah,
    #[error("{0}")]
    Password(HashGagal),
    #[error("{0}")]
    Alasan(#[from] AlasanTidakValid),
    #[error("audit: {0}")]
    Audit(#[from] GalatAudit),
    #[error("mfa: {0}")]
    Mfa(#[from] crate::admin::mfa::GalatMfa),
    #[error("basis data: {0}")]
    BasisData(#[from] sqlx::Error),
}

/// Status MFA seorang pengguna, untuk daftar dan detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusMfa {
    /// Tidak ada baris `pengguna_mfa`.
    TidakAda,
    /// Pendaftaran dimulai tetapi belum dikonfirmasi (`menunggu_konfirmasi`).
    Tertunda,
    Aktif,
}

/// Satu peran yang berlaku sekarang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeranBerlaku {
    pub peran: Peran,
    pub berlaku_sampai: Option<DateTime<Utc>>,
    pub diberikan_at: DateTime<Utc>,
}

/// Satu pengguna untuk daftar, detail, dan `daftar` CLI. Tanpa hash password dan tanpa subjek SSO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PenggunaLengkap {
    pub pengguna_id: Uuid,
    pub username: String,
    pub aktif: bool,
    pub client_id: Option<Uuid>,
    pub client_nama: Option<String>,
    /// Peran yang berlaku sekarang (belum dicabut dan belum lewat `berlaku_sampai`), urut nama.
    pub peran: Vec<PeranBerlaku>,
    pub mfa: StatusMfa,
    /// Kapan tautan SSO dibuat; `None` bila tidak tertaut.
    pub sso_ditautkan_at: Option<DateTime<Utc>>,
    pub ganti_password_wajib: bool,
    pub dibuat_at: DateTime<Utc>,
}

/// Permintaan memberi peran.
#[derive(Debug, Clone, Copy)]
pub struct PemberianPeran<'a> {
    pub target: Rujukan<'a>,
    pub peran: Peran,
    pub berlaku_sampai: Option<DateTime<Utc>>,
}

/// Satu peran yang diberikan bersama pembuatan pengguna ([`buat_pengguna`]).
#[derive(Debug, Clone, Copy)]
pub struct PeranAwal {
    pub peran: Peran,
    pub berlaku_sampai: Option<DateTime<Utc>>,
}

/// Hasil `seed pengguna`: berapa baris yang benar-benar dibuat (0 pada jalan kedua).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HasilSeed {
    pub pengguna_baru: u32,
    pub peran_baru: u32,
    pub client_baru: u32,
}

/// Bentuk username untuk akun BARU: `^[a-z0-9._-]{3,100}$`. Lebih sempit dari CHECK
/// `admin_user.username` (huruf kecil, 3 sampai 100 karakter), sengaja tanpa migrasi supaya baris lama
/// tidak terganggu: username adalah teks bebas dalam audit dan layar, jadi spasi, karakter kontrol,
/// huruf mirip (Cyrillic "а") atau lebar nol tidak boleh masuk. Hanya ASCII, jadi panjang byte sama
/// dengan jumlah karakter.
pub fn username_sah(username: &str) -> bool {
    (3..=100).contains(&username.len())
        && username
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
}

/// Kata sandi sementara untuk pengguna baru atau reset oleh admin: 20 karakter base32 dari CSPRNG
/// OS (alfabet `A-Z2-7`, 5 bit per karakter, 100 bit). Lolos kebijakan F0; diulang bila kebetulan
/// menabrak heuristik "terlalu umum" (peluangnya di bawah 2^-60).
pub fn password_sementara() -> Zeroizing<String> {
    const ABJAD: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let kebijakan = KebijakanPassword::f0();
    (0..8)
        .find_map(|_| {
            let mut acak = [0u8; PANJANG_PASSWORD_SEMENTARA];
            // Tanpa CSPRNG lebih baik menolak menerbitkan kata sandi lemah (sama seperti TokenSesi).
            getrandom::fill(&mut acak).expect("CSPRNG tidak tersedia");
            let kata: Zeroizing<String> = Zeroizing::new(
                acak.iter()
                    .map(|b| ABJAD[usize::from(b & 31)] as char)
                    .collect(),
            );
            acak.zeroize();
            kebijakan.periksa(&kata).is_ok().then_some(kata)
        })
        .expect("kata sandi sementara acak selalu lolos kebijakan")
}

/// Hash tetap dalam `Zeroizing` sampai titik bind ke SQL (`&Zeroizing<String>` otomatis menjadi
/// `&str` di parameter `sisipkan_pengguna`), supaya salinannya terhapus saat di-drop. Argon2id
/// sengaja lambat, jadi berjalan di thread blocking, di luar transaksi dan di luar worker async.
async fn hash(password: &str) -> Result<Zeroizing<String>, GalatKelola> {
    let salinan = Zeroizing::new(password.to_owned());
    tokio::task::spawn_blocking(move || {
        hash_password(&salinan, KebijakanPassword::f0(), ParameterArgon2::OWASP)
    })
    .await
    .map_err(|_| GalatKelola::Password(HashGagal::Hash(GalatHash)))?
    .map_err(GalatKelola::Password)
}

#[derive(Debug, Clone)]
struct BarisPengguna {
    pengguna_id: Uuid,
    username: String,
    aktif: bool,
    client_id: Option<Uuid>,
}

impl From<(Uuid, String, bool, Option<Uuid>)> for BarisPengguna {
    fn from((pengguna_id, username, aktif, client_id): (Uuid, String, bool, Option<Uuid>)) -> Self {
        Self {
            pengguna_id,
            username,
            aktif,
            client_id,
        }
    }
}

async fn cari(
    conn: &mut PgConnection,
    r: Rujukan<'_>,
) -> Result<Option<BarisPengguna>, sqlx::Error> {
    let baris: Option<(Uuid, String, bool, Option<Uuid>)> = match r {
        Rujukan::Username(u) => sqlx::query_as(
            "SELECT pengguna_id, username, aktif, client_id FROM admin_user WHERE username = $1",
        )
        .bind(u)
        .fetch_optional(conn)
        .await?,
        Rujukan::Id(id) => sqlx::query_as(
            "SELECT pengguna_id, username, aktif, client_id FROM admin_user WHERE pengguna_id = $1",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?,
    };
    Ok(baris.map(BarisPengguna::from))
}

async fn peran_berlaku(
    conn: &mut PgConnection,
    pengguna_id: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<Vec<Peran>, sqlx::Error> {
    let baris: Vec<(String,)> = sqlx::query_as(
        "SELECT peran FROM admin_user_peran \
         WHERE pengguna_id = $1 AND dicabut_at IS NULL \
           AND (berlaku_sampai IS NULL OR berlaku_sampai > $2) \
         ORDER BY peran",
    )
    .bind(pengguna_id)
    .bind(sekarang)
    .fetch_all(conn)
    .await?;
    Ok(baris
        .iter()
        .filter_map(|(p,)| super::pengguna::peran_dari_teks(p))
        .collect())
}

/// Pelaku wajib ada, aktif, dan memegang peran platform admin yang berlaku (§3.6c). Mengembalikan
/// baris pelaku, supaya pemanggil bisa membandingkannya dengan target.
async fn pelaku_admin(
    conn: &mut PgConnection,
    oleh: Rujukan<'_>,
    sekarang: DateTime<Utc>,
) -> Result<BarisPengguna, GalatKelola> {
    let p = cari(conn, oleh)
        .await?
        .ok_or_else(|| GalatKelola::PelakuTidakAda(oleh.tampil()))?;
    if !p.aktif {
        return Err(GalatKelola::PelakuTidakAktif(p.username));
    }
    if !peran_berlaku(conn, p.pengguna_id, sekarang)
        .await?
        .contains(&Peran::PlatformAdmin)
    {
        return Err(GalatKelola::PelakuBukanAdmin(p.username));
    }
    Ok(p)
}

/// Baca target dan kunci barisnya sampai transaksi selesai. Dua perintah bersamaan pada target yang
/// sama (aktifkan dua kali, beri peran yang sama dua kali) diserialkan di sini: yang kedua menunggu,
/// lalu membaca keadaan yang sudah di-commit yang pertama dan ditolak (`StatusSama`, `PeranSudahAda`,
/// `PeranTidakAda`) alih-alih menulis baris audit ganda. Wajib dipanggil SEBELUM membaca status atau
/// peran target. Memakai `FOR NO KEY UPDATE`, bukan `FOR UPDATE`: `FOR UPDATE` bentrok dengan
/// `FOR KEY SHARE` yang diambil FK audit pada baris pelaku, sehingga dua admin yang saling menjadi
/// target dan pelaku bisa saling menunggu (deadlock). Ini juga tidak bentrok dengan
/// [`kunci_admin_aktif`], yang memakai mode sama dan urutan `pengguna_id`.
async fn target(conn: &mut PgConnection, r: Rujukan<'_>) -> Result<BarisPengguna, GalatKelola> {
    let baris: Option<(Uuid, String, bool, Option<Uuid>)> = match r {
        Rujukan::Username(u) => sqlx::query_as(
            "SELECT pengguna_id, username, aktif, client_id FROM admin_user WHERE username = $1 \
                 FOR NO KEY UPDATE",
        )
        .bind(u)
        .fetch_optional(conn)
        .await?,
        Rujukan::Id(id) => {
            sqlx::query_as(
                "SELECT pengguna_id, username, aktif, client_id FROM admin_user \
                 WHERE pengguna_id = $1 FOR NO KEY UPDATE",
            )
            .bind(id)
            .fetch_optional(conn)
            .await?
        }
    };
    baris
        .map(BarisPengguna::from)
        .ok_or_else(|| GalatKelola::TargetTidakAda(r.tampil()))
}

/// Serialisasikan semua operasi yang bisa mengurangi platform_admin aktif. Kunci diambil pada SEMUA
/// baris pengguna aktif, berurutan menurut `pengguna_id` (urutan sama, tanpa deadlock), bukan hanya
/// baris target: dua operasi pada dua admin berbeda tetap berebut kunci yang sama, jadi yang kedua
/// menunggu, lalu membaca keadaan yang sudah di-commit yang pertama. Wajib dipanggil SEBELUM
/// `pelaku_admin` dan sebagai pernyataan sendiri, karena snapshot pernyataan READ COMMITTED yang
/// sudah berjalan tidak melihat commit yang ditunggunya. `FOR NO KEY UPDATE` tidak bentrok dengan
/// `FOR KEY SHARE` milik FK audit.
async fn kunci_admin_aktif(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT pengguna_id FROM admin_user WHERE aktif ORDER BY pengguna_id FOR NO KEY UPDATE",
    )
    .fetch_all(conn)
    .await?;
    Ok(())
}

/// Tolak bila `t` platform_admin aktif terakhir. Yang dihitung hanya platform_admin aktif LAIN yang
/// perannya tidak kedaluwarsa (`berlaku_sampai IS NULL`): peran berbatas waktu bisa lenyap tanpa ada
/// yang menjalankan perintah, lalu sistem tanpa admin. `periksa_pemberian` menolak pemberian baru
/// dengan `berlaku_sampai`; baris lama atau hasil SQL langsung tidak dihitung. Dipanggil setelah
/// [`kunci_admin_aktif`].
async fn jaga_admin_terakhir(
    conn: &mut PgConnection,
    t: &BarisPengguna,
    sekarang: DateTime<Utc>,
) -> Result<(), GalatKelola> {
    if !t.aktif
        || !peran_berlaku(conn, t.pengguna_id, sekarang)
            .await?
            .contains(&Peran::PlatformAdmin)
    {
        return Ok(());
    }
    let lain: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_user u \
         WHERE u.aktif AND u.pengguna_id <> $1 AND EXISTS ( \
           SELECT 1 FROM admin_user_peran p \
           WHERE p.pengguna_id = u.pengguna_id AND p.peran = $2 AND p.dicabut_at IS NULL \
             AND p.berlaku_sampai IS NULL)",
    )
    .bind(t.pengguna_id)
    .bind(Peran::PlatformAdmin.as_str())
    .fetch_one(conn)
    .await?;
    if lain == 0 {
        return Err(GalatKelola::AdminTerakhir(t.username.clone()));
    }
    Ok(())
}

async fn sisipkan_pengguna(
    conn: &mut PgConnection,
    username: &str,
    password_hash: &str,
    client_id: Option<Uuid>,
    ganti_password_wajib: bool,
) -> Result<Uuid, GalatKelola> {
    let id = Uuid::now_v7();
    let hasil = sqlx::query(
        "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id, ganti_password_wajib) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (username) DO NOTHING",
    )
    .bind(id)
    .bind(username)
    .bind(password_hash)
    .bind(client_id)
    .bind(ganti_password_wajib)
    .execute(conn)
    .await?;
    if hasil.rows_affected() == 0 {
        return Err(GalatKelola::UsernameDipakai(username.to_owned()));
    }
    Ok(id)
}

/// Tulis peran. Peran yang pernah dicabut atau kedaluwarsa diperbarui di baris yang sama karena
/// kunci primernya `(pengguna_id, peran)`.
async fn simpan_peran(
    conn: &mut PgConnection,
    target: Uuid,
    peran: Peran,
    diajukan_oleh: Uuid,
    berlaku_sampai: Option<DateTime<Utc>>,
) -> Result<(), sqlx::Error> {
    // `disetujui_oleh` is unused since ADR-0012: always NULL, also when an old row is granted again.
    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (pengguna_id, peran) DO UPDATE SET \
           diajukan_oleh = EXCLUDED.diajukan_oleh, disetujui_oleh = NULL, \
           berlaku_sampai = EXCLUDED.berlaku_sampai, diberikan_at = now(), dicabut_at = NULL",
    )
    .bind(target)
    .bind(peran.as_str())
    .bind(diajukan_oleh)
    .bind(berlaku_sampai)
    .execute(conn)
    .await?;
    Ok(())
}

/// Hapus sesi target (§3.6: perubahan peran/penonaktifan berlaku seketika). `kecuali` adalah sesi
/// yang dipertahankan: sesi pelaku sendiri saat ia mengubah perannya sendiri, supaya admin yang
/// memberi dirinya sebuah peran tidak ikut keluar.
async fn cabut_sesi(
    conn: &mut PgConnection,
    target: Uuid,
    kecuali: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM admin_session WHERE pengguna_id = $1 AND ($2::uuid IS NULL OR sesi_id <> $2)",
    )
    .bind(target)
    .bind(kecuali)
    .execute(conn)
    .await?
    .rows_affected())
}

/// Sesi yang dipertahankan saat sesi `target` dicabut: hanya bila target adalah pelaku sendiri.
fn dipertahankan(j: &Jejak, target: Uuid, pelaku: Uuid) -> Option<Uuid> {
    if target == pelaku {
        j.sesi_dipertahankan()
    } else {
        None
    }
}

/// `rincian` ditambah penanda jalur (`cli` atau `api`), supaya auditor tahu dari mana aksinya datang.
fn dengan_cara(mut rincian: Value, j: &Jejak) -> Value {
    if let Value::Object(peta) = &mut rincian {
        peta.insert("cara".to_owned(), json!(j.cara.as_str()));
    }
    rincian
}

/// Satu baris `audit_akses` `ubah_peran`. Target dan perubahan masuk `filter_kueri`, karena
/// `target_pengguna_id` hanya boleh terisi untuk aksi MFA dan SSO (`chk_audit_target_pengguna`).
/// Sumber IP dan sesi berasal dari [`Jejak`]: nyata di API, penanda tetap di CLI.
///
/// Diterima, bukan diperbaiki (ARC-238 butir 5): auditor mencari target lewat
/// `filter_kueri->>'target_pengguna_id'` (jsonb), bukan kolom `target_pengguna_id`. Memindahkannya ke
/// kolom butuh migrasi yang melonggarkan CHECK di tabel audit append-only dan mengubah kontrak data
/// (kolom itu sengaja khusus MFA). Volume `ubah_peran` kecil (puluhan pengguna), jadi tanpa indeks.
async fn catat_ubah_peran(
    tx: &mut Transaction<'static, Postgres>,
    pelaku: Uuid,
    rincian: Value,
    alasan: &Alasan,
    jejak: &Jejak,
) -> Result<(), GalatKelola> {
    let baris = AksesBaru::berhasil(Pelaku::baru(pelaku, Peran::PlatformAdmin), Aksi::UbahPeran)
        .dengan_filter(dengan_cara(rincian, jejak))
        .dengan_alasan(alasan.clone())
        .dengan_sumber_ip(jejak.sumber_ip.clone())
        .dengan_sesi(jejak.sesi_id.clone());
    Penulis::baru(tx).catat_akses(baris).await?;
    Ok(())
}

async fn catat_konfigurasi(
    tx: &mut Transaction<'static, Postgres>,
    baris: KonfigurasiBaru,
) -> Result<(), GalatKelola> {
    Penulis::baru(tx).catat_konfigurasi(&baris).await?;
    Ok(())
}

fn nilai_pengguna(username: &str, aktif: bool, client_id: Option<Uuid>) -> Value {
    json!({ "username": username, "aktif": aktif, "client_id": client_id })
}

/// Bootstrap platform admin pertama. Hanya berhasil bila `admin_user` kosong; pemeriksaan dan
/// penyisipan diserialkan dengan advisory lock di transaksi yang sama.
pub async fn bootstrap(
    pool: &PgPool,
    username: &str,
    password: &str,
    alasan: &Alasan,
) -> Result<Uuid, GalatKelola> {
    if !username_sah(username) {
        return Err(GalatKelola::UsernameTidakValid);
    }
    let password_hash = hash(password).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(KUNCI_BOOTSTRAP)
        .execute(&mut *tx)
        .await?;
    let ada: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user)")
        .fetch_one(&mut *tx)
        .await?;
    if ada {
        return Err(GalatKelola::BootstrapDitolak);
    }
    let id = buat_admin_pertama(&mut tx, username, &password_hash, alasan, "bootstrap").await?;
    tx.commit().await?;
    Ok(id)
}

/// Platform admin yang mengajukan perannya sendiri. Hanya dipanggil oleh bootstrap (tabel kosong) dan
/// oleh seed (`dev`/`ci`); keduanya sudah memeriksa syaratnya sebelum ke sini.
async fn buat_admin_pertama(
    tx: &mut Transaction<'static, Postgres>,
    username: &str,
    password_hash: &str,
    alasan: &Alasan,
    operasi: &str,
) -> Result<Uuid, GalatKelola> {
    let id = sisipkan_pengguna(tx, username, password_hash, None, false).await?;
    simpan_peran(tx, id, Peran::PlatformAdmin, id, None).await?;
    catat_konfigurasi(
        tx,
        KonfigurasiBaru {
            pelaku: id,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(id),
            aksi: AksiKonfigurasi::Buat,
            nilai_lama: None,
            nilai_baru: Some(nilai_pengguna(username, true, None)),
            alasan: alasan.clone(),
        },
    )
    .await?;
    catat_ubah_peran(
        tx,
        id,
        json!({ "operasi": operasi, "target_pengguna_id": id, "target": username,
                "peran": Peran::PlatformAdmin.as_str(), "perubahan": "beri" }),
        alasan,
        &Jejak::cli(),
    )
    .await?;
    Ok(id)
}

/// Buat pengguna, dengan peran awal bila `peran` tidak kosong. Akun, baris `audit_konfigurasi` `buat`,
/// dan setiap pemberian peran ditulis dalam satu transaksi; satu kegagalan membatalkan semuanya. Tiap
/// peran lewat jalur [`beri_peran`] yang sama (aturan, `ubah_peran`, `audit_konfigurasi` `ubah`),
/// berurutan, jadi jejaknya sama dengan membuat akun lalu memberi peran satu per satu. Butir yang
/// ditolak dibungkus [`GalatKelola::PeranItem`] dengan letaknya di daftar. `ganti_wajib` menandai kata
/// sandi sebagai sementara: pemiliknya wajib menggantinya sebelum bisa memakai konsol (API). CLI
/// memanggil dengan `false` dan tanpa peran: admin yang mengetik kata sandi itu sendiri memang
/// mengetahuinya, dan peran diberikan terpisah.
#[allow(clippy::too_many_arguments)]
pub async fn buat_pengguna(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    username: &str,
    client_id: Option<Uuid>,
    password: &str,
    ganti_wajib: bool,
    peran: &[PeranAwal],
    alasan: &Alasan,
    env: Environment,
) -> Result<Uuid, GalatKelola> {
    if !username_sah(username) {
        return Err(GalatKelola::UsernameTidakValid);
    }
    let password_hash = hash(password).await?;
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    if let Some(c) = client_id {
        let ada: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM client WHERE client_id = $1)")
                .bind(c)
                .fetch_one(&mut *tx)
                .await?;
        if !ada {
            return Err(GalatKelola::ClientTidakAda(c));
        }
    }
    let id = sisipkan_pengguna(&mut tx, username, &password_hash, client_id, ganti_wajib).await?;
    let mut nilai = nilai_pengguna(username, true, client_id);
    if ganti_wajib {
        nilai["ganti_password_wajib"] = json!(true);
    }
    catat_konfigurasi(
        &mut tx,
        KonfigurasiBaru {
            pelaku: pelaku.pengguna_id,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(id),
            aksi: AksiKonfigurasi::Buat,
            nilai_lama: None,
            nilai_baru: Some(nilai),
            alasan: alasan.clone(),
        },
    )
    .await?;
    let baru = BarisPengguna {
        pengguna_id: id,
        username: username.to_owned(),
        aktif: true,
        client_id,
    };
    for (indeks, awal) in peran.iter().enumerate() {
        tulis_pemberian(
            &mut tx,
            p,
            pelaku.pengguna_id,
            &baru,
            awal.peran,
            awal.berlaku_sampai,
            alasan,
            env,
        )
        .await
        .map_err(|e| match e {
            GalatKelola::ClientOwnerTanpaClient
            | GalatKelola::BerlakuSampaiWajib
            | GalatKelola::BerlakuSampaiLewat
            | GalatKelola::BerlakuSampaiDilarang
            | GalatKelola::PeranSudahAda(_) => GalatKelola::PeranItem {
                indeks,
                sebab: Box::new(e),
            },
            e => e,
        })?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Ganti kata sandi `target` oleh admin: hash baru, `ganti_password_wajib = true`, dan semua sesi
/// target dihapus, dalam satu transaksi dengan satu baris `audit_konfigurasi`
/// (`ubah {password: "direset", ganti_password_wajib: true}`, tanpa kata sandi maupun hash). Kata
/// sandi sementara diterbitkan pemanggil (lihat [`password_sementara`]) dan diserahkan ke admin sekali.
/// Di API, admin tidak boleh mereset kata sandinya sendiri (pakai `gantiPasswordMandiri`).
pub async fn reset_password(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    password: &str,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    let password_hash = hash(password).await?;
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    if p.jejak.batasi_diri_sendiri() && t.pengguna_id == pelaku.pengguna_id {
        return Err(GalatKelola::PelakuSamaDenganTarget);
    }
    sqlx::query(
        "UPDATE admin_user SET password_hash = $2, ganti_password_wajib = true, diubah_at = now() \
         WHERE pengguna_id = $1",
    )
    .bind(t.pengguna_id)
    .bind(password_hash.as_str())
    .execute(&mut *tx)
    .await?;
    cabut_sesi(
        &mut tx,
        t.pengguna_id,
        dipertahankan(p.jejak, t.pengguna_id, pelaku.pengguna_id),
    )
    .await?;
    catat_konfigurasi(
        &mut tx,
        KonfigurasiBaru {
            pelaku: pelaku.pengguna_id,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(t.pengguna_id),
            aksi: AksiKonfigurasi::Ubah,
            nilai_lama: None,
            nilai_baru: Some(json!({ "password": "direset", "ganti_password_wajib": true })),
            alasan: alasan.clone(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Pemilik akun mengganti kata sandinya sendiri (`gantiPasswordMandiri`). Pemanggil sudah
/// membuktikan kata sandi lama dan sudah memeriksa kebijakan kata sandi baru (di sini diperiksa lagi
/// oleh `hash_password`). Satu transaksi: hash baru, `ganti_password_wajib = false`, semua sesi lain
/// akun dihapus (sesi ini, `kecuali_sesi`, tetap), dan satu baris `audit_konfigurasi`
/// (`ubah {password: "diganti"}`) dengan alasan yang ditulis server.
///
/// `hash_lama` adalah hash yang dibaca dan dicocokkan pemanggil dengan kata sandi lama. Penulisan
/// bersyarat pada hash itu (`WHERE password_hash = hash_lama`): bila kata sandi akun berubah di antara
/// pemeriksaan dan penulisan (reset oleh admin), tidak ada yang ditulis dan hasilnya
/// [`GalatKelola::PasswordBerubah`], jadi reset admin tidak tertimpa dan `ganti_password_wajib` tidak
/// turun.
pub async fn ganti_password_sendiri(
    pool: &PgPool,
    pengguna_id: Uuid,
    password_baru: &str,
    kecuali_sesi: Uuid,
    hash_lama: &str,
) -> Result<(), GalatKelola> {
    let password_hash = hash(password_baru).await?;
    let mut tx = pool.begin().await?;
    let aktif: Option<bool> =
        sqlx::query_scalar("SELECT aktif FROM admin_user WHERE pengguna_id = $1 FOR NO KEY UPDATE")
            .bind(pengguna_id)
            .fetch_optional(&mut *tx)
            .await?;
    if aktif != Some(true) {
        return Err(GalatKelola::TargetTidakAda(pengguna_id.to_string()));
    }
    let ditulis = sqlx::query(
        "UPDATE admin_user SET password_hash = $2, ganti_password_wajib = false, diubah_at = now() \
         WHERE pengguna_id = $1 AND password_hash = $3",
    )
    .bind(pengguna_id)
    .bind(password_hash.as_str())
    .bind(hash_lama)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if ditulis == 0 {
        return Err(GalatKelola::PasswordBerubah);
    }
    cabut_sesi(&mut tx, pengguna_id, Some(kecuali_sesi)).await?;
    catat_konfigurasi(
        &mut tx,
        KonfigurasiBaru {
            pelaku: pengguna_id,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(pengguna_id),
            aksi: AksiKonfigurasi::Ubah,
            nilai_lama: None,
            nilai_baru: Some(json!({ "password": "diganti" })),
            alasan: Alasan::baru(ALASAN_GANTI_PASSWORD)?,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Fakta yang dibutuhkan pemeriksaan pemberian peran, dikumpulkan dari basis data oleh pemanggil.
#[derive(Debug, Clone, Copy)]
pub struct SyaratPemberian {
    pub peran: Peran,
    pub target_punya_client: bool,
    pub berlaku_sampai: Option<DateTime<Utc>>,
}

/// Syarat peran sebelum menyentuh basis data. Tidak ada penyetuju dan tidak ada larangan memberi diri
/// sendiri (ADR-0012). Fungsi murni supaya aturannya teruji tanpa PostgreSQL.
pub fn periksa_pemberian(
    s: &SyaratPemberian,
    env: Environment,
    sekarang: DateTime<Utc>,
) -> Result<(), GalatKelola> {
    if s.peran == Peran::PlatformAdmin && s.berlaku_sampai.is_some() {
        return Err(GalatKelola::BerlakuSampaiDilarang);
    }
    if s.peran == Peran::ClientOwner && !s.target_punya_client {
        return Err(GalatKelola::ClientOwnerTanpaClient);
    }
    if s.peran == Peran::Auditor && env == Environment::Poc && s.berlaku_sampai.is_none() {
        return Err(GalatKelola::BerlakuSampaiWajib);
    }
    if s.berlaku_sampai.is_some_and(|b| b <= sekarang) {
        return Err(GalatKelola::BerlakuSampaiLewat);
    }
    Ok(())
}

/// Beri peran. Menulis peran, satu `audit_akses` `ubah_peran`, satu `audit_konfigurasi`, dan
/// mencabut semua sesi target dalam satu transaksi (AC-41). Bila pelaku memberi dirinya sendiri,
/// sesinya sendiri dipertahankan.
pub async fn beri_peran(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    g: &PemberianPeran<'_>,
    alasan: &Alasan,
    env: Environment,
) -> Result<(), GalatKelola> {
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, g.target).await?;
    tulis_pemberian(
        &mut tx,
        p,
        pelaku.pengguna_id,
        &t,
        g.peran,
        g.berlaku_sampai,
        alasan,
        env,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Isi satu pemberian peran di transaksi pemanggil: aturan, baris peran, pencabutan sesi, dan dua
/// baris audit. Satu-satunya tempat aturan itu hidup; dipakai [`beri_peran`] dan [`buat_pengguna`].
#[allow(clippy::too_many_arguments)]
async fn tulis_pemberian(
    tx: &mut Transaction<'static, Postgres>,
    p: &Pemanggil<'_>,
    pelaku: Uuid,
    t: &BarisPengguna,
    peran: Peran,
    berlaku_sampai: Option<DateTime<Utc>>,
    alasan: &Alasan,
    env: Environment,
) -> Result<(), GalatKelola> {
    periksa_pemberian(
        &SyaratPemberian {
            peran,
            target_punya_client: t.client_id.is_some(),
            berlaku_sampai,
        },
        env,
        p.sekarang,
    )?;
    let lama = peran_berlaku(tx, t.pengguna_id, p.sekarang).await?;
    if lama.contains(&peran) {
        return Err(GalatKelola::PeranSudahAda(peran));
    }
    simpan_peran(tx, t.pengguna_id, peran, pelaku, berlaku_sampai).await?;
    let sesi = cabut_sesi(
        tx,
        t.pengguna_id,
        dipertahankan(p.jejak, t.pengguna_id, pelaku),
    )
    .await?;
    let mut baru = lama.clone();
    baru.push(peran);
    baru.sort_by_key(|r| r.as_str());
    tulis_audit_peran(
        tx,
        pelaku,
        t,
        peran,
        "beri",
        &lama,
        &baru,
        json!({ "berlaku_sampai": berlaku_sampai, "sesi_dicabut": sesi }),
        alasan,
        p.jejak,
    )
    .await
}

/// Cabut peran, dengan audit dan pencabutan sesi yang sama dengan [`beri_peran`]. Di API, admin
/// tidak boleh mencabut peran `platform_admin` miliknya sendiri (`CabutAdminDiriSendiri`).
pub async fn cabut_peran(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    peran: Peran,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    let mut tx = pool.begin().await?;
    if peran == Peran::PlatformAdmin {
        kunci_admin_aktif(&mut tx).await?;
    }
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    let lama = peran_berlaku(&mut tx, t.pengguna_id, p.sekarang).await?;
    if !lama.contains(&peran) {
        return Err(GalatKelola::PeranTidakAda(peran));
    }
    if peran == Peran::PlatformAdmin {
        if p.jejak.batasi_diri_sendiri() && t.pengguna_id == pelaku.pengguna_id {
            return Err(GalatKelola::CabutAdminDiriSendiri);
        }
        jaga_admin_terakhir(&mut tx, &t, p.sekarang).await?;
    }
    sqlx::query(
        "UPDATE admin_user_peran SET dicabut_at = now() \
         WHERE pengguna_id = $1 AND peran = $2 AND dicabut_at IS NULL",
    )
    .bind(t.pengguna_id)
    .bind(peran.as_str())
    .execute(&mut *tx)
    .await?;
    let sesi = cabut_sesi(
        &mut tx,
        t.pengguna_id,
        dipertahankan(p.jejak, t.pengguna_id, pelaku.pengguna_id),
    )
    .await?;
    let baru: Vec<Peran> = lama.iter().copied().filter(|r| *r != peran).collect();
    tulis_audit_peran(
        &mut tx,
        pelaku.pengguna_id,
        &t,
        peran,
        "cabut",
        &lama,
        &baru,
        json!({ "sesi_dicabut": sesi }),
        alasan,
        p.jejak,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

fn nama_peran(daftar: &[Peran]) -> Vec<&'static str> {
    daftar.iter().map(|r| r.as_str()).collect()
}

#[allow(clippy::too_many_arguments)]
async fn tulis_audit_peran(
    tx: &mut Transaction<'static, Postgres>,
    pelaku: Uuid,
    t: &BarisPengguna,
    peran: Peran,
    perubahan: &str,
    lama: &[Peran],
    baru: &[Peran],
    tambahan: Value,
    alasan: &Alasan,
    jejak: &Jejak,
) -> Result<(), GalatKelola> {
    catat_ubah_peran(
        tx,
        pelaku,
        json!({ "operasi": "peran", "target_pengguna_id": t.pengguna_id, "target": t.username,
                "peran": peran.as_str(), "perubahan": perubahan, "rincian": tambahan }),
        alasan,
        jejak,
    )
    .await?;
    catat_konfigurasi(
        tx,
        KonfigurasiBaru {
            pelaku,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(t.pengguna_id),
            aksi: AksiKonfigurasi::Ubah,
            nilai_lama: Some(json!({ "peran": nama_peran(lama) })),
            nilai_baru: Some(json!({ "peran": nama_peran(baru) })),
            alasan: alasan.clone(),
        },
    )
    .await
}

/// Nonaktifkan (`aktif = false`) atau aktifkan kembali pengguna. Penonaktifan mencabut semua sesinya.
pub async fn ubah_aktif(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    aktif: bool,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    let mut tx = pool.begin().await?;
    if !aktif {
        kunci_admin_aktif(&mut tx).await?;
    }
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    if !aktif && t.pengguna_id == pelaku.pengguna_id {
        return Err(GalatKelola::NonaktifkanDiriSendiri);
    }
    if t.aktif == aktif {
        return Err(GalatKelola::StatusSama(if aktif {
            "aktif"
        } else {
            "nonaktif"
        }));
    }
    if !aktif {
        jaga_admin_terakhir(&mut tx, &t, p.sekarang).await?;
    }
    sqlx::query("UPDATE admin_user SET aktif = $2, diubah_at = now() WHERE pengguna_id = $1")
        .bind(t.pengguna_id)
        .bind(aktif)
        .execute(&mut *tx)
        .await?;
    let sesi = cabut_sesi(&mut tx, t.pengguna_id, None).await?;
    let operasi = if aktif { "aktifkan" } else { "nonaktifkan" };
    catat_ubah_peran(
        &mut tx,
        pelaku.pengguna_id,
        json!({ "operasi": operasi, "target_pengguna_id": t.pengguna_id,
                "target": t.username, "sesi_dicabut": sesi }),
        alasan,
        p.jejak,
    )
    .await?;
    catat_konfigurasi(
        &mut tx,
        KonfigurasiBaru {
            pelaku: pelaku.pengguna_id,
            entitas: EntitasKonfigurasi::AdminUser,
            entitas_id: Some(t.pengguna_id),
            aksi: if aktif {
                AksiKonfigurasi::Aktifkan
            } else {
                AksiKonfigurasi::Nonaktifkan
            },
            nilai_lama: Some(json!({ "aktif": t.aktif })),
            nilai_baru: Some(json!({ "aktif": aktif })),
            alasan: alasan.clone(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Reset MFA `target_ref` (ADR-0011): the MFA row (active or pending), the recovery codes and
/// every session of the target are deleted in one transaction, and `reset_mfa` is audited with the
/// reason. Nothing is issued: the user logs in with the password alone and may enrol again from
/// their account settings.
///
/// The actor must be an active platform admin other than the target (`chk_audit_reset_beda` says
/// the same in the database). Removing your own MFA is `nonaktifkan_mfa`, a self-service call.
pub async fn reset_mfa(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    if t.pengguna_id == pelaku.pengguna_id {
        return Err(GalatKelola::PelakuSamaDenganTarget);
    }
    if !crate::admin::mfa::hapus_mfa_dalam(&mut tx, t.pengguna_id).await? {
        return Err(GalatKelola::MfaTidakAda(t.username));
    }
    let sesi = cabut_sesi(&mut tx, t.pengguna_id, None).await?;
    let baris = AksesBaru::berhasil(
        Pelaku::baru(pelaku.pengguna_id, Peran::PlatformAdmin),
        Aksi::ResetMfa,
    )
    .dengan_target_pengguna(t.pengguna_id)
    .dengan_filter(dengan_cara(
        json!({ "target": t.username, "sesi_dicabut": sesi }),
        p.jejak,
    ))
    .dengan_alasan(alasan.clone())
    .dengan_sumber_ip(p.jejak.sumber_ip.clone())
    .dengan_sesi(p.jejak.sesi_id.clone());
    Penulis::baru(&mut tx).catat_akses(baris).await?;
    tx.commit().await?;
    crate::admin::mfa::metrik::perubahan(crate::admin::mfa::PerubahanMfa::ResetMfa);
    Ok(())
}

/// Link `target_ref` to the SSO identity `subjek` at `issuer` (`pengguna tautkan-sso`).
///
/// The actor must be an active platform admin. One transaction: the insert into `admin_user_sso`
/// and the `tautkan_sso` audit row (target = the account, the reason as given, the subject
/// nowhere). An identity that already belongs to another account, or an account that already has a
/// link, is a clear error and changes nothing.
pub async fn tautkan_sso(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    issuer: &str,
    subjek: &str,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    if !crate::admin::sso::subjek_sah(subjek) {
        return Err(GalatKelola::SsoSubjekTidakValid);
    }
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    match crate::admin::sso::sisipkan_tautan(
        &mut tx,
        t.pengguna_id,
        issuer,
        subjek,
        pelaku.pengguna_id,
    )
    .await?
    {
        crate::admin::sso::HasilTautan::Berhasil => {}
        crate::admin::sso::HasilTautan::AkunSudahTertaut => {
            return Err(GalatKelola::SsoAkunSudahTertaut(t.username));
        }
        crate::admin::sso::HasilTautan::IdentitasDipakai => {
            return Err(GalatKelola::SsoIdentitasDipakai);
        }
    }
    let baris = AksesBaru::berhasil(
        Pelaku::baru(pelaku.pengguna_id, Peran::PlatformAdmin),
        Aksi::TautkanSso,
    )
    .dengan_target_pengguna(t.pengguna_id)
    .dengan_filter(dengan_cara(json!({ "target": t.username }), p.jejak))
    .dengan_alasan(alasan.clone())
    .dengan_sumber_ip(p.jejak.sumber_ip.clone())
    .dengan_sesi(p.jejak.sesi_id.clone());
    Penulis::baru(&mut tx).catat_akses(baris).await?;
    tx.commit().await?;
    Ok(())
}

/// Remove the SSO link of `target_ref` (`pengguna lepas-sso`), audited as `lepas_sso`. Every session
/// of the target ends in the same transaction (the count goes in the audit row): unlinking is the
/// answer to a compromised IdP identity, and a session opened through that identity must not outlive
/// the link. On the API an admin may not unlink their own account (that is `lepasSsoMandiri`, which
/// asks for the password).
pub async fn lepas_sso(
    pool: &PgPool,
    p: &Pemanggil<'_>,
    target_ref: Rujukan<'_>,
    alasan: &Alasan,
) -> Result<(), GalatKelola> {
    let mut tx = pool.begin().await?;
    let pelaku = pelaku_admin(&mut tx, p.oleh, p.sekarang).await?;
    let t = target(&mut tx, target_ref).await?;
    if p.jejak.batasi_diri_sendiri() && t.pengguna_id == pelaku.pengguna_id {
        return Err(GalatKelola::PelakuSamaDenganTarget);
    }
    if !crate::admin::sso::hapus_tautan(&mut tx, t.pengguna_id).await? {
        return Err(GalatKelola::SsoTidakAda(t.username));
    }
    let sesi = cabut_sesi(&mut tx, t.pengguna_id, None).await?;
    let baris = AksesBaru::berhasil(
        Pelaku::baru(pelaku.pengguna_id, Peran::PlatformAdmin),
        Aksi::LepasSso,
    )
    .dengan_target_pengguna(t.pengguna_id)
    .dengan_filter(dengan_cara(
        json!({ "target": t.username, "sesi_dicabut": sesi }),
        p.jejak,
    ))
    .dengan_alasan(alasan.clone())
    .dengan_sumber_ip(p.jejak.sumber_ip.clone())
    .dengan_sesi(p.jejak.sesi_id.clone());
    Penulis::baru(&mut tx).catat_akses(baris).await?;
    tx.commit().await?;
    Ok(())
}

/// Satu baris pengguna dengan MFA dan SSO, sebelum peran digabung.
type BarisLengkap = (
    Uuid,
    String,
    bool,
    Option<Uuid>,
    Option<String>,
    bool,
    DateTime<Utc>,
    Option<String>,
    Option<DateTime<Utc>>,
);

/// Satu peran yang berlaku: pengguna, peran, `berlaku_sampai`, `diberikan_at`.
type BarisPeran = (Uuid, String, Option<DateTime<Utc>>, DateTime<Utc>);

const SELECT_LENGKAP: &str = "SELECT u.pengguna_id, u.username, u.aktif, u.client_id, c.nama, \
            u.ganti_password_wajib, u.dibuat_at, m.status, s.ditautkan_at \
     FROM admin_user u \
     LEFT JOIN client c ON c.client_id = u.client_id \
     LEFT JOIN pengguna_mfa m ON m.pengguna_id = u.pengguna_id \
     LEFT JOIN admin_user_sso s ON s.pengguna_id = u.pengguna_id";

fn status_mfa(teks: Option<&str>) -> StatusMfa {
    match teks {
        Some("aktif") => StatusMfa::Aktif,
        Some(_) => StatusMfa::Tertunda,
        None => StatusMfa::TidakAda,
    }
}

/// Daftar pengguna dengan peran, MFA dan SSO, urut username. Tiga kueri tetap, berapa pun jumlah
/// pengguna (pengguna, lalu peran yang berlaku): tidak ada N+1.
pub async fn daftar(
    pool: &PgPool,
    sekarang: DateTime<Utc>,
) -> Result<Vec<PenggunaLengkap>, GalatKelola> {
    let mut conn = pool.acquire().await?;
    let baris: Vec<BarisLengkap> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_LENGKAP} ORDER BY u.username"
    )))
    .fetch_all(&mut *conn)
    .await?;
    let peran: Vec<BarisPeran> = sqlx::query_as(
        "SELECT pengguna_id, peran, berlaku_sampai, diberikan_at FROM admin_user_peran \
         WHERE dicabut_at IS NULL AND (berlaku_sampai IS NULL OR berlaku_sampai > $1) \
         ORDER BY pengguna_id, peran",
    )
    .bind(sekarang)
    .fetch_all(&mut *conn)
    .await?;
    Ok(gabung(baris, peran))
}

/// Satu pengguna lengkap, atau `None` bila id tidak ada.
pub async fn ambil_pengguna(
    pool: &PgPool,
    pengguna_id: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<Option<PenggunaLengkap>, GalatKelola> {
    let mut conn = pool.acquire().await?;
    let baris: Vec<BarisLengkap> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_LENGKAP} WHERE u.pengguna_id = $1"
    )))
    .bind(pengguna_id)
    .fetch_all(&mut *conn)
    .await?;
    let peran: Vec<BarisPeran> = sqlx::query_as(
        "SELECT pengguna_id, peran, berlaku_sampai, diberikan_at FROM admin_user_peran \
         WHERE pengguna_id = $2 AND dicabut_at IS NULL \
           AND (berlaku_sampai IS NULL OR berlaku_sampai > $1) \
         ORDER BY peran",
    )
    .bind(sekarang)
    .bind(pengguna_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(gabung(baris, peran).into_iter().next())
}

fn gabung(baris: Vec<BarisLengkap>, peran: Vec<BarisPeran>) -> Vec<PenggunaLengkap> {
    let mut per_pengguna: std::collections::HashMap<Uuid, Vec<PeranBerlaku>> =
        std::collections::HashMap::new();
    for (id, nama, berlaku_sampai, diberikan_at) in peran {
        if let Some(peran) = super::pengguna::peran_dari_teks(&nama) {
            per_pengguna.entry(id).or_default().push(PeranBerlaku {
                peran,
                berlaku_sampai,
                diberikan_at,
            });
        }
    }
    baris
        .into_iter()
        .map(
            |(
                pengguna_id,
                username,
                aktif,
                client_id,
                client_nama,
                ganti_password_wajib,
                dibuat_at,
                mfa,
                sso_ditautkan_at,
            )| PenggunaLengkap {
                pengguna_id,
                username,
                aktif,
                client_id,
                client_nama,
                peran: per_pengguna.remove(&pengguna_id).unwrap_or_default(),
                mfa: status_mfa(mfa.as_deref()),
                sso_ditautkan_at,
                ganti_password_wajib,
                dibuat_at,
            },
        )
        .collect()
}

/// Pengguna seed yang sudah ada dipakai ulang hanya bila masih aktif. Yang nonaktif ditolak, tidak
/// diaktifkan kembali: penonaktifan adalah keputusan eksplisit (beserta audit dan pencabutan sesi),
/// dan seed (hanya sah di `dev`/`ci`) tidak boleh membalikkannya diam-diam atau memakai pengguna
/// nonaktif sebagai pelaku audit. Pemulihannya lewat `pengguna aktifkan`. Transaksi seed dibatalkan
/// saat galat ini keluar, jadi penolakan tidak meninggalkan perubahan.
fn seed_harus_aktif(p: &BarisPengguna, username: &str) -> Result<Uuid, GalatKelola> {
    if p.aktif {
        Ok(p.pengguna_id)
    } else {
        Err(GalatKelola::SeedNonaktif(username.to_owned()))
    }
}

/// `seed pengguna` (AC-42): satu pengguna sintetis per peran plus platform admin yang juga auditor,
/// semuanya dengan password seed yang sama. Ditolak tanpa perubahan di luar `dev`/`ci`. Idempoten:
/// pengguna, client, dan peran yang sudah ada tidak dibuat ulang dan tidak menulis audit baru. Peran
/// yang diberikan ke pengguna seed yang sudah ada mencabut sesinya (AC-41), seperti [`beri_peran`].
/// Pengguna seed yang nonaktif membuat seed ditolak ([`GalatKelola::SeedNonaktif`]).
pub async fn seed_pengguna(
    pool: &PgPool,
    env: Environment,
    password: &str,
    sekarang: DateTime<Utc>,
) -> Result<HasilSeed, GalatKelola> {
    if !env.allows_seed() {
        return Err(GalatKelola::SeedDitolak);
    }
    let alasan = Alasan::baru(ALASAN_SEED)?;
    let password_hash = hash(password).await?;
    let mut hasil = HasilSeed::default();
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(KUNCI_BOOTSTRAP)
        .execute(&mut *tx)
        .await?;

    let admin = match cari(&mut tx, Rujukan::Username(SEED_PLATFORM_ADMIN)).await? {
        Some(p) => seed_harus_aktif(&p, SEED_PLATFORM_ADMIN)?,
        None => {
            hasil.pengguna_baru += 1;
            hasil.peran_baru += 1;
            buat_admin_pertama(
                &mut tx,
                SEED_PLATFORM_ADMIN,
                &password_hash,
                &alasan,
                "seed",
            )
            .await?
        }
    };

    let client = seed_client(&mut tx, admin, &alasan, &mut hasil).await?;

    let rencana: [(&str, Option<Uuid>, &[Peran]); 5] = [
        (SEED_PENYETUJU, None, &[Peran::PlatformAdmin]),
        (SEED_OPERATOR, None, &[Peran::Operator]),
        (SEED_AUDITOR, None, &[Peran::Auditor]),
        (SEED_CLIENT_OWNER, Some(client), &[Peran::ClientOwner]),
        (
            SEED_ADMIN_AUDITOR,
            None,
            &[Peran::PlatformAdmin, Peran::Auditor],
        ),
    ];
    for (username, client_id, daftar_peran) in rencana {
        let id = match cari(&mut tx, Rujukan::Username(username)).await? {
            Some(p) => seed_harus_aktif(&p, username)?,
            None => {
                let id =
                    sisipkan_pengguna(&mut tx, username, &password_hash, client_id, false).await?;
                catat_konfigurasi(
                    &mut tx,
                    KonfigurasiBaru {
                        pelaku: admin,
                        entitas: EntitasKonfigurasi::AdminUser,
                        entitas_id: Some(id),
                        aksi: AksiKonfigurasi::Buat,
                        nilai_lama: None,
                        nilai_baru: Some(nilai_pengguna(username, true, client_id)),
                        alasan: alasan.clone(),
                    },
                )
                .await?;
                hasil.pengguna_baru += 1;
                id
            }
        };
        let mut sekarang_dipegang = peran_berlaku(&mut tx, id, sekarang).await?;
        for peran in daftar_peran {
            if sekarang_dipegang.contains(peran) {
                continue;
            }
            simpan_peran(&mut tx, id, *peran, admin, None).await?;
            // AC-41: pemberian peran berlaku seketika, juga ke pengguna seed yang sudah punya sesi.
            let sesi = cabut_sesi(&mut tx, id, None).await?;
            let sebelum = sekarang_dipegang.clone();
            sekarang_dipegang.push(*peran);
            sekarang_dipegang.sort_by_key(|r| r.as_str());
            let baris_seed = BarisPengguna {
                pengguna_id: id,
                username: username.to_owned(),
                aktif: true,
                client_id,
            };
            tulis_audit_peran(
                &mut tx,
                admin,
                &baris_seed,
                *peran,
                "beri",
                &sebelum,
                &sekarang_dipegang,
                json!({ "operasi_seed": true, "sesi_dicabut": sesi }),
                &alasan,
                &Jejak::cli(),
            )
            .await?;
            hasil.peran_baru += 1;
        }
    }
    tx.commit().await?;
    Ok(hasil)
}

async fn seed_client(
    tx: &mut Transaction<'static, Postgres>,
    admin: Uuid,
    alasan: &Alasan,
    hasil: &mut HasilSeed,
) -> Result<Uuid, GalatKelola> {
    let ada: Option<Uuid> = sqlx::query_scalar("SELECT client_id FROM client WHERE nama = $1")
        .bind(SEED_CLIENT_NAMA)
        .fetch_optional(&mut **tx)
        .await?;
    if let Some(id) = ada {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
        .bind(id)
        .bind(SEED_CLIENT_NAMA)
        .execute(&mut **tx)
        .await?;
    catat_konfigurasi(
        tx,
        KonfigurasiBaru {
            pelaku: admin,
            entitas: EntitasKonfigurasi::Client,
            entitas_id: Some(id),
            aksi: AksiKonfigurasi::Buat,
            nilai_lama: None,
            nilai_baru: Some(json!({ "nama": SEED_CLIENT_NAMA })),
            alasan: alasan.clone(),
        },
    )
    .await?;
    hasil.client_baru += 1;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 9, 3, 0, 0).unwrap()
    }

    fn syarat(peran: Peran) -> SyaratPemberian {
        SyaratPemberian {
            peran,
            target_punya_client: false,
            berlaku_sampai: None,
        }
    }

    fn periksa(peran: Peran) -> Result<(), GalatKelola> {
        periksa_pemberian(&syarat(peran), Environment::Dev, t0())
    }

    #[test]
    fn grant_without_approver_is_accepted_for_every_role() {
        // ADR-0012: no approver and no ban on granting to oneself. The rule is pure and takes no actor or
        // target, so there is nothing left to refuse; the self-grant itself is covered against PostgreSQL.
        for peran in [Peran::PlatformAdmin, Peran::Auditor, Peran::Operator] {
            assert!(periksa(peran).is_ok(), "{peran}");
        }
    }

    #[test]
    fn client_owner_butuh_client() {
        assert!(matches!(
            periksa(Peran::ClientOwner),
            Err(GalatKelola::ClientOwnerTanpaClient)
        ));
        let s = SyaratPemberian {
            target_punya_client: true,
            ..syarat(Peran::ClientOwner)
        };
        assert!(periksa_pemberian(&s, Environment::Dev, t0()).is_ok());
    }

    #[test]
    fn auditor_di_poc_wajib_berlaku_sampai_di_masa_depan() {
        let poc = |b| {
            let x = SyaratPemberian {
                berlaku_sampai: b,
                ..syarat(Peran::Auditor)
            };
            periksa_pemberian(&x, Environment::Poc, t0())
        };
        assert!(matches!(poc(None), Err(GalatKelola::BerlakuSampaiWajib)));
        assert!(matches!(
            poc(Some(t0() - chrono::Duration::days(1))),
            Err(GalatKelola::BerlakuSampaiLewat)
        ));
        assert!(poc(Some(t0() + chrono::Duration::days(30))).is_ok());
    }

    #[tokio::test]
    async fn hash_tetap_terbungkus_zeroizing() {
        // Pembungkus baru boleh dilepas di titik bind ke SQL; fungsi `hash` harus menyerahkannya.
        let h: Zeroizing<String> = hash("kucingoranyeindah").await.unwrap();
        assert!(h.starts_with("$argon2"));
    }

    #[test]
    fn password_sementara_dua_puluh_karakter_base32_dan_lolos_kebijakan() {
        let a = password_sementara();
        let b = password_sementara();
        assert_eq!(a.chars().count(), PANJANG_PASSWORD_SEMENTARA);
        assert!(
            a.chars()
                .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c)),
            "alfabet base32"
        );
        assert!(KebijakanPassword::f0().periksa(&a).is_ok());
        assert_ne!(*a, *b, "dua panggilan menghasilkan nilai berbeda");
    }

    #[test]
    fn jejak_cli_dan_api_berbeda_dalam_larangan_diri_dan_sesi() {
        let cli = Jejak::cli();
        assert_eq!(
            (cli.sumber_ip.as_str(), cli.sesi_id.as_str()),
            (SUMBER_IP_CLI, SESI_CLI)
        );
        assert!(!cli.batasi_diri_sendiri());
        assert_eq!(cli.sesi_dipertahankan(), None);
        let sesi = Uuid::now_v7();
        let api = Jejak::api("203.0.113.9", sesi);
        assert!(api.batasi_diri_sendiri());
        assert_eq!(api.sesi_dipertahankan(), Some(sesi));
        let (diri, lain) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(dipertahankan(&api, diri, diri), Some(sesi));
        assert_eq!(
            dipertahankan(&api, lain, diri),
            None,
            "sesi target lain dicabut semua"
        );
    }

    #[test]
    fn username_mengikuti_check_tabel() {
        assert!(username_sah("operator-satu"));
        assert!(!username_sah("ab"));
        assert!(!username_sah("Operator"));
        assert!(!username_sah(&"a".repeat(101)));
    }

    #[test]
    fn username_hanya_alfabet_aman() {
        for sah in ["ops.admin-1", "a_b", "abc", "0.1-2_3", &"a".repeat(100)] {
            assert!(username_sah(sah), "{sah}");
        }
        for salah in [
            "ada spasi",
            "tab\there",
            "baris\nbaru",
            "kon\u{0007}trol",
            "k\u{0430}t", // Cyrillic a
            "zero\u{200b}width",
            "a@b.test",
            "tilde~",
            "garis/miring",
            "\u{ff41}bc", // fullwidth a
            "é-satu",
            "",
            &"a".repeat(101),
        ] {
            assert!(!username_sah(salah), "{salah:?}");
        }
    }

    #[test]
    fn platform_admin_tidak_boleh_berlaku_sampai() {
        let dengan = |peran, b| SyaratPemberian {
            berlaku_sampai: b,
            ..syarat(peran)
        };
        let besok = Some(t0() + chrono::Duration::days(1));
        assert!(matches!(
            periksa_pemberian(&dengan(Peran::PlatformAdmin, besok), Environment::Dev, t0()),
            Err(GalatKelola::BerlakuSampaiDilarang)
        ));
        // Whatever the date: a past one is refused for the same reason, not for being past.
        let kemarin = Some(t0() - chrono::Duration::days(1));
        assert!(matches!(
            periksa_pemberian(
                &dengan(Peran::PlatformAdmin, kemarin),
                Environment::Dev,
                t0()
            ),
            Err(GalatKelola::BerlakuSampaiDilarang)
        ));
        assert!(
            periksa_pemberian(&dengan(Peran::PlatformAdmin, None), Environment::Dev, t0()).is_ok()
        );
        for peran in [Peran::Operator, Peran::Auditor] {
            assert!(
                periksa_pemberian(&dengan(peran, besok), Environment::Dev, t0()).is_ok(),
                "{peran}"
            );
        }
    }
}
