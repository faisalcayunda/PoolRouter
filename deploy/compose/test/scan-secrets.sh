#!/bin/sh
# Cari nilai secret dari file env di dalam log (ADR-0013): secret lewat environment container, jadi harness harus
# membuktikan nilainya tidak ikut tercetak. Dipakai dind.sh (log harness sendiri) dan workflow compose-portability
# (seluruh deploy/compose/test/logs sebelum diunggah). Satu skrip supaya satu pola kunci.
#
#   sh scan-secrets.sh <file-env> <berkas-atau-direktori>...
#
# Nilai diambil dari file env ke file pola sementara (mode 0600, bukan argv) dan dicari dengan `grep -F -f`.
# Yang dicetak hanya jumlahnya, tidak pernah nilainya. Exit 0 hanya bila nilai secret ada dan tidak ada yang cocok:
# file pola kosong (kunci tidak dikenali, file env salah) GAGAL, karena pemeriksaan tanpa pola selalu "bersih".
# POOLROUTER_ADMIN_LOGIN_PASSWORD bukan secret (nilainya kata pilihan seperti platform_admin): dilewati.
set -eu

envf=${1:?pemakaian: scan-secrets.sh <file-env> <berkas-atau-direktori>...}
shift
[ $# -gt 0 ] || { echo "scan-secrets: tidak ada log untuk dipindai" >&2; exit 1; }
[ -f "$envf" ] || { echo "scan-secrets: file env tidak ada" >&2; exit 1; }
for p in "$@"; do
  [ -e "$p" ] || { echo "scan-secrets: $p tidak ada" >&2; exit 1; }
done

pola=$(mktemp)
chmod 600 "$pola"
trap 'rm -f -- "$pola"' EXIT INT TERM
sed -n -E '/^POOLROUTER_ADMIN_LOGIN_PASSWORD=/d; s/^[A-Z0-9_]*(PASSWORD|_PASS|KEK|_KEY|SECRET)=(.{8,})$/\2/p' "$envf" > "$pola"
if [ ! -s "$pola" ]; then
  echo "scan-secrets: tidak ada nilai secret di file env: pemeriksaan tidak bermakna" >&2
  exit 1
fi
n=$(wc -l < "$pola" | tr -d ' ')
rc=0
grep -r -q -F -f "$pola" -- "$@" || rc=$?
case $rc in
  0) echo "SECRET_BOCOR: nilai secret dari file env ada di log yang dipindai" >&2; exit 1 ;;
  1) echo "secret_tidak_bocor: $n nilai diperiksa, 0 cocok" ;;
  *) echo "scan-secrets: grep gagal (rc=$rc)" >&2; exit 1 ;;
esac
