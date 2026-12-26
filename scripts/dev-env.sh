#!/bin/sh
# Buat file env Compose lengkap berisi secret (ADR-0013). Templatenya deploy/compose/env/dev.env.example:
# baris non-rahasia disalin apa adanya, tiap kunci secret diganti nilai sungguhan.
#
#   sh scripts/dev-env.sh gen <out> [--arsip]                          nilai acak baru (volume baru saja)
#   sh scripts/dev-env.sh from-dir <secrets_dir> <out> [--arsip] [--arsip-kek-baru]
#                                                                      ubah direktori secret lama menjadi file env
#
# Jalur arsip log (BE-4) MATI secara bawaan: grup POOLROUTER_ARSIP_* tetap kosong di file env (templat mengosongkannya, dan
# kunci akses acak tanpa bucket akan membuat worker menolak start karena setelan setengah jadi). `--arsip` menyalakannya:
# bucket, endpoint (RustFS profil `objstore`), region dan ALLOW_HTTP diisi, begitu pula dua pasang kunci akses bucket (JOB
# untuk jalur arsip, RESTORE untuk jalur restore), kunci root RustFS dev (POOLROUTER_OBJSTORE_ROOT_*) dan KEK arsip. `from-dir --arsip` membawa KEK arsip dari berkasnya dan MENOLAK bila berkas itu hilang: KEK baru membuat arsip
# yang sudah ada tidak bisa dibuka lagi. `--arsip-kek-baru` (menyiratkan --arsip) mengizinkan KEK baru dengan sadar.
# `from-dir` tanpa `--arsip` menolak bila direktori memuat berkas arsip, supaya KEK-nya tidak hilang diam-diam.
#
# `from-dir` memakai nilai yang sama persis dengan isi direktori (setelah CR/LF di ujung dibuang, seperti
# pemuat konfigurasi backend), supaya password role di volume Postgres, KEK yang mengunci secret provider, dan
# kunci HMAC tetap berlaku. Kunci JWT (PEM) ditulis sebagai base64 satu baris. KEK mentah 32 byte ditulis ulang
# sebagai base64 dari byte yang sama; KEK hex atau base64 disalin. Nilai yang tidak bisa dibawa `--env-file`
# tanpa berubah (spasi, `$`, `#`, tanda kutip, backslash) ditolak dengan menyebut nama kunci dan berkasnya,
# tidak pernah nilainya.
#
# Admin pertama (POOLROUTER_BOOTSTRAP_ADMIN_*): `gen` memakai username `admin` dari templat dan membuat password acak (hex 48
# karakter, memenuhi kebijakan 15 karakter); `from-dir` mengosongkan pasangan itu. Pasangan itu tidak dihitung sebagai
# kunci secret di daftar SECRETS (tidak ada berkas lama untuknya).
#
# <out> dibuat dengan mode 0600 dan skrip menolak menimpa file yang sudah ada dan menolak path di dalam repositori.
# Kegagalan tulis atau sinyal (INT, TERM) menghapus file yang baru separuh jadi. Skrip tidak
# pernah mencetak nilai secret. Tanpa `from-dir`, jangan pakai `gen` di volume yang sudah berisi data: KEK dan
# password akun database baru tidak cocok dengan volume itu.
set -eu
LC_ALL=C
export LC_ALL

here=$(cd "$(dirname "$0")" && pwd -P)
template="$here/../deploy/compose/env/dev.env.example"

# kunci_env:nama_berkas_di_direktori_lama. Daftar ini mengikuti kunci secret di compose.yaml.
SECRETS="POSTGRES_PASSWORD:db_password
POOLROUTER_DB_PASSWORD:poolrouter_db_password
POOLROUTER_REDIS_PASSWORD:redis_password
POOLROUTER_RABBITMQ_PASSWORD:rabbitmq_password
POOLROUTER_KEK:poolrouter_kek
POOLROUTER_JWT_SIGNING_KEY:poolrouter_jwt_signing_key
POOLROUTER_NIK_HMAC_KEY:poolrouter_nik_hmac_key
POOLROUTER_IDEMPOTENCY_HMAC_KEY:poolrouter_idempotency_hmac_key
POOLROUTER_SEED_PASSWORD:poolrouter_seed_password"
# Hanya dengan --arsip: secret jalur arsip dan nilai non-rahasianya (RustFS dev, profil `objstore`). Dua pasang kunci bucket
# dan kunci root RustFS dev (yang membuat dua pengguna itu); satu KEK simetris.
ARSIP_SECRETS="POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID:poolrouter_arsip_job_access_key_id
POOLROUTER_ARSIP_JOB_SECRET_ACCESS_KEY:poolrouter_arsip_job_secret_access_key
POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID:poolrouter_arsip_restore_access_key_id
POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY:poolrouter_arsip_restore_secret_access_key
POOLROUTER_OBJSTORE_ROOT_ACCESS_KEY:poolrouter_objstore_root_access_key
POOLROUTER_OBJSTORE_ROOT_SECRET_KEY:poolrouter_objstore_root_secret_key
POOLROUTER_ARSIP_KEK:poolrouter_arsip_kek"
ARSIP_NILAI="POOLROUTER_ARSIP_BUCKET=poolrouter-arsip-dev
POOLROUTER_ARSIP_ENDPOINT=http://object-storage:9000
POOLROUTER_ARSIP_REGION=us-east-1
POOLROUTER_ARSIP_ALLOW_HTTP=true
POOLROUTER_ARSIP_IZINKAN_SATU_AKUN=ya"
# Kunci yang boleh tidak ada di direktori lama (dev saja): dibuat acak. Seed password sudah begitu sejak awal. Kunci akses
# bucket dev hanyalah pengguna RustFS yang dibuat ulang oleh objstore-init; membuatnya acak tidak mengunci apa pun. KEK arsip TIDAK ada di
# sini: ia mengunci arsip yang sudah ditulis, jadi hilangnya berkas ditolak (nilai_dari_dir), kecuali --arsip-kek-baru.
OPTIONAL_KEYS="POOLROUTER_SEED_PASSWORD POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID POOLROUTER_ARSIP_JOB_SECRET_ACCESS_KEY POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY POOLROUTER_OBJSTORE_ROOT_ACCESS_KEY POOLROUTER_OBJSTORE_ROOT_SECRET_KEY"

cr=$(printf '\r')
nl='
'

die() { echo "dev-env: $*" >&2; exit 1; }

usage() {
  echo "pemakaian: sh scripts/dev-env.sh gen <out> [--arsip] | from-dir <secrets_dir> <out> [--arsip] [--arsip-kek-baru]" >&2
  exit 2
}

# Buang CR dan LF di ujung, persis seperti pemuat konfigurasi backend.
trim_crlf() {
  v=$1
  while :; do
    case $v in
      *"$cr" | *"$nl") v=${v%?} ;;
      *) break ;;
    esac
  done
  printf '%s' "$v"
}

# Nilai harus selamat melewati `--env-file`: tanpa spasi, `$`, `#`, kutip, backslash, backtick.
# Argumen: nilai, lalu label untuk pesan (kunci dan berkas, bukan nilai).
cek_aman() {
  case $1 in
    '') die "$2: kosong" ;;
    *[[:space:]]* | *'$'* | *'#'* | *'"'* | *"'"* | *'\'* | *'`'*)
      die "$2: memuat karakter yang diubah --env-file (spasi, \$, #, kutip, backslash); pakai hex atau base64" ;;
  esac
}

random_hex() { openssl rand -hex "$1"; }

# Nilai baru acak untuk satu kunci.
nilai_gen() {
  case $1 in
    POOLROUTER_KEK | POOLROUTER_ARSIP_KEK) random_hex 32 ;;
    POOLROUTER_JWT_SIGNING_KEY) openssl genpkey -algorithm ed25519 | base64 | tr -d '\n' ;;
    *) random_hex 24 ;;
  esac
}

# KEK dari berkas lama: 64 hex dan base64 32 byte disalin; 32 byte mentah ditulis ulang sebagai base64.
kek_dari_berkas() {
  k=$(trim_crlf "$1")
  case $k in
    *[!0-9a-fA-F]*) ;;
    *) [ "${#k}" -eq 64 ] && { printf '%s' "$k"; return 0; } ;;
  esac
  [ "${#k}" -eq 32 ] && { printf '%s' "$k" | base64 | tr -d '\n'; return 0; }
  case $k in
    *[!A-Za-z0-9+/=]*) return 1 ;;
  esac
  [ "${#k}" -eq 44 ] && [ "${k%=}" != "$k" ] && { printf '%s' "$k"; return 0; }
  return 1
}

# Nilai dari direktori lama untuk satu kunci. Argumen: kunci, berkas.
nilai_dari_dir() {
  key=$1; f="$dir/$2"
  if [ ! -s "$f" ]; then
    if [ "$key" = POOLROUTER_ARSIP_KEK ]; then
      if [ "$arsip_kek_baru" = 1 ]; then nilai_gen "$key"; return 0; fi
      die "$key: berkas $2 tidak ada atau kosong di direktori secret. KEK baru membuat arsip yang sudah ditulis tidak bisa dibuka lagi; bila memang belum ada arsip yang perlu dibuka, ulangi dengan --arsip-kek-baru"
    fi
    case " $OPTIONAL_KEYS " in *" $key "*) nilai_gen "$key"; return 0 ;; esac
    die "$key: berkas $2 tidak ada atau kosong di direktori secret"
  fi
  isi=$(cat "$f")
  case $key in
    POOLROUTER_JWT_SIGNING_KEY)
      # PEM berbaris banyak: dibawa sebagai base64 satu baris. Backend menerima keduanya.
      case $isi in *"-----BEGIN "*) ;; *) die "$key: berkas $2 bukan PEM" ;; esac
      printf '%s' "$isi" | base64 | tr -d '\n' ;;
    POOLROUTER_KEK | POOLROUTER_ARSIP_KEK)
      kek_dari_berkas "$isi" || die "$key: berkas $2 bukan 64 hex, base64 32 byte, atau 32 byte mentah" ;;
    *)
      v=$(trim_crlf "$isi")
      cek_aman "$v" "$key (berkas $2)"
      printf '%s' "$v" ;;
  esac
}

# Cetak templat dengan nilai secret terisi. Ditulis ke stdout (diarahkan ke <out>).
emit() {
  terisi=0
  while IFS= read -r line || [ -n "$line" ]; do
    case $line in
      [A-Z]*=*)
        key=${line%%=*}
        # Admin pertama (ADR-0013): `gen` mengisi password acak (username `admin` disalin dari templat); `from-dir`
        # mengosongkan keduanya karena direktori secret lama tidak punya sumbernya dan nilai tidak boleh dikarang.
        case $key in
          POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD)
            if [ "$mode" = gen ]; then v=$(nilai_gen "$key"); cek_aman "$v" "$key"; printf '%s=%s\n' "$key" "$v"
            else printf '%s=\n' "$key"; fi
            continue ;;
          POOLROUTER_BOOTSTRAP_ADMIN_USERNAME)
            if [ "$mode" = gen ]; then printf '%s\n' "$line"; else printf '%s=\n' "$key"; fi
            continue ;;
        esac
        if [ "$arsip" = 1 ]; then
          nilai=$(printf '%s\n' "$ARSIP_NILAI" | sed -n "s/^$key=//p")
          if [ -n "$nilai" ]; then printf '%s=%s\n' "$key" "$nilai"; continue; fi
        fi
        berkas=$(printf '%s\n' "$ALL_SECRETS" | sed -n "s/^$key://p")
        if [ -n "$berkas" ]; then
          if [ "$mode" = gen ]; then v=$(nilai_gen "$key"); else v=$(nilai_dari_dir "$key" "$berkas"); fi
          cek_aman "$v" "$key"
          printf '%s=%s\n' "$key" "$v"
          terisi=$((terisi + 1))
          continue
        fi ;;
    esac
    printf '%s\n' "$line"
  done < "$template"
  total=$(printf '%s\n' "$ALL_SECRETS" | wc -l | tr -d ' ')
  [ "$terisi" -eq "$total" ] || die "templat memuat $terisi dari $total kunci secret; $template tidak sinkron dengan daftar di skrip"
}

mode=${1:-}
[ $# -ge 1 ] || usage
shift
arsip=0
arsip_kek_baru=0
# Opsi boleh di mana saja sesudah mode; sisanya posisional.
for arg in "$@"; do
  case $arg in
    --arsip) arsip=1 ;;
    --arsip-kek-baru) arsip=1; arsip_kek_baru=1 ;;
    -*) usage ;;
    *) set -- "$@" "$arg" ;;
  esac
  shift
done
case $mode in
  gen) [ $# -eq 1 ] || usage; [ "$arsip_kek_baru" = 0 ] || usage; out=$1; dir= ;;
  from-dir) [ $# -eq 2 ] || usage; dir=$1; out=$2
            [ -d "$dir" ] || die "direktori secret tidak ada: $dir"
            if [ "$arsip" = 0 ]; then
              for b in poolrouter_arsip_job_access_key_id poolrouter_arsip_job_secret_access_key poolrouter_arsip_restore_access_key_id poolrouter_arsip_restore_secret_access_key poolrouter_objstore_root_access_key poolrouter_objstore_root_secret_key poolrouter_arsip_kek; do
                [ ! -s "$dir/$b" ] || die "direktori secret memuat berkas arsip ($b): jalankan dengan --arsip supaya KEK arsip terbawa, atau pindahkan berkas arsip bila jalur itu memang tidak dipakai lagi"
              done
            fi ;;
  *) usage ;;
esac
ALL_SECRETS=$SECRETS
if [ "$arsip" = 1 ]; then ALL_SECRETS="$SECRETS$nl$ARSIP_SECRETS"; fi

[ -f "$template" ] || die "templat tidak ada: $template"
command -v openssl >/dev/null 2>&1 || die "openssl tidak ada di PATH"
out_dir=$(dirname "$out")
[ -d "$out_dir" ] || die "direktori tujuan tidak ada: $out_dir"
# Nilai secret tidak boleh ditulis ke dalam checkout repositori (terlacak git, terbaca semua pengguna checkout).
# Jalur dibandingkan secara fisik (symlink dan `/tmp` -> `/private/tmp` di macOS sudah terselesaikan).
repo=$(cd "$here/.." && pwd -P)
out_fisik=$(cd "$out_dir" && pwd -P)
case "$out_fisik/" in
  "$repo"/*) die "$out berada di dalam repositori ($repo): taruh file env di luar repositori" ;;
esac
# noclobber: gagal bila <out> sudah ada (termasuk symlink), tanpa celah antara cek dan tulis.
( set -C; umask 077; : > "$out" ) 2>/dev/null || die "$out sudah ada atau tidak bisa dibuat; skrip menolak menimpa"
chmod 600 "$out"
ok=0
# ok: 0 berjalan, 1 selesai, 2 sudah dibersihkan (trap sinyal lalu trap EXIT tidak mencetak dua kali).
hapus_sebagian() {
  [ "$ok" -eq 0 ] || return 0
  ok=2
  rm -f "$out"
  echo "dev-env: gagal atau terputus; $out dihapus" >&2
}
# dash menjalankan trap EXIT hanya pada keluar normal: sinyal ditangkap sendiri supaya file yang baru separuh
# tertulis tidak tertinggal. Kode keluar 128+sinyal.
trap hapus_sebagian EXIT
trap 'hapus_sebagian; exit 130' INT
trap 'hapus_sebagian; exit 143' TERM
# Tanpa `|| ...` di sini: dalam konteks `||` shell mematikan `set -e` di dalam emit, sehingga printf yang gagal
# (disk penuh) tidak menghentikan apa pun dan file terpotong dianggap berhasil. Kegagalan ditangani trap EXIT.
( umask 077; emit > "$out" )
ok=1
n=$(printf '%s\n' "$ALL_SECRETS" | wc -l | tr -d ' ')
echo "dev-env: $out ditulis ($n kunci secret, mode 0600, mode=$mode, jalur arsip $([ "$arsip" = 1 ] && echo menyala || echo mati))" >&2
