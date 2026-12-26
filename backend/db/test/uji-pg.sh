#!/bin/sh
# Uji integrasi Rust terhadap PostgreSQL sungguhan (SHAA-196). Dipanggil oleh `make uji-pg`.
#
# PostgreSQL jalan sebagai container sekali pakai berlabel arctiva.issue=<ARC_ISSUE>, skema dari
# migrasi, satu akun login pemilik database (bukan superuser). Port dipublikasikan ke 127.0.0.1 supaya container toolchain cargo
# (jaringan host) menjangkaunya. Uji berjalan sebagai akun itu, seperti di deployment. Password acak hanya hidup di
# container dan proses ini.
#
#   sh db/test/uji-pg.sh <target-make-yang-menjalankan-cargo>
set -eu

ENGINE=${CONTAINER_ENGINE:-podman}
ISSUE=$ARC_ISSUE
: "${ARC_ISSUE:?isi ARC_ISSUE, mis. ARC-123}"
# Gagal di awal dengan pesan jelas, bukan nanti saat `podman`/`docker` dipanggil.
command -v "$ENGINE" >/dev/null 2>&1 || { echo "uji-pg.sh: '$ENGINE' tidak ada di PATH; set CONTAINER_ENGINE=docker atau pasang engine-nya" >&2; exit 127; }
PORT=${UJI_PG_PORT:-$((20000 + $$ % 20000))}
MAKE_CMD=${1:?target make untuk cargo test belum diberikan}
IMAGE=${PG_IMAGE:-docker.io/library/postgres:17-alpine@sha256:266d3c257594e195b309ae9d1805e54c788f1d7b375f56bf6c367aac6c917e7b}
NAME="poolrouter-ujipg-$$"
here=$(cd "$(dirname "$0")" && pwd)
db_dir=$(cd "$here/.." && pwd)
mig_dir=$(cd "$db_dir/../migrations" && pwd)

RPORT=${UJI_PG_REDIS_PORT:-$((40000 + $$ % 20000))}
RIMAGE=${REDIS_IMAGE:-docker.io/library/redis:7-alpine@sha256:8da19c7399dca900c6822a1cf30f9d2285585e2c4b457ff4095b0f4500054d3f}
RNAME="poolrouter-ujipg-redis-$$"

bersihkan() {
  $ENGINE rm -f -v "$NAME" >/dev/null 2>&1 || true
  $ENGINE rm -f -v "$RNAME" >/dev/null 2>&1 || true
}
trap bersihkan EXIT INT TERM

# Redis for the login limiter (SHAA-196): throwaway, labelled, no persistence.
$ENGINE run -d --name "$RNAME" --label "arctiva.issue=$ISSUE" -p "127.0.0.1:$RPORT:6379" "$RIMAGE" \
  redis-server --save '' --appendonly no >/dev/null

SU_PW=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
$ENGINE run -d --name "$NAME" --label "arctiva.issue=$ISSUE" -p "127.0.0.1:$PORT:5432" \
  -e POSTGRES_PASSWORD="$SU_PW" -e POSTGRES_DB=postgres \
  --tmpfs /var/lib/postgresql/data:rw "$IMAGE" >/dev/null

i=0
until $ENGINE exec "$NAME" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { echo "postgres tidak siap" >&2; exit 1; }
  sleep 1
done
sleep 2
until $ENGINE exec "$NAME" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do sleep 1; done

i=0
until $ENGINE exec "$RNAME" redis-cli ping >/dev/null 2>&1; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { echo "redis tidak siap" >&2; exit 1; }
  sleep 1
done

psql_su() { $ENGINE exec -i "$NAME" psql -U postgres -h 127.0.0.1 --no-psqlrc -q -v ON_ERROR_STOP=1 "$@"; }

# One non-superuser account owns the database and is the only login the migrations and every test use, as in
# deployment (ADR-0001 section 7.2, amendment of 2026-11-19). The superuser exists only to create it.
APP_PW=$(od -An -N18 -tx1 /dev/urandom | tr -d ' \n')
psql_su -d postgres -c "CREATE ROLE poolrouter LOGIN PASSWORD '$APP_PW'" -c 'CREATE DATABASE poolrouter_test OWNER poolrouter'
psql_app() { $ENGINE exec -i -e PGPASSWORD="$APP_PW" "$NAME" psql -U poolrouter -h 127.0.0.1 --no-psqlrc -q -v ON_ERROR_STOP=1 "$@"; }
# Migrasi diterapkan berurutan sebagai akun itu. Berkas berbaris pertama `-- no-transaction`
# (CREATE INDEX CONCURRENTLY, ARC-199) diterapkan sendiri di luar `psql -1`; berkas lain dikumpulkan
# menjadi satu transaksi per rangkaian.
terapkan_tx() { db=$1; shift; { for m; do echo "-- $(basename "$m")"; cat "$m"; echo; done; } | psql_app -d "$db" -1; }
terapkan_migrasi() {
  set --
  for f in "$mig_dir"/*.sql; do
    if head -n 1 "$f" | grep -qx -- '-- no-transaction'; then
      [ $# -eq 0 ] || { terapkan_tx poolrouter_test "$@"; set --; }
      psql_app -d poolrouter_test < "$f"
    else
      set -- "$@" "$f"
    fi
  done
  [ $# -eq 0 ] || terapkan_tx poolrouter_test "$@"
}
terapkan_migrasi

# Every POOLROUTER_TEST_DATABASE_URL_* variable names a test lane, not a role: all of them are the one account now.
export POOLROUTER_TEST_DATABASE_URL="postgres://poolrouter:$APP_PW@127.0.0.1:$PORT/poolrouter_test"
for lane in API OWNER CONTROLLER WEBHOOK WORKER JOB_BALIKAN JOB_ARSIP RESTORE; do
  export "POOLROUTER_TEST_DATABASE_URL_$lane=$POOLROUTER_TEST_DATABASE_URL"
done
export POOLROUTER_TEST_REDIS="redis://127.0.0.1:$RPORT"
# Fixtures that need more than the account may do (session_replication_role, ALTER TABLE ... DISABLE TRIGGER on a table the
# account owns needs none of it) still use the superuser.
export POOLROUTER_TEST_DATABASE_URL_SU="postgres://postgres:$SU_PW@127.0.0.1:$PORT/poolrouter_test"
echo "uji-pg: PostgreSQL 127.0.0.1:$PORT sebagai poolrouter (satu akun, bukan superuser)"
$MAKE_CMD
echo "uji-pg: lulus"
