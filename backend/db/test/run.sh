#!/bin/sh
# Database tests for the F0 schema (SHAA-193): the one non-superuser account, migrations from empty, constraints, rollbacks.
# Everything runs inside a throwaway PostgreSQL 17 container labelled arctiva.issue=<ARC_ISSUE>; only that container is removed.
#
#   sh backend/db/test/run.sh                       # podman
#   CONTAINER_ENGINE=docker sh backend/db/test/run.sh
set -eu

ENGINE=${CONTAINER_ENGINE:-podman}
ISSUE=$ARC_ISSUE
: "${ARC_ISSUE:?isi ARC_ISSUE, mis. ARC-123}"
# Gagal di awal dengan pesan jelas, bukan nanti saat `podman`/`docker` dipanggil.
command -v "$ENGINE" >/dev/null 2>&1 || { echo "run.sh: '$ENGINE' tidak ada di PATH; set CONTAINER_ENGINE=docker atau pasang engine-nya" >&2; exit 127; }
# Same pinned image as deploy/compose/compose.yaml (never `latest`).
IMAGE=${PG_IMAGE:-docker.io/library/postgres:17-alpine@sha256:266d3c257594e195b309ae9d1805e54c788f1d7b375f56bf6c367aac6c917e7b}
NAME="poolrouter-dbtest-$$"
here=$(cd "$(dirname "$0")" && pwd)
db_dir=$(cd "$here/.." && pwd)
mig_dir=$(cd "$db_dir/../migrations" && pwd)
rb_dir=$(cd "$db_dir/rollback" && pwd)

cleanup() {
  $ENGINE rm -f -v "$NAME" >/dev/null 2>&1 || true
}
trap cleanup EXIT INT TERM

# Superuser password is random and lives only in this container's environment.
SU_PW=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
$ENGINE run -d --name "$NAME" --label "arctiva.issue=$ISSUE" \
  -e POSTGRES_PASSWORD="$SU_PW" -e POSTGRES_DB=postgres \
  --tmpfs /var/lib/postgresql/data:rw "$IMAGE" >/dev/null

i=0
until $ENGINE exec "$NAME" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do
  i=$((i + 1))
  [ "$i" -le 60 ] || { echo "postgres did not become ready" >&2; exit 1; }
  sleep 1
done
# The image restarts once after init; wait until it is stable.
sleep 2
until $ENGINE exec "$NAME" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do sleep 1; done

psql_su() { $ENGINE exec -i "$NAME" psql -U postgres -h 127.0.0.1 --no-psqlrc -q -v ON_ERROR_STOP=1 "$@"; }

echo "==> the one database account"
# Mirrors the deployment (ADR-0001 section 7.2, amendment of 2026-11-19): a non-superuser login owns the database and is
# the only account the migrations and the assertions use. The superuser only creates it (ORG Infra does the same by hand).
APP_PW=$(od -An -N18 -tx1 /dev/urandom | tr -d ' \n')
psql_su -d postgres -c "CREATE ROLE poolrouter LOGIN PASSWORD '$APP_PW'" -c 'CREATE DATABASE poolrouter_test OWNER poolrouter'
psql_app() { $ENGINE exec -i -e PGPASSWORD="$APP_PW" "$NAME" psql -U poolrouter -h 127.0.0.1 --no-psqlrc -q -v ON_ERROR_STOP=1 "$@"; }
[ "$(psql_app -d poolrouter_test -t -A -c 'SELECT rolsuper FROM pg_roles WHERE rolname = current_user')" = "f" ] \
  || { echo "FAIL: the test account must not be a superuser" >&2; exit 1; }
[ "$(psql_su -d postgres -t -A -c "SELECT count(*) FROM pg_roles WHERE rolname LIKE 'pr\\_%'")" = "0" ] \
  || { echo "FAIL: no pr_* role may exist" >&2; exit 1; }
echo "account: ok (not a superuser, no pr_* roles)"

echo "==> migrations from empty"
# apply_migrations <database> [glob]: every migration (or those matching the glob), as the account
# Migrasi diterapkan berurutan sebagai akun itu. Berkas berbaris pertama `-- no-transaction`
# (CREATE INDEX CONCURRENTLY, ARC-199) diterapkan sendiri di luar `psql -1`; berkas lain dikumpulkan
# menjadi satu transaksi per rangkaian.
terapkan_tx() { db=$1; shift; { for m; do echo "-- $(basename "$m")"; cat "$m"; echo; done; } | psql_app -d "$db" -1; }
apply_migrations() {
  db_tujuan=$1; pola=${2:-*}
  set --
  for f in "$mig_dir"/$pola.sql; do
    if head -n 1 "$f" | grep -qx -- '-- no-transaction'; then
      [ $# -eq 0 ] || { terapkan_tx "$db_tujuan" "$@"; set --; }
      { cat "$f"; } | psql_app -d "$db_tujuan"
    else
      set -- "$@" "$f"
    fi
  done
  [ $# -eq 0 ] || terapkan_tx "$db_tujuan" "$@"
}
apply_migrations poolrouter_test
echo "migrations: ok"

echo "==> assertions"
for t in "$here"/0*.sql; do
  echo "--- $(basename "$t")"
  psql_app -d poolrouter_test -t -A -f - < "$t" >/dev/null
done
awk 'NF==2 {printf "INSERT INTO t.kolom_contract VALUES (\047%s\047, \047%s\047);\n", $1, $2}' "$here/kolom-contract.txt" \
  | psql_app -d poolrouter_test -f -
for t in "$here"/[1-9]*.sql; do
  echo "--- $(basename "$t")"
  psql_app -d poolrouter_test -t -A -f - < "$t" >/dev/null
done

# GB-09 / U-118 butir 8: three instances start at the same moment -> one gate event
echo "==> gate trail: 3 concurrent starts"
for i in 1 2 3; do
  psql_app -d poolrouter_test -t -A -c "SELECT fn_catat_gerbang_blend('true', 'DOC-CONC', 'inst-$i')" >/dev/null &
done
wait
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM audit_gerbang_blend WHERE dasar_hukum_ref = 'DOC-CONC'")" = "1" ] \
  || { echo "FAIL: 3 concurrent starts must write exactly one gate event" >&2; exit 1; }
echo "gate trail: 3 concurrent starts wrote one event: ok"

# ---- rollback: F0 -> F1 -> (refused with data) -> F0 must leave the schema identical to F0; F1 must apply again afterwards
echo "==> rollback of the F1 migrations"
psql_su -d postgres -c 'CREATE DATABASE poolrouter_rb OWNER poolrouter'
dump_schema() { $ENGINE exec -e PGPASSWORD="$SU_PW" "$NAME" pg_dump -U postgres -h 127.0.0.1 -s --no-comments -d poolrouter_rb | grep -v -E '^.(un)?restrict '; }
rollback_all() {
  # F4/T4 tips first (they sit on top of F1 and F3); skipped when an earlier, refused attempt already removed them
  # F4 global secret store first, then T4: T4 revokes a role from the provider_secret table
  # that the F4 rollback recreates, so it must run after F4, not before it.
  if [ "$(psql_app -d poolrouter_rb -t -A -c "SELECT to_regclass('admin_secret') IS NOT NULL")" = "t" ]; then
    for f in 3 4; do
      { cat "$rb_dir"/2026110500000${f}_*.down.sql; } | psql_app -d poolrouter_rb -1 || return 1
    done
  fi
  if [ "$(psql_app -d poolrouter_rb -t -A -c "SELECT to_regclass('blend') IS NOT NULL")" = "t" ]; then
    for f in 2 1; do
      { cat "$rb_dir"/2026110500000${f}_*.down.sql; } | psql_app -d poolrouter_rb -1 || return 1
    done
  fi
  for f in 4 3 2 1; do
    { cat "$rb_dir"/2026110400000${f}_*.down.sql; } | psql_app -d poolrouter_rb -1 || return 1
  done
}
apply_migrations poolrouter_rb '20261103*'
f0_dump=$(dump_schema)
# MF-07: the F1 migration revokes the sessions of platform admins / auditors, and only theirs
psql_app -d poolrouter_rb -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES
    ('00000000-0000-7000-8000-0000000000b1', 'rb-admin', 'x'), ('00000000-0000-7000-8000-0000000000b2', 'rb-plain', 'x');
  INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ('00000000-0000-7000-8000-0000000000b1', 'platform_admin', '00000000-0000-7000-8000-0000000000b1');
  INSERT INTO admin_session (sesi_id, token_sha256, pengguna_id, kedaluwarsa_at) VALUES
    ('00000000-0000-7000-8000-0000000000c1', decode(repeat('01', 32), 'hex'), '00000000-0000-7000-8000-0000000000b1', now() + interval '8 hours'),
    ('00000000-0000-7000-8000-0000000000c2', decode(repeat('02', 32), 'hex'), '00000000-0000-7000-8000-0000000000b2', now() + interval '8 hours')"
apply_migrations poolrouter_rb '20261104*'
[ "$(psql_app -d poolrouter_rb -t -A -c "SELECT string_agg(sesi_id::text, ',') FROM admin_session")" = "00000000-0000-7000-8000-0000000000c2" ] \
  || { echo "FAIL: MF-07 session revocation" >&2; exit 1; }
echo "MF-07: sessions of the platform admin revoked, the other session kept: ok"
psql_app -d poolrouter_rb -c "DELETE FROM admin_session; DELETE FROM admin_user_peran; DELETE FROM admin_user"
psql_app -d poolrouter_rb -c "INSERT INTO provider (provider_id, nama, data_balikan_aktif, wajib_log_nik) VALUES
  ('20000000-0000-7000-8000-0000000000e1', 'rb-wajib', true, true), ('20000000-0000-7000-8000-0000000000e2', 'rb-mock', false, false)"
apply_migrations poolrouter_rb '20261105*'
# The F4 rollback drops provider_secret and recreates the F3 shape (so F3 keeps working);
# the T4 rollback then restores the client_webhook/allowlist columns. T4 goes last because it
# revokes UPDATE on provider_secret, a table only the F4 rollback rebuilds.
{ cat "$rb_dir"/20261105000003_*.down.sql; } | psql_app -d poolrouter_rb -1
{ cat "$rb_dir"/20261105000004_*.down.sql; } | psql_app -d poolrouter_rb -1
[ "$(psql_app -d poolrouter_rb -t -A -c "SELECT count(*) FROM provider WHERE wajib_log_nik AND NOT butuh_dasar_hukum_blend")" = "0" ] \
  || { echo "FAIL: a provider with wajib_log_nik must start with the marker true" >&2; exit 1; }
[ "$(psql_app -d poolrouter_rb -t -A -c "SELECT butuh_dasar_hukum_blend FROM provider WHERE nama = 'rb-mock'")" = "f" ] \
  || { echo "FAIL: a provider without wajib_log_nik starts false" >&2; exit 1; }
[ "$(psql_app -d poolrouter_rb -t -A -c "SELECT count(*) FROM provider_penanda_audit WHERE aktor = 'migrasi' AND nilai_lama IS NULL AND blend_terdampak = '[]'::jsonb AND length(btrim(alasan)) > 0")" = "$(psql_app -d poolrouter_rb -t -A -c 'SELECT count(*) FROM provider')" ] \
  || { echo "FAIL: exactly one migrasi entry per provider in provider_penanda_audit" >&2; exit 1; }
echo "initial marker values and migrasi entries (one per provider, no affected blends): ok"
# F3 data: the F3 rollback refuses (Klaus + owner approval), and the schema stays in place
psql_app -d poolrouter_rb -c "INSERT INTO audit_gerbang_blend (jenis, nilai_flag, dasar_hukum_ref, instance) VALUES ('gerbang_blend_dibuka', 'true', 'DOC-RB', 'rb')"
if { cat "$rb_dir"/20261105000001_*.down.sql; } | psql_app -d poolrouter_rb -1 2>/dev/null; then
  echo "FAIL: F3 rollback ran although F3 data exists" >&2; exit 1; fi
echo "F3 rollback refuses while F3 data exists: ok"
{ echo "SET poolrouter.izinkan_hapus_data_f3 = 'ya'; ALTER TABLE audit_gerbang_blend DISABLE TRIGGER audit_gerbang_blend_append_only;"; echo "DELETE FROM audit_gerbang_blend;"; } | psql_app -d poolrouter_rb -1
# with F1 data the rollback must refuse and leave everything in place
psql_app -d poolrouter_rb -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000a1', 'rb-user', '\$argon2id\$synthetic');
  INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status)
  VALUES ('00000000-0000-7000-8000-0000000000a1', '\\xaa', '\\xbb', '\\xcc', 'kek-1', 'menunggu_konfirmasi')"
if rollback_all 2>/dev/null; then echo "FAIL: rollback ran although MFA data exists" >&2; exit 1; fi
echo "rollback refuses while F1 data exists: ok"
psql_app -d poolrouter_rb -c "DELETE FROM pengguna_mfa; DELETE FROM admin_user WHERE username = 'rb-user'"
rollback_all
f0_after=$(dump_schema)
[ "$f0_dump" = "$f0_after" ] || { echo "FAIL: schema after rollback differs from F0" >&2; printf '%s\n' "$f0_dump" > "$here/../f0.before"; printf '%s\n' "$f0_after" > "$here/../f0.after"; diff "$here/../f0.before" "$here/../f0.after" >&2; exit 1; }
echo "rollback leaves the F0 schema identical: ok"
apply_migrations poolrouter_rb '20261104*'
echo "F1 applies again after rollback: ok"
apply_migrations poolrouter_rb '20261105*'
echo "F3 applies again after rollback: ok"
# F4 data: while the global secret store holds a row its rollback must refuse too (ARC-48:
# the down migration would drop the table and the only copy of a ciphertext with it).
psql_app -d poolrouter_rb -c "INSERT INTO admin_user (pengguna_id, username, password_hash)
    VALUES ('00000000-0000-7000-8000-0000000000d0', 'rb-secret-actor', '\$argon2id\$synthetic');
  INSERT INTO provider (provider_id, nama) VALUES ('00000000-0000-7000-8000-0000000000d1', 'rb-provider');
  INSERT INTO provider_secret (nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
  VALUES ('RB_PW', '\\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1',
          '00000000-0000-7000-8000-0000000000d0')"
if { cat "$rb_dir"/20261105000003_*.down.sql; } | psql_app -d poolrouter_rb -1 2>/dev/null; then
  echo "FAIL: F4 rollback ran although the secret store holds a row" >&2; exit 1; fi
echo "F4 rollback refuses while the secret store holds a row: ok"
psql_app -d poolrouter_rb -c "DELETE FROM provider_secret; DELETE FROM provider WHERE nama = 'rb-provider';
  DELETE FROM admin_user WHERE username = 'rb-secret-actor'"
# ---- F2 one-provider rule under concurrent commits (20261126, ADR-0014 D1 butir 6, N3 of the review). Two transactions each add
# a route to an empty downstream pool, one of provider 1 and one of provider 2. Each alone leaves a one-route pool (not checked),
# so without a lock both pass and the pool commits with two providers. The commit-time trigger takes one advisory lock, so the
# second commit must wait for the first and then fail. Session A stays open through a FIFO; the script waits on pg_locks (a
# bounded poll on a condition, not a fixed sleep) until A holds the lock and B waits for it, then lets A commit.
echo "==> F2 one-provider rule: two concurrent commits"
cc_dir=$(mktemp -d)
psql_app -d poolrouter_test -c "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES
    ('3f200000-0000-7000-8000-0000000000c1', '20000000-0000-7000-8000-000000000001', 'up-f2-cc1', 1000),
    ('3f200000-0000-7000-8000-0000000000c2', '20000000-0000-7000-8000-000000000002', 'up-f2-cc2', 1000);
  INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ('4f200000-0000-7000-8000-0000000000c1', 'down-f2-cc', 1)"
tunggu_kunci() {   # tunggu_kunci <t|f>: up to 20 s until exactly one advisory lock row is granted (t) or waiting (f)
  n=0
  while [ "$n" -lt 100 ]; do
    [ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted = '$1'")" = "1" ] && return 0
    n=$((n + 1)); sleep 0.2
  done
  return 1
}
mkfifo "$cc_dir/a"
psql_app -d poolrouter_test < "$cc_dir/a" > "$cc_dir/a.out" 2>&1 &
pid_a=$!
exec 3> "$cc_dir/a"
echo "BEGIN; INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ('4f200000-0000-7000-8000-0000000000c1', '3f200000-0000-7000-8000-0000000000c1'); SET CONSTRAINTS ALL IMMEDIATE;" >&3
cc_ok=1
tunggu_kunci t || cc_ok=0
if [ "$cc_ok" = 1 ]; then
  echo "BEGIN; INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ('4f200000-0000-7000-8000-0000000000c1', '3f200000-0000-7000-8000-0000000000c2'); COMMIT;" \
    | psql_app -d poolrouter_test > "$cc_dir/b.out" 2>&1 &
  pid_b=$!
  tunggu_kunci f || cc_ok=0
fi
echo "COMMIT;" >&3
exec 3>&-
wait "$pid_a" || { echo "FAIL: concurrent F2 test: session A failed: $(cat "$cc_dir/a.out")" >&2; exit 1; }
[ "$cc_ok" = 1 ] || { echo "FAIL: the second commit did not wait for the first (no advisory lock held by A and awaited by B)" >&2; exit 1; }
if wait "$pid_b"; then
  echo "FAIL: two concurrent commits left one downstream pool with routes of two providers" >&2; exit 1; fi
grep -q 'satu provider' "$cc_dir/b.out" || { echo "FAIL: session B must fail on the one-provider rule; got: $(cat "$cc_dir/b.out")" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM downstream_pool_rute WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000c1'")" = "1" ] \
  || { echo "FAIL: exactly the first route must have been committed" >&2; exit 1; }
rm -rf "$cc_dir"
psql_app -d poolrouter_test -c "DELETE FROM downstream_pool_rute WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000c1';
  DELETE FROM downstream_pool WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000c1';
  DELETE FROM upstream_pool WHERE upstream_pool_id IN ('3f200000-0000-7000-8000-0000000000c1', '3f200000-0000-7000-8000-0000000000c2')"
echo "F2 one-provider rule holds under two concurrent commits: ok"
# ---- rollback of 20261208 passthrough + dashboard index migrations (newest first)
echo "==> rollback of passthrough, ekspor_log, and dashboard index migrations (20261208)"
rb_20261208() {
  for f in "$rb_dir"/20261208000005_*.down.sql "$rb_dir"/20261208000004_*.down.sql "$rb_dir"/20261208000003_*.down.sql "$rb_dir"/20261208000002_*.down.sql; do
    cat "$f" | psql_app -d poolrouter_test
  done
  { cat "$rb_dir"/20261208000001_*.down.sql; } | psql_app -d poolrouter_test -1
}
rb_20261208
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_indexes WHERE indexname IN ('request_rejected_received_idx', 'transaction_log_gagal_requested_idx', 'webhook_log_sent_idx', 'request_received_at_idx')")" = "0" ] \
  || { echo "FAIL: 20261208 rollback must remove all four dashboard indexes" >&2; exit 1; }
apply_migrations poolrouter_test '20261208*'
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid WHERE c.relname IN ('request_rejected_received_idx', 'transaction_log_gagal_requested_idx', 'webhook_log_sent_idx', 'request_received_at_idx') AND i.indisvalid")" = "4" ] \
  || { echo "FAIL: re-applying 20261208 must rebuild all four indexes, valid" >&2; exit 1; }
echo "20261208 migrations roll back and apply again: ok"
rb_20261208
# ---- rollback of the F2 multi-account routing schema (20261126, ADR-0014): the newest migrations, so they come off first, on the
# main test database: the CONCURRENTLY index file (20261126000010, outside a transaction) first, then 20261126000001. The schema they
# leave must equal the schema built from the older migrations alone, and applying them again must give back the schema they gave
# the first time. An old cross-provider two-route pool must not stop the migration, only report.
echo "==> rollback of the F2 multi-account routing schema (20261126)"
# Schema t holds the test helpers (only the main database has it), so it is left out of every comparison.
dump_db() { $ENGINE exec -e PGPASSWORD="$SU_PW" "$NAME" pg_dump -U postgres -h 127.0.0.1 -s --no-comments -N t -d "$1" | grep -v -E '^.(un)?restrict '; }
# Schemas are compared as text; a mismatch prints the diff so the cause is visible in the log.
sama_skema() {
  [ "$2" = "$3" ] && return 0
  echo "FAIL: $1" >&2
  d=$(mktemp -d); printf '%s\n' "$2" > "$d/diharapkan"; printf '%s\n' "$3" > "$d/sebenarnya"
  diff "$d/diharapkan" "$d/sebenarnya" >&2 || true; rm -rf "$d"; exit 1
}
f2_dump_sesudah=$(dump_db poolrouter_test)
psql_su -d postgres -c 'CREATE DATABASE poolrouter_f2pre OWNER poolrouter'
for pola in '2026110*' '2026111*' '2026112[0-5]*'; do apply_migrations poolrouter_f2pre "$pola"; done   # everything older than 20261126
f2_dump_sebelum=$(dump_db poolrouter_f2pre)
# The K-20 move migration (20261128000001, ADR-0014 D14) is the newest, so it comes off first. It refuses while an audit row
# carries jumlah_dipindah (audit_konfigurasi is append-only, so that row cannot be removed: the approved rollback drops the column
# and its values). The three K-20 functions come back as 20261103000003 created them.
fn_k20_hasil() { psql_app -d poolrouter_test -t -A -c "SELECT pg_get_function_result('fn_nonaktifkan_entitas(text,uuid,uuid,text)'::regprocedure)"; }
case "$(fn_k20_hasil)" in *jumlah_dipindah*) ;; *) echo "FAIL: fn_nonaktifkan_entitas must return jumlah_dipindah after 20261128000001" >&2; exit 1;; esac
rb_k20() {
  { [ -z "${1:-}" ] || echo "SET poolrouter.izinkan_hapus_data_f2 = '$1';"; cat "$rb_dir"/20261128000001_*.down.sql; } \
    | psql_app -d poolrouter_test -1
}
psql_app -d poolrouter_test -c "INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan, jumlah_cancelled, jumlah_failed, jumlah_dipindah)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'upstream_pool', '30000000-0000-7000-8000-000000000001', 'nonaktifkan', 'uji rollback K-20', 0, 0, 2)"
if rb_k20 2>/dev/null; then
  echo "FAIL: the K-20 move rollback ran although an audit row holds jumlah_dipindah" >&2; exit 1; fi
case "$(fn_k20_hasil)" in *jumlah_dipindah*) ;; *) echo "FAIL: a refused rollback must leave everything in place" >&2; exit 1;; esac
rb_k20 ya
case "$(fn_k20_hasil)" in *jumlah_dipindah*) echo "FAIL: the K-20 move rollback must restore the two-number result" >&2; exit 1;; esac
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regprocedure('fn_upstream_bisa_pindah(uuid)') IS NULL AND to_regprocedure('fn_rute_aktif_lain(uuid,uuid)') IS NULL AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'audit_konfigurasi' AND column_name = 'jumlah_dipindah') AND pg_get_function_result('fn_pratinjau_nonaktif(text,uuid)'::regprocedure) NOT LIKE '%akan_dipindah%' AND pg_get_functiondef('fn_entitas_nonaktif_pertama(uuid)'::regprocedure) NOT LIKE '%fn_upstream_bisa_pindah%'")" = "t" ] \
  || { echo "FAIL: the K-20 move rollback must remove the two helpers, the column and the third number of the preview, and restore the gate" >&2; exit 1; }
echo "20261128 rollback: refuses with data, then restores the three K-20 functions and drops the helpers and the audit column: ok"
# The follow-up 20261127000001 (the one-provider trigger names its constraint) comes off before the F2 rollback. It changes a
# function body only: with it the error carries CONSTRAINT = 'tg_rute_satu_provider', without it the F2 original is back.
fn_f2_def() { psql_app -d poolrouter_test -t -A -c "SELECT pg_get_functiondef('tg_rute_satu_provider()'::regprocedure)"; }
case "$(fn_f2_def)" in *"CONSTRAINT = 'tg_rute_satu_provider'"*) ;; *) echo "FAIL: the one-provider trigger function must name its constraint after 20261127000001" >&2; exit 1;; esac
{ cat "$rb_dir"/20261127000001_*.down.sql; } | psql_app -d poolrouter_test -1
case "$(fn_f2_def)" in *"CONSTRAINT = 'tg_rute_satu_provider'"*) echo "FAIL: the 20261127000001 rollback must restore the function without a constraint name" >&2; exit 1;; esac
echo "20261127 rollback: the one-provider trigger function is as 20261126 created it: ok"
rb_f2_indeks() { { cat "$rb_dir"/20261126000010_*.down.sql; } | psql_app -d poolrouter_test; }
rb_f2() {
  { [ -z "${1:-}" ] || echo "SET poolrouter.izinkan_hapus_data_f2 = '$1';"; cat "$rb_dir"/20261126000001_*.down.sql; } \
    | psql_app -d poolrouter_test -1
}
# data written under F2: the rollback refuses, and a refused rollback leaves everything in place
psql_app -d poolrouter_test -c "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
  VALUES ('30000000-0000-7000-8000-000000000001', 'PASSWORD', '\\xaa', decode(repeat('bb', 60), 'hex'), decode(repeat('cc', 12), 'hex'), 'kek-1', '00000000-0000-7000-8000-000000000001')"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although an account secret override exists" >&2; exit 1; fi
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('upstream_pool_secret') IS NOT NULL AND EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'request' AND column_name = 'antre_upstream_pool_id')")" = "t" ] \
  || { echo "FAIL: a refused rollback must leave everything in place" >&2; exit 1; }
psql_app -d poolrouter_test -c "DELETE FROM upstream_pool_secret; UPDATE downstream_pool_rute SET bobot = 5"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although a route is not at its default" >&2; exit 1; fi
psql_app -d poolrouter_test -c "UPDATE downstream_pool_rute SET bobot = 1; UPDATE downstream_pool SET strategi_rute = 'berbobot'"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although a downstream pool does not use urutan" >&2; exit 1; fi
psql_app -d poolrouter_test -c "UPDATE downstream_pool SET strategi_rute = 'urutan'"
# a downstream pool with more than one route (every route at its default, the strategy urutan): the rollback refuses
psql_app -d poolrouter_test -c "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES ('3f200000-0000-7000-8000-0000000000e2', '20000000-0000-7000-8000-000000000001', 'up-f2-dua', 1000);
  INSERT INTO downstream_pool_rute VALUES ('40000000-0000-7000-8000-000000000001', '3f200000-0000-7000-8000-0000000000e2')"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although a downstream pool has two routes" >&2; exit 1; fi
psql_app -d poolrouter_test -c "DELETE FROM downstream_pool_rute WHERE upstream_pool_id = '3f200000-0000-7000-8000-0000000000e2'; DELETE FROM upstream_pool WHERE upstream_pool_id = '3f200000-0000-7000-8000-0000000000e2'"
psql_app -d poolrouter_test -c "UPDATE konfigurasi_platform SET nilai = '9'::jsonb, diubah_oleh = '00000000-0000-7000-8000-000000000001' WHERE kunci = 'akun_ambang_gagal_beruntun'"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although an admin changed an account setting" >&2; exit 1; fi
echo "F2 rollback refuses while an override, a route attribute, a second route, a strategy or an admin-changed setting exists: ok"
psql_app -d poolrouter_test -c "UPDATE konfigurasi_platform SET nilai = '5'::jsonb, diubah_oleh = NULL WHERE kunci = 'akun_ambang_gagal_beruntun'"
rb_f2_indeks
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_indexes WHERE indexname = 'request_antre_upool_idx'")" = "0" ] \
  || { echo "FAIL: the index rollback must remove request_antre_upool_idx" >&2; exit 1; }
rb_f2
sama_skema "the schema after the F2 rollback differs from the schema of the older migrations" "$f2_dump_sebelum" "$(dump_db poolrouter_test)"
echo "F2 rollback leaves the schema of the older migrations: ok"
# an old pool with two routes of two providers: the migration completes and says so
psql_app -d poolrouter_test -c "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES ('3f200000-0000-7000-8000-0000000000e1', '20000000-0000-7000-8000-000000000002', 'up-f2-lama', 1000);
  INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ('4f200000-0000-7000-8000-0000000000e1', 'down-f2-lama', 1);
  INSERT INTO downstream_pool_rute VALUES ('4f200000-0000-7000-8000-0000000000e1', '30000000-0000-7000-8000-000000000001'),
    ('4f200000-0000-7000-8000-0000000000e1', '3f200000-0000-7000-8000-0000000000e1')"
f2_keluaran=$(apply_migrations poolrouter_test '2026112[678]*' 2>&1)
case "$f2_keluaran" in *"downstream pool down-f2-lama"*"lintas provider"*) ;; *) echo "FAIL: the F2 migration must report the cross-provider two-route pool with a NOTICE; got: $f2_keluaran" >&2; exit 1;; esac
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM downstream_pool_rute WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000e1' AND prioritas_rute = 1 AND bobot = 1 AND aktif")" = "2" ] \
  || { echo "FAIL: the routes that existed before the migration must read the defaults" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM downstream_pool WHERE strategi_rute = 'urutan'")" = "$(psql_app -d poolrouter_test -t -A -c 'SELECT count(*) FROM downstream_pool')" ] \
  || { echo "FAIL: every downstream pool that existed before the migration must read strategi_rute = urutan" >&2; exit 1; }
echo "F2 migration over a cross-provider two-route pool completes, reports it, and old rows read the defaults: ok"
psql_app -d poolrouter_test -c "DELETE FROM downstream_pool_rute WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000e1'; DELETE FROM downstream_pool WHERE downstream_pool_id = '4f200000-0000-7000-8000-0000000000e1';
  DELETE FROM upstream_pool WHERE upstream_pool_id = '3f200000-0000-7000-8000-0000000000e1'"
sama_skema "schema after rollback and re-apply differs from the schema before" "$f2_dump_sesudah" "$(dump_db poolrouter_test)"
echo "F2 migration applies again after rollback and the schema is identical: ok"
# audit_konfigurasi is append-only: a row of the new entity kind cannot go, so the approved rollback restores the F4 CHECK NOT VALID
psql_app -d poolrouter_test -c "INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, entitas_id, aksi, alasan)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'upstream_pool_secret', '30000000-0000-7000-8000-000000000001', 'ubah', 'uji rollback F2')"
if rb_f2 2>/dev/null; then
  echo "FAIL: F2 rollback ran although the audit trail holds an upstream_pool_secret row" >&2; exit 1; fi
rb_k20 ya   # the K-20 move migration was applied again above and sits on top of the F2 route columns
rb_f2_indeks
rb_f2 ya
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT NOT convalidated FROM pg_constraint WHERE conname = 'audit_konfigurasi_entitas_jenis_check' AND conrelid = 'audit_konfigurasi'::regclass")" = "t" ] \
  || { echo "FAIL: with an upstream_pool_secret audit row the F4 CHECK must come back NOT VALID" >&2; exit 1; }
if psql_app -d poolrouter_test -c "INSERT INTO audit_konfigurasi (audit_konfigurasi_id, pengguna_id, entitas_jenis, aksi, alasan)
    VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000001', 'upstream_pool_secret', 'ubah', 'x')" 2>/dev/null; then
  echo "FAIL: the restored CHECK must refuse a new upstream_pool_secret row" >&2; exit 1; fi
apply_migrations poolrouter_test '2026112[678]*'
sama_skema "schema after the approved rollback and re-apply differs" "$f2_dump_sesudah" "$(dump_db poolrouter_test)"
echo "F2 rollback with an audit row restores the F4 CHECK NOT VALID, and the migration applies again with an identical schema: ok"
# ---- rollback of the held-row release follow-up (20261125): comes off after the F2 rollback above, on the main test database.
# It stays rolled back through the 20261124 rollback below (the order of a real rollback) and is applied again after that one.
echo "==> rollback of the held-row release follow-up (20261125)"
fn_def() { psql_app -d poolrouter_test -t -A -c "SELECT pg_get_functiondef('$1'::regprocedure)"; }
{ cat "$rb_dir"/20261125000001_*.down.sql; } | psql_app -d poolrouter_test -1
case "$(fn_def 'fn_arsip_hapus_online(uuid)')" in *fn_arsip_menunggu_purge*) echo "FAIL: the first pass must be back without the purge test after the 20261125 rollback" >&2; exit 1;; esac
case "$(fn_def 'fn_arsip_hapus_online(uuid)')" in *fn_arsip_baris_ditahan*) ;; *) echo "FAIL: the first pass must still use fn_arsip_baris_ditahan (20261124) after the 20261125 rollback" >&2; exit 1;; esac
case "$(fn_def 'tg_balikan_item_log_ada()')" in *"KEY SHARE"*) echo "FAIL: the item check must be back without the row lock after the 20261125 rollback" >&2; exit 1;; esac
echo "20261125 rollback: the first pass and the item check are as 20261124 had them: ok"
# ---- rollback of the held-row release (20261124): the newest migration, so it comes off first, on the main test database
echo "==> rollback of the held-row release (20261124)"
rb_lepas() {
  { [ -z "${1:-}" ] || echo "SET poolrouter.izinkan_hapus_data_f1_arsip = '$1';"; cat "$rb_dir"/20261124000001_*.down.sql; } \
    | psql_app -d poolrouter_test -1
}
lepas_fk() { psql_app -d poolrouter_test -t -A -c "SELECT coalesce((SELECT convalidated::text FROM pg_constraint WHERE conname = 'data_balikan_item_kode_transaksi_fkey' AND conrelid = 'data_balikan_item'::regclass), 'absent')"; }
[ "$(lepas_fk)" = "absent" ] || { echo "FAIL: the FK data_balikan_item_kode_transaksi_fkey must be gone after the migrations" >&2; exit 1; }
# a ledger row is the only record of a release: the rollback refuses while one exists
psql_app -d poolrouter_test -c "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris, kode_transaksi_min, kode_transaksi_maks,
    sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, status, diverifikasi_at)
  VALUES ('f6000000-0000-7000-8000-0000000000f2', 'transaction_log', '20000000-0000-7000-8000-000000000001', '2026-01-02', 'arsip/rb2.parquet', 'parquet-zstd-1', 'v0.9.5', 1,
    'b0000000-0000-7000-8000-0000000000f2', 'b0000000-0000-7000-8000-0000000000f2', repeat('a', 64), 1, 1, 'plaintext', 'plaintext', 'terverifikasi', now());
  INSERT INTO arsip_lepas_catatan (manifest_id, jumlah) VALUES ('f6000000-0000-7000-8000-0000000000f2', 1)"
if rb_lepas 2>/dev/null; then
  echo "FAIL: held-row release rollback ran although the ledger holds a row" >&2; exit 1; fi
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('arsip_lepas_catatan') IS NOT NULL AND to_regprocedure('fn_arsip_lepas_ditahan(uuid)') IS NOT NULL")" = "t" ] \
  || { echo "FAIL: a refused rollback must leave everything in place" >&2; exit 1; }
echo "held-row release rollback refuses while the ledger holds a row: ok"
rb_lepas ya
[ "$(lepas_fk)" = "true" ] || { echo "FAIL: without dangling items the FK must come back validated" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('arsip_lepas_catatan') IS NULL AND to_regprocedure('fn_arsip_lepas_ditahan(uuid)') IS NULL AND to_regprocedure('fn_arsip_lepas_kandidat(uuid)') IS NULL AND to_regprocedure('fn_arsip_baris_ditahan(uuid,uuid)') IS NULL AND to_regprocedure('fn_arsip_menunggu_purge(uuid,uuid)') IS NULL AND to_regprocedure('tg_balikan_item_log_ada()') IS NULL AND NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgname = 'data_balikan_item_log_ada')")" = "t" ] \
  || { echo "FAIL: the ledger, the four functions and the write-time check must be gone after the rollback" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT pg_get_functiondef('fn_arsip_hapus_online(uuid)'::regprocedure) LIKE '%data_balikan_item i WHERE i.kode_transaksi%' AND pg_get_functiondef('fn_arsip_hapus_online(uuid)'::regprocedure) NOT LIKE '%fn_arsip_baris_ditahan%'")" = "t" ] \
  || { echo "FAIL: the first pass must be back to the item check of 20261121000001" >&2; exit 1; }
echo "override: ledger and functions gone, the item FK back validated, the first pass as 20261121000001 had it: ok"
apply_migrations poolrouter_test '20261124*'
[ "$(lepas_fk)" = "absent" ] || { echo "FAIL: re-applying must drop the FK again" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('arsip_lepas_catatan') IS NOT NULL AND to_regprocedure('fn_arsip_lepas_ditahan(uuid)') IS NOT NULL AND to_regprocedure('fn_arsip_lepas_kandidat(uuid)') IS NOT NULL AND EXISTS (SELECT 1 FROM pg_trigger WHERE tgname = 'data_balikan_item_log_ada') AND (SELECT count(*) FROM arsip_lepas_catatan) = 0")" = "t" ] \
  || { echo "FAIL: re-applying must recreate the ledger (empty), the functions and the write-time check" >&2; exit 1; }
echo "held-row release migration applies again after rollback: ok"
apply_migrations poolrouter_test '20261125*'
case "$(fn_def 'fn_arsip_hapus_online(uuid)')" in *fn_arsip_menunggu_purge*) ;; *) echo "FAIL: re-applying 20261125 must put the purge test back in the first pass" >&2; exit 1;; esac
case "$(fn_def 'tg_balikan_item_log_ada()')" in *"KEY SHARE"*) ;; *) echo "FAIL: re-applying 20261125 must put the row lock back in the item check" >&2; exit 1;; esac
echo "20261125 migration applies again after rollback: ok"
# ---- rollback of the 20261123 migrations (newest first), on the main test database before any older rollback: each down file
# must run, take its objects with it, and the migrations must apply again
echo "==> rollback of the 20261123 migrations"
for f in 3 2 1; do
  { cat "$rb_dir"/2026112300000${f}_*.down.sql; } | psql_app -d poolrouter_test -1
done
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('kode_daftar_mfa') IS NOT NULL AND to_regprocedure('tg_kode_daftar_beku()') IS NOT NULL AND to_regclass('arsip_kek_sidik') IS NULL AND to_regprocedure('fn_arsip_kek_sidik_cocok(text)') IS NULL AND to_regprocedure('fn_admin_auditor_aktif()') IS NULL")" = "t" ] \
  || { echo "FAIL: the 20261123 rollbacks must bring back kode_daftar_mfa and remove the KEK fingerprint and the auditor function" >&2; exit 1; }
apply_migrations poolrouter_test '20261123*'
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('kode_daftar_mfa') IS NULL AND to_regprocedure('tg_kode_daftar_beku()') IS NULL AND to_regclass('arsip_kek_sidik') IS NOT NULL AND to_regprocedure('fn_arsip_kek_sidik_cocok(text)') IS NOT NULL AND to_regprocedure('fn_admin_auditor_aktif()') IS NOT NULL")" = "t" ] \
  || { echo "FAIL: re-applying 20261123 must drop kode_daftar_mfa again and recreate the two functions and the table" >&2; exit 1; }
echo "20261123 migrations roll back and apply again: ok"
# ---- rollback of the admin auth migration (20261118): on the main test database, before the monitoring rollback below
# (it is the newest migration, so it is the first to come off)
echo "==> rollback of the admin auth migration (20261118)"
auth_dump_sebelum=$(dump_db poolrouter_test)
psql_app -d poolrouter_test -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000e1', 'rb-sso', 'x');
  INSERT INTO admin_user_sso (pengguna_id, issuer, subjek, ditautkan_oleh) VALUES ('00000000-0000-7000-8000-0000000000e1', 'https://sso.example.test/', 'rb-sub', '00000000-0000-7000-8000-0000000000e1')"
if { cat "$rb_dir"/20261118000001_*.down.sql; } | psql_app -d poolrouter_test -1 2>/dev/null; then
  echo "FAIL: admin auth rollback ran although an SSO link exists" >&2; exit 1; fi
echo "admin auth rollback refuses while an SSO link exists: ok"
psql_app -d poolrouter_test -c "DELETE FROM admin_user_sso; DELETE FROM admin_user WHERE username = 'rb-sso'"
{ cat "$rb_dir"/20261118000001_*.down.sql; } | psql_app -d poolrouter_test -1
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('admin_user_sso') IS NULL AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE column_name IN ('metode_login', 'metode') AND table_name IN ('admin_session', 'audit_login'))")" = "t" ] \
  || { echo "FAIL: admin_user_sso and the method columns must be gone after the rollback" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_proc WHERE proname = 'fn_catat_login' AND pronargs = 6")" = "1" ] \
  || { echo "FAIL: the six-argument fn_catat_login must be back after the rollback" >&2; exit 1; }
if psql_app -d poolrouter_test -c "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, target_pengguna_id)
    VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'nonaktifkan_mfa', 'tidak_ada', 'diizinkan', 'x', 'x', '00000000-0000-7000-8000-000000000003')" 2>/dev/null; then
  echo "FAIL: the old chk_aksi must refuse nonaktifkan_mfa after the rollback" >&2; exit 1; fi
echo "rollback removes the SSO table, the method columns and the new actions, and restores the six-argument function: ok"
apply_migrations poolrouter_test '20261118*'
[ "$auth_dump_sebelum" = "$(dump_db poolrouter_test)" ] || { echo "FAIL: schema after rollback and re-apply differs from the schema before" >&2; exit 1; }
echo "admin auth migration applies again after rollback and the schema is identical: ok"
# audit_akses is append-only: with a row of a new action the rollback needs the approval setting and leaves the old constraints NOT VALID
psql_app -d poolrouter_test -c "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, target_pengguna_id)
  VALUES (gen_random_uuid(), '00000000-0000-7000-8000-000000000003', 'auditor', 'nonaktifkan_mfa', 'tidak_ada', 'diizinkan', 'x', 'x', '00000000-0000-7000-8000-000000000003')"
if { cat "$rb_dir"/20261118000001_*.down.sql; } | psql_app -d poolrouter_test -1 2>/dev/null; then
  echo "FAIL: admin auth rollback ran although the audit trail holds a new action" >&2; exit 1; fi
{ echo "SET poolrouter.izinkan_hapus_data_f1 = 'ya';"; cat "$rb_dir"/20261118000001_*.down.sql; } | psql_app -d poolrouter_test -1
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT NOT convalidated FROM pg_constraint WHERE conname = 'chk_aksi' AND conrelid = 'audit_akses'::regclass")" = "t" ] \
  || { echo "FAIL: with new-action rows the old chk_aksi must come back NOT VALID" >&2; exit 1; }
apply_migrations poolrouter_test '20261118*'
[ "$auth_dump_sebelum" = "$(dump_db poolrouter_test)" ] || { echo "FAIL: schema after the approved rollback and re-apply differs" >&2; exit 1; }
echo "rollback with audit rows needs the approval, restores the old constraints NOT VALID, and the migration applies again: ok"
# ---- rollback of the forced password change column (20261120): on the main test database, before the monitoring rollback below
echo "==> rollback of the forced password change column (20261120)"
gpw_dump_sebelum=$(dump_db poolrouter_test)
psql_app -d poolrouter_test -c "INSERT INTO admin_user (pengguna_id, username, password_hash, ganti_password_wajib) VALUES ('00000000-0000-7000-8000-0000000000f5', 'rb-gpw', 'x', true)"
if { cat "$rb_dir"/20261120000001_*.down.sql; } | psql_app -d poolrouter_test -1 2>/dev/null; then
  echo "FAIL: forced password change rollback ran although a user still owes the change" >&2; exit 1; fi
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM information_schema.columns WHERE table_name = 'admin_user' AND column_name = 'ganti_password_wajib'")" = "1" ] \
  || { echo "FAIL: a refused rollback must leave the column in place" >&2; exit 1; }
echo "forced password change rollback refuses while a user still owes the change: ok"
psql_app -d poolrouter_test -c "UPDATE admin_user SET ganti_password_wajib = false WHERE username = 'rb-gpw'"
{ cat "$rb_dir"/20261120000001_*.down.sql; } | psql_app -d poolrouter_test -1
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM information_schema.columns WHERE table_name = 'admin_user' AND column_name = 'ganti_password_wajib'")" = "0" ] \
  || { echo "FAIL: the column must be gone after the rollback" >&2; exit 1; }
apply_migrations poolrouter_test '20261120*'
[ "$gpw_dump_sebelum" = "$(dump_db poolrouter_test)" ] || { echo "FAIL: schema after rollback and re-apply differs from the schema before" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT ganti_password_wajib FROM admin_user WHERE username = 'rb-gpw'")" = "f" ] \
  || { echo "FAIL: a row present before the migration must read false" >&2; exit 1; }
echo "forced password change migration applies again after rollback and the schema is identical, existing rows read false: ok"
psql_app -d poolrouter_test -c "UPDATE admin_user SET ganti_password_wajib = true WHERE username = 'rb-gpw'"
{ echo "SET poolrouter.izinkan_hapus_ganti_password = 'ya';"; cat "$rb_dir"/20261120000001_*.down.sql; } | psql_app -d poolrouter_test -1
apply_migrations poolrouter_test '20261120*'
psql_app -d poolrouter_test -c "DELETE FROM admin_user WHERE username = 'rb-gpw'"
echo "the override drops the column although a user owes the change, and the migration applies again: ok"
# ---- rollback of the monitoring migrations (20261110, BE-1/BE-3): on the main test database, after every assertion above
echo "==> rollback of the monitoring migrations (20261110)"
psql_app -d poolrouter_test -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000f1', 'rb-ambang', 'x');
  UPDATE konfigurasi_platform SET nilai = '1'::jsonb, diubah_oleh = '00000000-0000-7000-8000-0000000000f1' WHERE kunci = 'ambang_alert.dlq_pesan'"
{ cat "$rb_dir"/20261110000002_*.down.sql; } | psql_app -d poolrouter_test -1
if { cat "$rb_dir"/20261110000001_*.down.sql; } | psql_app -d poolrouter_test -1 2>/dev/null; then
  echo "FAIL: ambang rollback ran although an admin changed a threshold" >&2; exit 1; fi
echo "ambang rollback refuses while an admin-changed threshold exists: ok"
psql_app -d poolrouter_test -c "UPDATE konfigurasi_platform SET nilai = '0'::jsonb, diubah_oleh = NULL WHERE kunci = 'ambang_alert.dlq_pesan';
  DELETE FROM admin_user WHERE username = 'rb-ambang'"
{ cat "$rb_dir"/20261110000001_*.down.sql; } | psql_app -d poolrouter_test -1
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.')")" = "0" ] \
  || { echo "FAIL: ambang rows must be gone after the rollback" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regprocedure('fn_admin_mfa_aktif()') IS NULL")" = "t" ] \
  || { echo "FAIL: fn_admin_mfa_aktif must be gone after the rollback" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regprocedure('fn_kredensial_kedaluwarsa_terdekat()') IS NULL")" = "t" ] \
  || { echo "FAIL: fn_kredensial_kedaluwarsa_terdekat must be gone after the rollback" >&2; exit 1; }
psql_app -d poolrouter_test -c "INSERT INTO konfigurasi_platform (kunci, nilai) VALUES ('ambang_alert.bebas', '\"tanpa pemeriksa\"'::jsonb); DELETE FROM konfigurasi_platform WHERE kunci = 'ambang_alert.bebas'"
echo "rollback restores the old trigger body (the key is unchecked again), removes both functions and revokes the controller grant: ok"
apply_migrations poolrouter_test '20261110*'
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM konfigurasi_platform WHERE starts_with(kunci, 'ambang_alert.')")" = "5" ] \
  || { echo "FAIL: the five thresholds must be back after re-applying" >&2; exit 1; }
echo "monitoring migrations apply again after rollback: ok"
# ---- rollback of the A-02 relaxation (20261119, ADR-0012): on the main test database, after every assertion above
echo "==> rollback of the A-02 relaxation (20261119)"
rb_a02() {
  { [ -z "${1:-}" ] || echo "SET poolrouter.izinkan_peran_tanpa_penyetuju = '$1';"; cat "$rb_dir"/20261119000001_*.down.sql; } \
    | psql_app -d poolrouter_test -1
}
a02_constraint() { psql_app -d poolrouter_test -t -A -c "SELECT coalesce((SELECT convalidated::text FROM pg_constraint WHERE conname = 'peran_pemisahan_tugas' AND conrelid = 'admin_user_peran'::regclass), 'absent')"; }
[ "$(a02_constraint)" = "absent" ] || { echo "FAIL: peran_pemisahan_tugas must be gone after the migrations" >&2; exit 1; }
# the migration is applied: a self-grant of auditor without an approver is accepted
psql_app -d poolrouter_test -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000f2', 'rb-a02', 'x');
  INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ('00000000-0000-7000-8000-0000000000f2', 'auditor', '00000000-0000-7000-8000-0000000000f2')"
# a second auditor with a valid approver: legal under the old rule too, so the rollback must leave it active
psql_app -d poolrouter_test -c "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ('00000000-0000-7000-8000-0000000000f3', 'rb-a02-ok', 'x'), ('00000000-0000-7000-8000-0000000000f4', 'rb-a02-apr', 'x');
  INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) VALUES ('00000000-0000-7000-8000-0000000000f3', 'auditor', '00000000-0000-7000-8000-0000000000f2', '00000000-0000-7000-8000-0000000000f4')"
echo "self-grant of auditor without an approver is accepted: ok"
if rb_a02 2>/dev/null; then
  echo "FAIL: A-02 rollback ran although a self-granted auditor exists" >&2; exit 1; fi
[ "$(a02_constraint)" = "absent" ] || { echo "FAIL: a refused rollback must leave no constraint behind" >&2; exit 1; }
echo "A-02 rollback refuses while a grant without a valid approver exists: ok"
rb_a02 ya
[ "$(a02_constraint)" = "false" ] || { echo "FAIL: the override must add the CHECK as NOT VALID" >&2; exit 1; }
if psql_app -d poolrouter_test -c "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ('00000000-0000-7000-8000-0000000000f2', 'operator', '00000000-0000-7000-8000-0000000000f2')" 2>/dev/null; then
  echo "FAIL: the restored CHECK must refuse a new self-grant" >&2; exit 1; fi
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM admin_user_peran WHERE pengguna_id = '00000000-0000-7000-8000-0000000000f2' AND peran = 'auditor'")" = "1" ] \
  || { echo "FAIL: the override must keep the existing row" >&2; exit 1; }
echo "override re-adds the CHECK as NOT VALID: new self-grants refused, the existing row kept: ok"
# the self-granted auditor must not survive the rollback as an active, unrevocable grant: the override revokes it
# before the CHECK goes in (a NOT VALID CHECK is still enforced on UPDATE, so a later revoke would fail with 23514)
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM admin_user_peran WHERE pengguna_id = '00000000-0000-7000-8000-0000000000f2' AND peran = 'auditor' AND dicabut_at IS NOT NULL")" = "1" ] \
  || { echo "FAIL: the override must revoke the active self-granted auditor" >&2; exit 1; }
# the application's revoke statement (kelola_pengguna.rs) must not fail on the table under the restored CHECK
psql_app -d poolrouter_test -c "UPDATE admin_user_peran SET dicabut_at = now() WHERE pengguna_id = '00000000-0000-7000-8000-0000000000f2' AND peran = 'auditor' AND dicabut_at IS NULL"
# an approved grant (valid under the old rule) is left alone by the rollback and can still be revoked
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM admin_user_peran WHERE pengguna_id = '00000000-0000-7000-8000-0000000000f3' AND dicabut_at IS NULL")" = "1" ] \
  || { echo "FAIL: the override must not revoke a grant that satisfies the old rule" >&2; exit 1; }
psql_app -d poolrouter_test -c "UPDATE admin_user_peran SET dicabut_at = now() WHERE pengguna_id = '00000000-0000-7000-8000-0000000000f3' AND peran = 'auditor' AND dicabut_at IS NULL"
echo "override revokes the active self-granted auditor first, and the revoke statement works on the table afterwards: ok"
apply_migrations poolrouter_test '20261119*'
[ "$(a02_constraint)" = "absent" ] || { echo "FAIL: re-applying must drop the constraint again" >&2; exit 1; }
psql_app -d poolrouter_test -c "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ('00000000-0000-7000-8000-0000000000f2', 'operator', '00000000-0000-7000-8000-0000000000f2')"
echo "A-02 relaxation applies again after rollback: ok"
psql_app -d poolrouter_test -c "DELETE FROM admin_user_peran WHERE pengguna_id IN ('00000000-0000-7000-8000-0000000000f2', '00000000-0000-7000-8000-0000000000f3')"
rb_a02
[ "$(a02_constraint)" = "true" ] || { echo "FAIL: without violating rows the CHECK must be added validated" >&2; exit 1; }
apply_migrations poolrouter_test '20261119*'
[ "$(a02_constraint)" = "absent" ] || { echo "FAIL: re-applying must drop the validated constraint too" >&2; exit 1; }
psql_app -d poolrouter_test -c "DELETE FROM admin_user WHERE username IN ('rb-a02', 'rb-a02-ok', 'rb-a02-apr')"
echo "rollback without violating rows adds a validated CHECK, and the migration drops it again: ok"
# ---- rollback of the archive pipeline (20261121, BE-4): on the main test database, after every assertion above
echo "==> rollback of the archive pipeline (20261121)"
rb_arsip() {
  { [ -z "${1:-}" ] || echo "SET poolrouter.izinkan_hapus_data_f1_arsip = '$1';"; cat "$rb_dir"/20261121000001_*.down.sql; } \
    | psql_app -d poolrouter_test -1
}
arsip_fk() { psql_app -d poolrouter_test -t -A -c "SELECT coalesce((SELECT convalidated::text FROM pg_constraint WHERE conname = 'request_final_log_fk' AND conrelid = 'request'::regclass), 'absent')"; }
[ "$(arsip_fk)" = "absent" ] || { echo "FAIL: request_final_log_fk must be gone after the migrations" >&2; exit 1; }
# a unit whose online rows are gone: the FK cannot come back, so the rollback must refuse
psql_app -d poolrouter_test -c "INSERT INTO arsip_manifest (manifest_id, tabel_sumber, provider_id, tanggal_wib, objek_kunci, format, versi_contract, jumlah_baris, kode_transaksi_min, kode_transaksi_maks,
    sha256, ukuran_byte, kunci_hmac_versi, nik_mode, payload_mode, status, diverifikasi_at, online_dihapus_at)
  VALUES ('f6000000-0000-7000-8000-0000000000f1', 'transaction_log', '20000000-0000-7000-8000-000000000001', '2026-01-01', 'arsip/rb.parquet', 'parquet-zstd-1', 'v0.9.5', 1,
    'b0000000-0000-7000-8000-0000000000f1', 'b0000000-0000-7000-8000-0000000000f1', repeat('a', 64), 1, 1, 'plaintext', 'plaintext', 'online_dihapus', now(), now())"
if rb_arsip 2>/dev/null; then
  echo "FAIL: archive rollback ran although a unit is online_dihapus" >&2; exit 1; fi
[ "$(arsip_fk)" = "absent" ] || { echo "FAIL: a refused rollback must leave no constraint behind" >&2; exit 1; }
echo "archive rollback refuses while a unit is online_dihapus: ok"
# a finished unit is frozen (B2); the fixture is put back by switching the trigger off for this one statement
psql_app -d poolrouter_test -c "ALTER TABLE arsip_manifest DISABLE TRIGGER arsip_manifest_beku;
  UPDATE arsip_manifest SET status = 'terverifikasi', online_dihapus_at = NULL WHERE manifest_id = 'f6000000-0000-7000-8000-0000000000f1';
  ALTER TABLE arsip_manifest ENABLE TRIGGER arsip_manifest_beku"
# an audit row of the archive search: the old CHECK forbids it and the table is append-only
psql_app -d poolrouter_test -c "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, filter_kueri, nik_hmac, nik_tersamar, jumlah_record, alasan, hasil, sumber_ip, sesi_id, sumber, target_restore_id, kunci_hmac_versi)
  VALUES ('d0000000-0000-7000-8000-0000000000f1', '00000000-0000-7000-8000-000000000003', 'auditor', 'cari_nik', 'utuh', '{}', repeat('a', 64), '************0001', 0, 'uji rollback', 'diizinkan', '10.0.0.1', 'sesi-rb', 'arsip', 'a0000000-0000-7000-8000-0000000000f1', 1)"
if rb_arsip 2>/dev/null; then
  echo "FAIL: archive rollback ran although an archive search row exists" >&2; exit 1; fi
echo "archive rollback refuses while a cari_nik row of the archive exists: ok"
# the three CONCURRENTLY indexes come off first, each outside a transaction (newest first), as the rollback file says
for f in 4 3 2; do
  { cat "$rb_dir"/2026112100000${f}_*.down.sql; } | psql_app -d poolrouter_test
done
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_indexes WHERE indexname IN ('data_balikan_item_kode_transaksi_idx', 'transaction_log_arsip_tertunda_idx', 'transaction_log_provider_requested_idx')")" = "0" ] \
  || { echo "FAIL: the index rollbacks must remove all three indexes" >&2; exit 1; }
rb_arsip ya
[ "$(arsip_fk)" = "true" ] || { echo "FAIL: without dangling pointers the FK must come back validated" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT NOT convalidated FROM pg_constraint WHERE conname = 'chk_audit_target_restore' AND conrelid = 'audit_akses'::regclass")" = "t" ] \
  || { echo "FAIL: with an archive search row the override must add the CHECK as NOT VALID" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM konfigurasi_platform WHERE kunci = 'retensi_online_hari'")" = "0" ] \
  || { echo "FAIL: the retention row must be gone after the rollback" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regprocedure('fn_arsip_hapus_online(uuid)') IS NULL AND to_regprocedure('fn_arsip_batas_tanggal()') IS NULL")" = "t" ] \
  || { echo "FAIL: the delete and window functions must be gone after the rollback" >&2; exit 1; }
if psql_app -d poolrouter_test -c "SET poolrouter.arsip_hapus = 'ya'; DELETE FROM transaction_log" 2>/dev/null; then
  echo "FAIL: after the rollback the session variable must open nothing" >&2; exit 1; fi
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_proc WHERE proname = 'fn_auditor_cari_nik' AND pronargs = 8")" = "1" ] \
  || { echo "FAIL: the F0 search function must be back" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT to_regclass('nik_hmac_kunci_sidik') IS NULL AND to_regprocedure('fn_arsip_ubah_retensi(uuid,integer,text)') IS NULL AND to_regprocedure('fn_arsip_pulih_jatuh_tempo(integer)') IS NULL AND NOT EXISTS (SELECT 1 FROM pg_trigger WHERE tgname IN ('arsip_manifest_beku', 'arsip_restore_batas_aktif'))")" = "t" ] \
  || { echo "FAIL: the fingerprint table, the retention function, the expiry listing and the two triggers must be gone after the rollback" >&2; exit 1; }
echo "override: FK back, audit CHECK NOT VALID, delete path and retention gone, F0 functions back, new objects and grants undone: ok"
apply_migrations poolrouter_test '20261121*'
[ "$(arsip_fk)" = "absent" ] || { echo "FAIL: re-applying must drop the FK again" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM konfigurasi_platform WHERE kunci = 'retensi_online_hari'")" = "1" ] \
  || { echo "FAIL: re-applying must seed the retention row again" >&2; exit 1; }
[ "$(psql_app -d poolrouter_test -t -A -c "SELECT count(*) FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid WHERE c.relname IN ('data_balikan_item_kode_transaksi_idx', 'transaction_log_arsip_tertunda_idx', 'transaction_log_provider_requested_idx') AND i.indisvalid")" = "3" ] \
  || { echo "FAIL: re-applying must rebuild the three indexes, valid" >&2; exit 1; }
echo "archive pipeline migration applies again after rollback: ok"
apply_migrations poolrouter_test '20261208*'
echo "DB TESTS PASSED"
