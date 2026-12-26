//! `backend-cli`: pengelolaan pengguna dan peran admin F0 lewat baris perintah (ADR-0003 rev 6
//! §3.6c, spec f0-admin-api AC-39–AC-42, ARC-55).
//!
//! Crate ini hanya mengurai argumen, membaca password, dan mencetak hasil. Aturan peran, audit, dan
//! pencabutan sesi ada di `poolrouter_core::admin::kelola_pengguna`, layanan yang sama yang akan
//! dipakai handler admin API pengguna/peran di F1.
//!
//! Password tidak pernah lewat argumen (AC-40): opsi `--password` tidak dikenal, dan nilai opsi yang
//! tidak dikenal tidak pernah dicetak balik di pesan galat.

pub mod migrasi;

use std::io::{self, BufRead, IsTerminal, Write};
use std::process::{Command, Stdio};

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use poolrouter_core::admin::kelola_pengguna::{
    self as kelola, GalatKelola, Jejak, Pemanggil, PemberianPeran, Rujukan,
};
use poolrouter_core::admin::seed_dukcapil::seed_dukcapil;
use poolrouter_core::audit::{Alasan, AlasanTidakValid, Peran};
use poolrouter_core::config::Environment;
use secrecy::{ExposeSecret, SecretString};
use sqlx::PgPool;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Teks bantuan. Nama perintah final ditetapkan di sini dan didokumentasikan di `backend/README.md`.
pub const BANTUAN: &str = "\
pemakaian: backend-cli <perintah> [opsi]

perintah:
  bootstrap --username <u> --alasan <teks>
      platform admin pertama; hanya saat tabel pengguna kosong
  pengguna buat --username <u> --oleh <admin> --alasan <teks> [--client <uuid>]
  pengguna reset-password --username <u> --oleh <admin> --alasan <teks>
      ganti kata sandi akun dengan yang dibaca dari TTY/stdin; akun wajib menggantinya lagi saat masuk
      berikutnya dan semua sesinya dihapus
  pengguna nonaktifkan --username <u> --oleh <admin> --alasan <teks>
  pengguna aktifkan --username <u> --oleh <admin> --alasan <teks>
  peran beri --username <u> --peran <peran> --oleh <admin> --alasan <teks>
             [--berlaku-sampai <YYYY-MM-DD|RFC 3339>]
  peran cabut --username <u> --peran <peran> --oleh <admin> --alasan <teks>
  pengguna tautkan-sso --username <u> --subjek <sub> --oleh <admin> --alasan <teks>
      tautkan akun ke satu identitas SSO (`sub` di issuer POOLROUTER_OIDC_ISSUER); satu identitas
      hanya untuk satu akun. `--subjek -` membaca subjek dari satu baris stdin (tidak muncul di daftar proses)
  pengguna lepas-sso --username <u> --oleh <admin> --alasan <teks>
      lepas tautan SSO dan cabut semua sesi akun itu
  mfa reset --username <target> --oleh <admin lain> --alasan <teks>
      hapus MFA, kode pemulihan, dan semua sesi target; target masuk dengan kata sandi lalu bisa
      mendaftar ulang dari pengaturan akun (tidak ada kode yang diterbitkan)
  daftar
  seed pengguna        hanya POOLROUTER_ENV dev/ci, password dari POOLROUTER_SEED_PASSWORD (atau _FILE)
  seed dukcapil        provider, pool, dan endpoint sintetis; hanya dev/ci, sesudah seed pengguna

peran: platform_admin, client_owner, operator, auditor
password dibaca dari TTY tanpa echo atau dari stdin; tidak pernah dari argumen.";

/// Satu perintah hasil urai argumen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Perintah {
    Bantuan,
    Bootstrap {
        username: String,
        alasan: Alasan,
    },
    PenggunaBuat {
        username: String,
        client: Option<Uuid>,
        oleh: String,
        alasan: Alasan,
    },
    PenggunaResetPassword {
        username: String,
        oleh: String,
        alasan: Alasan,
    },
    PenggunaUbahAktif {
        username: String,
        aktif: bool,
        oleh: String,
        alasan: Alasan,
    },
    PeranBeri {
        username: String,
        peran: Peran,
        oleh: String,
        alasan: Alasan,
        berlaku_sampai: Option<DateTime<Utc>>,
    },
    PeranCabut {
        username: String,
        peran: Peran,
        oleh: String,
        alasan: Alasan,
    },
    PenggunaTautkanSso {
        username: String,
        subjek: String,
        oleh: String,
        alasan: Alasan,
    },
    PenggunaLepasSso {
        username: String,
        oleh: String,
        alasan: Alasan,
    },
    MfaReset {
        username: String,
        oleh: String,
        alasan: Alasan,
    },
    /// Operasi baca: tanpa `--oleh` dan `--alasan` (keputusan Operator 10 November 2026, ARC-238).
    Daftar,
    SeedPengguna,
    SeedDukcapil,
}

/// Argumen yang tidak bisa diurai. Pesan memuat nama opsi saja, tidak pernah nilainya.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GalatArg {
    #[error("perintah tidak dikenal; lihat `backend-cli bantuan`")]
    PerintahTidakDikenal,
    #[error("opsi tidak dikenal: {0}")]
    OpsiTidakDikenal(String),
    #[error("opsi {0} butuh nilai")]
    NilaiHilang(String),
    #[error("nilai opsi {0} tidak boleh diawali `--`; tulis `{0}=nilai` bila memang disengaja")]
    NilaiBerawalanOpsi(String),
    #[error("opsi {0} diberikan lebih dari sekali")]
    OpsiGanda(String),
    #[error("opsi {0} wajib")]
    OpsiWajib(&'static str),
    #[error("argumen tidak dikenal (opsi ditulis `--nama nilai` atau `--nama=nilai`)")]
    ArgumenLepas,
    #[error("peran tidak dikenal; pilih platform_admin, client_owner, operator, atau auditor")]
    PeranTidakDikenal,
    #[error("--client harus UUID")]
    ClientTidakValid,
    #[error("--berlaku-sampai harus YYYY-MM-DD atau RFC 3339")]
    TanggalTidakValid,
    #[error("--alasan: {0}")]
    Alasan(AlasanTidakValid),
}

struct Opsi {
    pasangan: Vec<(String, String)>,
}

impl Opsi {
    /// Urai `--nama nilai` atau `--nama=nilai` dengan daftar nama yang diizinkan. Pada bentuk
    /// `--nama nilai`, nilai yang diawali `--` ditolak (hampir pasti nilai yang terlewat); bentuk
    /// `--nama=nilai` menuliskannya secara eksplisit. Opsi yang tidak dikenal dilaporkan tanpa
    /// nilainya (mis. `--password=...`).
    fn urai(args: &[String], dikenal: &[&str]) -> Result<Self, GalatArg> {
        let mut pasangan: Vec<(String, String)> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            let Some(sisa) = a.strip_prefix("--") else {
                return Err(GalatArg::ArgumenLepas);
            };
            let (nama, sebaris) = match sisa.split_once('=') {
                Some((nama, nilai)) => (nama, Some(nilai)),
                None => (sisa, None),
            };
            let opsi = format!("--{nama}");
            if !dikenal.contains(&nama) {
                return Err(GalatArg::OpsiTidakDikenal(opsi));
            }
            if pasangan.iter().any(|(n, _)| n == nama) {
                return Err(GalatArg::OpsiGanda(opsi));
            }
            let nilai = match sebaris {
                Some(nilai) => {
                    i += 1;
                    nilai
                }
                None => {
                    let nilai = args.get(i + 1).ok_or(GalatArg::NilaiHilang(opsi.clone()))?;
                    if nilai.starts_with("--") {
                        return Err(GalatArg::NilaiBerawalanOpsi(opsi));
                    }
                    i += 2;
                    nilai
                }
            };
            pasangan.push((nama.to_owned(), nilai.to_owned()));
        }
        Ok(Self { pasangan })
    }

    fn ambil(&self, nama: &str) -> Option<String> {
        self.pasangan
            .iter()
            .find(|(n, _)| n == nama)
            .map(|(_, v)| v.clone())
    }

    fn wajib(&self, nama: &'static str) -> Result<String, GalatArg> {
        self.ambil(nama)
            .filter(|v| !v.trim().is_empty())
            .ok_or(GalatArg::OpsiWajib(nama))
    }

    fn alasan(&self) -> Result<Alasan, GalatArg> {
        Alasan::baru(self.wajib("alasan")?).map_err(GalatArg::Alasan)
    }

    fn peran(&self) -> Result<Peran, GalatArg> {
        self.wajib("peran")?
            .parse::<Peran>()
            .map_err(|_| GalatArg::PeranTidakDikenal)
    }
}

/// `YYYY-MM-DD` dibaca sebagai akhir hari itu WIB (pukul 24.00 +07.00); selain itu RFC 3339.
pub fn urai_berlaku_sampai(teks: &str) -> Result<DateTime<Utc>, GalatArg> {
    if let Ok(t) = DateTime::parse_from_rfc3339(teks) {
        return Ok(t.with_timezone(&Utc));
    }
    let tanggal =
        NaiveDate::parse_from_str(teks, "%Y-%m-%d").map_err(|_| GalatArg::TanggalTidakValid)?;
    let wib = FixedOffset::east_opt(7 * 3600).ok_or(GalatArg::TanggalTidakValid)?;
    tanggal
        .succ_opt()
        .and_then(|besok| besok.and_hms_opt(0, 0, 0))
        .and_then(|t| t.and_local_timezone(wib).single())
        .map(|t| t.with_timezone(&Utc))
        .ok_or(GalatArg::TanggalTidakValid)
}

/// Urai argumen (tanpa nama program) menjadi satu [`Perintah`].
pub fn urai(args: &[String]) -> Result<Perintah, GalatArg> {
    let kata: Vec<&str> = args.iter().map(String::as_str).collect();
    match kata.as_slice() {
        [] | ["bantuan"] | ["--help"] | ["-h"] => Ok(Perintah::Bantuan),
        ["bootstrap", ..] => {
            let o = Opsi::urai(&args[1..], &["username", "alasan"])?;
            Ok(Perintah::Bootstrap {
                username: o.wajib("username")?,
                alasan: o.alasan()?,
            })
        }
        ["pengguna", "buat", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "oleh", "alasan", "client"])?;
            let client = match o.ambil("client") {
                Some(c) => Some(c.parse::<Uuid>().map_err(|_| GalatArg::ClientTidakValid)?),
                None => None,
            };
            Ok(Perintah::PenggunaBuat {
                username: o.wajib("username")?,
                client,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["pengguna", "reset-password", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "oleh", "alasan"])?;
            Ok(Perintah::PenggunaResetPassword {
                username: o.wajib("username")?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["pengguna", "tautkan-sso", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "subjek", "oleh", "alasan"])?;
            Ok(Perintah::PenggunaTautkanSso {
                username: o.wajib("username")?,
                subjek: o.wajib("subjek")?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["pengguna", "lepas-sso", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "oleh", "alasan"])?;
            Ok(Perintah::PenggunaLepasSso {
                username: o.wajib("username")?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["pengguna", aksi @ ("nonaktifkan" | "aktifkan"), ..] => {
            let o = Opsi::urai(&args[2..], &["username", "oleh", "alasan"])?;
            Ok(Perintah::PenggunaUbahAktif {
                username: o.wajib("username")?,
                aktif: *aksi == "aktifkan",
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["peran", "beri", ..] => {
            let o = Opsi::urai(
                &args[2..],
                &["username", "peran", "oleh", "alasan", "berlaku-sampai"],
            )?;
            let berlaku_sampai = match o.ambil("berlaku-sampai") {
                Some(t) => Some(urai_berlaku_sampai(&t)?),
                None => None,
            };
            Ok(Perintah::PeranBeri {
                username: o.wajib("username")?,
                peran: o.peran()?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
                berlaku_sampai,
            })
        }
        ["peran", "cabut", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "peran", "oleh", "alasan"])?;
            Ok(Perintah::PeranCabut {
                username: o.wajib("username")?,
                peran: o.peran()?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["mfa", "reset", ..] => {
            let o = Opsi::urai(&args[2..], &["username", "oleh", "alasan"])?;
            Ok(Perintah::MfaReset {
                username: o.wajib("username")?,
                oleh: o.wajib("oleh")?,
                alasan: o.alasan()?,
            })
        }
        ["daftar", ..] => {
            Opsi::urai(&args[1..], &[])?;
            Ok(Perintah::Daftar)
        }
        ["seed", "pengguna", ..] => {
            Opsi::urai(&args[2..], &[])?;
            Ok(Perintah::SeedPengguna)
        }
        ["seed", "dukcapil", ..] => {
            Opsi::urai(&args[2..], &[])?;
            Ok(Perintah::SeedDukcapil)
        }
        _ => Err(GalatArg::PerintahTidakDikenal),
    }
}

/// Sumber password untuk pengguna baru. Produksi memakai [`PasswordTerminal`]; uji memakai nilai
/// sintetis (seam T8).
pub trait PembacaPassword {
    fn baca_password_baru(&mut self) -> io::Result<Zeroizing<String>>;

    /// Satu baris dari stdin, tanpa akhiran baris: nilai `--subjek -`.
    fn baca_baris_subjek(&mut self) -> io::Result<String>;
}

/// Baca dari TTY tanpa echo (dengan konfirmasi) atau, bila stdin bukan TTY, satu baris dari stdin.
pub struct PasswordTerminal;

/// Mematikan echo terminal lewat `stty` (tanpa `unsafe`), dan menyalakannya lagi saat di-drop,
/// termasuk saat pembacaan gagal. Bergantung pada `stty` di image (coreutils; ARC-236): bila tidak
/// ada, `pasang` gagal tertutup dengan saran memakai stdin, jadi password tidak pernah tampil.
struct GemaMati;

impl GemaMati {
    fn pasang() -> io::Result<Self> {
        let status = stty()
            .arg("-echo")
            .stdin(Stdio::inherit())
            .status()
            .map_err(|_| {
                io::Error::other("stty tidak bisa dijalankan; kirim password lewat stdin")
            })?;
        if !status.success() {
            return Err(io::Error::other(
                "tidak bisa mematikan echo terminal; kirim password lewat stdin",
            ));
        }
        Ok(Self)
    }
}

impl Drop for GemaMati {
    fn drop(&mut self) {
        pulihkan_echo();
    }
}

/// Nyalakan lagi echo terminal. Dipanggil oleh `GemaMati::drop` dan oleh penangan SIGINT di
/// `main.rs`: SIGINT mematikan proses tanpa menjalankan `Drop`, jadi tanpa penangan itu Ctrl-C saat
/// prompt password meninggalkan terminal tanpa echo (ARC-238 butir 4). Aman dipanggil kapan pun:
/// tanpa TTY di stdin atau tanpa `stty`, tidak melakukan apa-apa.
pub fn pulihkan_echo() {
    if !io::stdin().is_terminal() {
        return;
    }
    let _ = stty().arg("echo").stdin(Stdio::inherit()).status();
}

fn stty() -> Command {
    tanpa_lingkungan("stty")
}

/// A child process without the parent's environment: secrets now arrive as plain environment
/// variables (ADR-0013), and a child that only toggles the terminal has no use for them. `PATH` goes
/// back in so the program lookup does not depend on a platform default.
fn tanpa_lingkungan(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd
}

fn baca_baris(stdin: &io::Stdin) -> io::Result<Zeroizing<String>> {
    let mut baris = Zeroizing::new(String::new());
    stdin.lock().read_line(&mut baris)?;
    let panjang = baris.trim_end_matches(['\n', '\r']).len();
    baris.truncate(panjang);
    Ok(baris)
}

fn baca_tanpa_echo(stdin: &io::Stdin, prompt: &str) -> io::Result<Zeroizing<String>> {
    let mut err = io::stderr();
    write!(err, "{prompt}: ")?;
    err.flush()?;
    let gema = GemaMati::pasang()?;
    let hasil = baca_baris(stdin);
    drop(gema);
    writeln!(err)?;
    hasil
}

impl PembacaPassword for PasswordTerminal {
    fn baca_password_baru(&mut self) -> io::Result<Zeroizing<String>> {
        let stdin = io::stdin();
        if !stdin.is_terminal() {
            return baca_baris(&stdin);
        }
        let pertama = baca_tanpa_echo(&stdin, "Password")?;
        let kedua = baca_tanpa_echo(&stdin, "Ulangi password")?;
        if *pertama != *kedua {
            return Err(io::Error::other("password tidak sama"));
        }
        Ok(pertama)
    }

    fn baca_baris_subjek(&mut self) -> io::Result<String> {
        // The subject is an identifier, not a secret: read as typed or piped, echo stays on.
        Ok(baca_baris(&io::stdin())?.to_string())
    }
}

/// `--subjek <sub>` as given, or one line from stdin when it is `-`.
fn subjek_dari_argumen(
    subjek: String,
    pembaca: &mut dyn PembacaPassword,
) -> Result<String, GalatCli> {
    if subjek != "-" {
        return Ok(subjek);
    }
    let baris = pembaca.baca_baris_subjek()?;
    let bersih = baris.trim_end_matches(['\n', '\r']);
    if bersih.is_empty() {
        return Err(GalatCli::SubjekKosong);
    }
    Ok(bersih.to_owned())
}

/// Lingkungan eksekusi entrypoint. `seed_password` berasal dari `POOLROUTER_SEED_PASSWORD` (atau `_FILE`)
/// lewat `core::config`.
pub struct Konteks {
    pub pool: PgPool,
    pub env: Environment,
    pub seed_password: Option<SecretString>,
    /// `POOLROUTER_OIDC_ISSUER`, `None` when SSO is off. Only `pengguna tautkan-sso` needs it.
    pub oidc_issuer: Option<String>,
    pub sekarang: DateTime<Utc>,
}

/// Kegagalan menjalankan perintah.
#[derive(Debug, thiserror::Error)]
pub enum GalatCli {
    #[error("{0}")]
    Arg(#[from] GalatArg),
    #[error("{0}")]
    Kelola(#[from] GalatKelola),
    #[error(
        "POOLROUTER_SEED_PASSWORD (atau POOLROUTER_SEED_PASSWORD_FILE) wajib untuk seed pengguna"
    )]
    SeedPasswordHilang,
    #[error("POOLROUTER_OIDC_ISSUER wajib untuk tautkan-sso (nama issuer yang ditulis di tautan)")]
    IssuerHilang,
    #[error("--subjek - membaca satu baris dari stdin, tetapi barisnya kosong")]
    SubjekKosong,
    #[error("membaca password atau menulis keluaran: {0}")]
    Io(#[from] io::Error),
}

impl GalatCli {
    /// 2 untuk kesalahan pemakaian, 1 untuk penolakan atau kegagalan lain.
    pub fn kode_keluar(&self) -> u8 {
        match self {
            Self::Arg(_) => 2,
            _ => 1,
        }
    }
}

/// Pelaku `--oleh` dengan jejak CLI (penanda tetap di `audit_akses`) dan jam konteks.
fn pemanggil<'a>(oleh: &'a str, jejak: &'a Jejak, k: &Konteks) -> Pemanggil<'a> {
    Pemanggil {
        oleh: Rujukan::Username(oleh),
        jejak,
        sekarang: k.sekarang,
    }
}

/// Jalankan satu perintah. Semua efek samping lewat parameter: koneksi, pembaca password, keluaran.
pub async fn jalankan(
    perintah: Perintah,
    k: &Konteks,
    pembaca: &mut dyn PembacaPassword,
    out: &mut dyn Write,
) -> Result<(), GalatCli> {
    let jejak = Jejak::cli();
    match perintah {
        Perintah::Bantuan => writeln!(out, "{BANTUAN}")?,
        Perintah::Bootstrap { username, alasan } => {
            let password = pembaca.baca_password_baru()?;
            let id = kelola::bootstrap(&k.pool, &username, &password, &alasan).await?;
            writeln!(out, "platform admin pertama dibuat: {username} ({id})")?;
        }
        Perintah::PenggunaBuat {
            username,
            client,
            oleh,
            alasan,
        } => {
            let password = pembaca.baca_password_baru()?;
            // The admin typed this password and knows it (as before); no forced change.
            let id = kelola::buat_pengguna(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                &username,
                client,
                &password,
                false,
                &[],
                &alasan,
                k.env,
            )
            .await?;
            writeln!(out, "pengguna dibuat: {username} ({id})")?;
        }
        Perintah::PenggunaResetPassword {
            username,
            oleh,
            alasan,
        } => {
            let password = pembaca.baca_password_baru()?;
            kelola::reset_password(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                &password,
                &alasan,
            )
            .await?;
            writeln!(
                out,
                "kata sandi {username} diganti; ia wajib menggantinya saat masuk dan semua sesinya dicabut"
            )?;
        }
        Perintah::PenggunaUbahAktif {
            username,
            aktif,
            oleh,
            alasan,
        } => {
            kelola::ubah_aktif(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                aktif,
                &alasan,
            )
            .await?;
            let status = if aktif { "diaktifkan" } else { "dinonaktifkan" };
            writeln!(out, "pengguna {username} {status}; semua sesinya dicabut")?;
        }
        Perintah::PeranBeri {
            username,
            peran,
            oleh,
            alasan,
            berlaku_sampai,
        } => {
            let p = PemberianPeran {
                target: Rujukan::Username(&username),
                peran,
                berlaku_sampai,
            };
            kelola::beri_peran(&k.pool, &pemanggil(&oleh, &jejak, k), &p, &alasan, k.env).await?;
            writeln!(
                out,
                "peran {peran} diberikan ke {username}; semua sesinya dicabut"
            )?;
        }
        Perintah::PeranCabut {
            username,
            peran,
            oleh,
            alasan,
        } => {
            kelola::cabut_peran(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                peran,
                &alasan,
            )
            .await?;
            writeln!(
                out,
                "peran {peran} dicabut dari {username}; semua sesinya dicabut"
            )?;
        }
        Perintah::PenggunaTautkanSso {
            username,
            subjek,
            oleh,
            alasan,
        } => {
            let issuer = k.oidc_issuer.as_deref().ok_or(GalatCli::IssuerHilang)?;
            let subjek = subjek_dari_argumen(subjek, pembaca)?;
            kelola::tautkan_sso(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                issuer,
                &subjek,
                &alasan,
            )
            .await?;
            writeln!(out, "SSO ditautkan: {username}")?;
        }
        Perintah::PenggunaLepasSso {
            username,
            oleh,
            alasan,
        } => {
            kelola::lepas_sso(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                &alasan,
            )
            .await?;
            writeln!(out, "tautan SSO {username} dilepas; semua sesinya dicabut")?;
        }
        Perintah::MfaReset {
            username,
            oleh,
            alasan,
        } => {
            kelola::reset_mfa(
                &k.pool,
                &pemanggil(&oleh, &jejak, k),
                Rujukan::Username(&username),
                &alasan,
            )
            .await?;
            writeln!(
                out,
                "MFA {username} direset; kode pemulihan dan semua sesinya dihapus"
            )?;
        }
        Perintah::Daftar => {
            writeln!(out, "username\taktif\tperan\tclient_id")?;
            for p in kelola::daftar(&k.pool, k.sekarang).await? {
                let peran: Vec<&str> = p.peran.iter().map(|r| r.peran.as_str()).collect();
                let client = p.client_id.map(|c| c.to_string()).unwrap_or_default();
                writeln!(
                    out,
                    "{}\t{}\t{}\t{}",
                    p.username,
                    if p.aktif { "ya" } else { "tidak" },
                    peran.join(","),
                    client
                )?;
            }
        }
        Perintah::SeedPengguna => {
            // Guard lingkungan lebih dulu, supaya penolakan tidak bergantung pada ada-tidaknya
            // berkas password (AC-42: di luar dev/ci keluar non-nol tanpa perubahan).
            if !k.env.allows_seed() {
                return Err(GalatKelola::SeedDitolak.into());
            }
            let password = k
                .seed_password
                .as_ref()
                .ok_or(GalatCli::SeedPasswordHilang)?;
            let h =
                kelola::seed_pengguna(&k.pool, k.env, password.expose_secret(), k.sekarang).await?;
            writeln!(
                out,
                "seed pengguna: {} pengguna baru, {} peran baru, {} client baru",
                h.pengguna_baru, h.peran_baru, h.client_baru
            )?;
        }
        Perintah::SeedDukcapil => {
            let h = seed_dukcapil(&k.pool, k.env).await?;
            writeln!(
                out,
                "seed dukcapil: {} provider baru, {} upstream pool baru, {} downstream pool baru, {} endpoint baru",
                h.provider_baru, h.upstream_baru, h.downstream_baru, h.endpoint_baru
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn a(teks: &[&str]) -> Vec<String> {
        teks.iter().map(|s| (*s).to_owned()).collect()
    }

    const ALASAN: &str = "SPTJM-001 penugasan auditor PoC";

    #[test]
    fn opsi_password_tidak_dikenal() {
        let e = urai(&a(&[
            "pengguna",
            "buat",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
            "--password",
            "qz",
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--password".into()));
        let e = urai(&a(&["bootstrap", "--password", "x", "--username", "admin"])).unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--password".into()));
    }

    #[test]
    fn mfa_reset_diurai_dan_butuh_oleh_dan_alasan() {
        let p = urai(&a(&[
            "mfa",
            "reset",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap();
        assert!(
            matches!(p, Perintah::MfaReset { ref username, ref oleh, .. } if username == "budi" && oleh == "admin")
        );
        let e = urai(&a(&[
            "mfa",
            "reset",
            "--username",
            "budi",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiWajib("oleh"));
        let e = urai(&a(&[
            "mfa",
            "reset",
            "--username",
            "budi",
            "--oleh",
            "admin",
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiWajib("alasan"));
        assert!(BANTUAN.contains("mfa reset"));
        // The enrolment-code command is gone (ADR-0011).
        assert!(!BANTUAN.contains("kode-daftar"));
        let e = urai(&a(&[
            "mfa",
            "kode-daftar",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::PerintahTidakDikenal);
    }

    struct PembacaUji {
        baris: io::Result<String>,
        dibaca: usize,
    }

    impl PembacaUji {
        fn dengan(baris: &str) -> Self {
            Self {
                baris: Ok(baris.to_owned()),
                dibaca: 0,
            }
        }
    }

    impl PembacaPassword for PembacaUji {
        fn baca_password_baru(&mut self) -> io::Result<Zeroizing<String>> {
            Err(io::Error::other("tidak dipakai di sini"))
        }
        fn baca_baris_subjek(&mut self) -> io::Result<String> {
            self.dibaca += 1;
            match &self.baris {
                Ok(s) => Ok(s.clone()),
                Err(e) => Err(io::Error::new(e.kind(), "gagal baca")),
            }
        }
    }

    /// `--subjek <sub>` keeps working without touching stdin; `--subjek -` reads one line from it, so the subject need not
    /// sit in the process arguments (visible in `ps`) or the shell history.
    #[test]
    fn subjek_dari_argumen_tetap_dan_dari_stdin_bila_tanda_hubung() {
        let mut p = PembacaUji::dengan("tidak-dibaca");
        assert_eq!(
            subjek_dari_argumen("sub-123".to_owned(), &mut p).unwrap(),
            "sub-123"
        );
        assert_eq!(p.dibaca, 0, "stdin tidak disentuh");

        let mut p = PembacaUji::dengan("sub-dari-stdin-456\r\n");
        assert_eq!(
            subjek_dari_argumen("-".to_owned(), &mut p).unwrap(),
            "sub-dari-stdin-456"
        );
        assert_eq!(p.dibaca, 1);

        // an empty line, or only a line ending, is not a subject
        for kosong in ["", "\n", "\r\n"] {
            let mut p = PembacaUji::dengan(kosong);
            assert!(matches!(
                subjek_dari_argumen("-".to_owned(), &mut p),
                Err(GalatCli::SubjekKosong)
            ));
        }
        // a read error is an error, not an empty subject
        let mut p = PembacaUji {
            baris: Err(io::Error::other("putus")),
            dibaca: 0,
        };
        assert!(matches!(
            subjek_dari_argumen("-".to_owned(), &mut p),
            Err(GalatCli::Io(_))
        ));
    }

    #[test]
    fn tautkan_sso_menerima_tanda_hubung_sebagai_subjek_dan_bantuan_menyebutnya() {
        let p = urai(&a(&[
            "pengguna",
            "tautkan-sso",
            "--username",
            "budi",
            "--subjek",
            "-",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap();
        assert!(matches!(p, Perintah::PenggunaTautkanSso { ref subjek, .. } if subjek == "-"));
        assert!(BANTUAN.contains("--subjek -"));
    }

    #[test]
    fn tautkan_dan_lepas_sso_diurai_dan_butuh_semua_opsi() {
        let p = urai(&a(&[
            "pengguna",
            "tautkan-sso",
            "--username",
            "budi",
            "--subjek",
            "sub-123",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap();
        assert!(
            matches!(p, Perintah::PenggunaTautkanSso { ref username, ref subjek, ref oleh, .. }
                if username == "budi" && subjek == "sub-123" && oleh == "admin")
        );
        let p = urai(&a(&[
            "pengguna",
            "lepas-sso",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap();
        assert!(matches!(p, Perintah::PenggunaLepasSso { ref username, .. } if username == "budi"));
        for hilang in ["username", "subjek", "oleh", "alasan"] {
            let mut argumen: Vec<String> = vec!["pengguna".into(), "tautkan-sso".into()];
            for (nama, nilai) in [
                ("username", "budi"),
                ("subjek", "sub-123"),
                ("oleh", "admin"),
                ("alasan", ALASAN),
            ] {
                if nama != hilang {
                    argumen.extend([format!("--{nama}"), nilai.to_owned()]);
                }
            }
            let e = urai(&argumen).unwrap_err();
            assert!(
                matches!(e, GalatArg::OpsiWajib(nama) if nama == hilang),
                "{hilang}: {e:?}"
            );
        }
        // `lepas-sso` takes no subject: the account has one link.
        let e = urai(&a(&[
            "pengguna",
            "lepas-sso",
            "--username",
            "budi",
            "--subjek",
            "x",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--subjek".into()));
        assert!(BANTUAN.contains("tautkan-sso") && BANTUAN.contains("lepas-sso"));
    }

    #[test]
    fn reset_password_diurai_butuh_oleh_dan_alasan_dan_tanpa_opsi_password() {
        let p = urai(&a(&[
            "pengguna",
            "reset-password",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
        ]))
        .unwrap();
        assert!(
            matches!(p, Perintah::PenggunaResetPassword { ref username, ref oleh, .. }
                if username == "budi" && oleh == "admin")
        );
        let e = urai(&a(&[
            "pengguna",
            "reset-password",
            "--username",
            "budi",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiWajib("oleh"));
        // The password never travels as an argument.
        let e = urai(&a(&[
            "pengguna",
            "reset-password",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
            "--password",
            "qz",
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--password".into()));
        assert!(BANTUAN.contains("reset-password"));
    }

    #[test]
    fn nilai_opsi_tak_dikenal_tidak_dicetak_balik() {
        let e = urai(&a(&["bootstrap", "--password=qz"])).unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--password".into()));
        assert!(!e.to_string().contains("qz"));
    }

    #[test]
    fn oleh_dan_alasan_wajib() {
        let e = urai(&a(&[
            "pengguna",
            "nonaktifkan",
            "--username",
            "budi",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiWajib("oleh"));
        let e = urai(&a(&[
            "peran",
            "cabut",
            "--username",
            "budi",
            "--peran",
            "auditor",
            "--oleh",
            "admin",
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiWajib("alasan"));
        let e = urai(&a(&[
            "pengguna",
            "aktifkan",
            "--username",
            "budi",
            "--oleh",
            "admin",
            "--alasan",
            "pendek",
        ]))
        .unwrap_err();
        assert!(matches!(e, GalatArg::Alasan(_)));
    }

    #[test]
    fn peran_beri_lengkap() {
        let p = urai(&a(&[
            "peran",
            "beri",
            "--username",
            "siti",
            "--peran",
            "auditor",
            "--oleh",
            "admin",
            "--alasan",
            ALASAN,
            "--berlaku-sampai",
            "2026-12-31",
        ]))
        .unwrap();
        let Perintah::PeranBeri {
            peran,
            berlaku_sampai,
            ..
        } = p
        else {
            panic!("hasil urai bukan PeranBeri");
        };
        assert_eq!(peran, Peran::Auditor);
        // Akhir 31 Desember WIB = 31 Desember 17.00 UTC.
        assert_eq!(
            berlaku_sampai,
            Some(Utc.with_ymd_and_hms(2026, 12, 31, 17, 0, 0).unwrap())
        );
    }

    #[test]
    fn approver_option_is_rejected_as_unknown() {
        // ADR-0012: there is no approver, so the old option is rejected as an unknown option.
        let e = urai(&a(&[
            "peran",
            "beri",
            "--username",
            "siti",
            "--peran",
            "auditor",
            "--oleh",
            "admin",
            "--disetujui-oleh",
            "admin2",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::OpsiTidakDikenal("--disetujui-oleh".into()));
        assert!(!BANTUAN.contains("--disetujui-oleh"));
    }

    #[test]
    fn peran_dan_perintah_tak_dikenal_ditolak() {
        let e = urai(&a(&[
            "peran",
            "beri",
            "--username",
            "x",
            "--peran",
            "dewa",
            "--oleh",
            "a",
            "--alasan",
            ALASAN,
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::PeranTidakDikenal);
        assert_eq!(
            urai(&a(&["hapus"])).unwrap_err(),
            GalatArg::PerintahTidakDikenal
        );
        assert_eq!(
            urai(&a(&["daftar", "--semua", "x"])).unwrap_err(),
            GalatArg::OpsiTidakDikenal("--semua".into())
        );
        assert_eq!(
            urai(&a(&["seed", "pengguna"])).unwrap(),
            Perintah::SeedPengguna
        );
        assert_eq!(
            urai(&a(&["seed", "dukcapil"])).unwrap(),
            Perintah::SeedDukcapil
        );
        assert_eq!(
            urai(&a(&["seed", "dukcapil", "--password", "x"])).unwrap_err(),
            GalatArg::OpsiTidakDikenal("--password".into())
        );
        assert_eq!(urai(&a(&[])).unwrap(), Perintah::Bantuan);
    }

    #[test]
    fn daftar_tanpa_oleh_dan_alasan() {
        // Operasi baca (keputusan Operator 10 November 2026, ARC-238): tidak memakai pelaku maupun
        // alasan, jadi kedua opsi itu tidak dikenal alih-alih diterima lalu diabaikan.
        assert_eq!(urai(&a(&["daftar"])).unwrap(), Perintah::Daftar);
        for opsi in ["--oleh", "--alasan"] {
            assert_eq!(
                urai(&a(&["daftar", opsi, "admin"])).unwrap_err(),
                GalatArg::OpsiTidakDikenal(opsi.into())
            );
        }
    }

    #[test]
    fn nilai_berawalan_dua_strip_ditolak_kecuali_bentuk_sama_dengan() {
        // Nilai yang tampak seperti opsi lain hampir pasti salah ketik (nilai terlewat), bukan
        // nilai yang disengaja.
        let e = urai(&a(&["bootstrap", "--username", "--alasan", ALASAN])).unwrap_err();
        assert_eq!(e, GalatArg::NilaiBerawalanOpsi("--username".into()));
        let e = urai(&a(&[
            "bootstrap",
            "--username",
            "admin",
            "--alasan",
            "--oleh",
        ]))
        .unwrap_err();
        assert_eq!(e, GalatArg::NilaiBerawalanOpsi("--alasan".into()));
        // Pesan galat tidak mencetak nilainya.
        assert!(!e.to_string().contains("--oleh"));

        // Bentuk `--opsi=nilai` menulis nilai berawalan `--` secara eksplisit.
        let p = urai(&a(&[
            "bootstrap",
            "--username=admin",
            "--alasan=--teks-alasan-sah",
        ]))
        .unwrap();
        let Perintah::Bootstrap { username, alasan } = p else {
            panic!("hasil urai bukan Bootstrap");
        };
        assert_eq!(username, "admin");
        assert_eq!(alasan.as_str(), "--teks-alasan-sah");
    }

    #[test]
    fn bentuk_sama_dengan_didukung_dan_nilai_boleh_memuat_sama_dengan() {
        let p = urai(&a(&[
            "bootstrap",
            "--username=admin",
            "--alasan",
            "a=b penugasan sah",
        ]))
        .unwrap();
        let Perintah::Bootstrap { username, alasan } = p else {
            panic!("hasil urai bukan Bootstrap");
        };
        assert_eq!(username, "admin");
        assert_eq!(alasan.as_str(), "a=b penugasan sah");
        // Duplikat lintas bentuk tetap ditolak.
        let e = urai(&a(&["bootstrap", "--username=a", "--username", "b"])).unwrap_err();
        assert_eq!(e, GalatArg::OpsiGanda("--username".into()));
        // Nilai tunggal `-x` (satu strip) tetap nilai biasa.
        let p = urai(&a(&["bootstrap", "--username", "-x1", "--alasan", ALASAN])).unwrap();
        assert!(matches!(p, Perintah::Bootstrap { ref username, .. } if username == "-x1"));
    }

    #[test]
    fn opsi_ganda_dan_nilai_hilang() {
        let e = urai(&a(&["bootstrap", "--username", "a", "--username", "b"])).unwrap_err();
        assert_eq!(e, GalatArg::OpsiGanda("--username".into()));
        let e = urai(&a(&["bootstrap", "--username"])).unwrap_err();
        assert_eq!(e, GalatArg::NilaiHilang("--username".into()));
    }

    #[test]
    fn berlaku_sampai_rfc3339() {
        assert_eq!(
            urai_berlaku_sampai("2026-12-01T10:00:00+07:00").unwrap(),
            Utc.with_ymd_and_hms(2026, 12, 1, 3, 0, 0).unwrap()
        );
        assert!(urai_berlaku_sampai("31-12-2026").is_err());
    }

    #[test]
    fn bantuan_tidak_menawarkan_opsi_password() {
        assert!(!BANTUAN.contains("--password"));
    }

    #[test]
    fn proses_anak_stty_tidak_mewarisi_lingkungan_selain_path() {
        // `cargo test` mengisi CARGO_PKG_NAME di proses uji ini; anak tidak boleh melihatnya.
        assert!(
            std::env::var_os("CARGO_PKG_NAME").is_some(),
            "prasyarat uji"
        );
        let out = tanpa_lingkungan("env")
            .output()
            .expect("env bisa dijalankan");
        let teks = String::from_utf8(out.stdout).expect("keluaran env berupa UTF-8");
        assert!(teks.lines().any(|l| l.starts_with("PATH=")), "{teks}");
        assert!(
            !teks.contains("CARGO_PKG_NAME"),
            "lingkungan induk bocor ke anak"
        );
    }
}
