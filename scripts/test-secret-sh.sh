#!/bin/sh
# Shell-side secret handling, without a container engine or PostgreSQL (ADR-0013):
#   - backend/db/bootstrap.sh refuses a `GANTI-` placeholder and a missing account name or password;
#   - deploy/compose/backup/pr-pg-entrypoint.sh and backup/drill/pr-drill.sh refuse the passphrase given both ways;
#   - scripts/dev-env.sh refuses an output path inside the repository, fails on a write error, and removes the
#     partial file when it is interrupted;
#   - deploy/compose/test/scan-secrets.sh fails on an empty pattern file and on a planted value.
# Every refusal must name the variable and never print a value.
#
#   sh scripts/test-secret-sh.sh      (exit 0 only if every case passes)
set -eu

here=$(cd "$(dirname "$0")" && pwd -P)
repo=$(cd "$here/.." && pwd -P)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/pr-secret-sh.XXXXXX")
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT INT TERM
fails=0

ok() { echo "  ok: $*"; }
bad() { echo "  FAIL: $*" >&2; fails=$((fails + 1)); }

# expect_refusal <label> <variable that must be named> <value that must not appear> <command...>
# Runs the command, requires a non-zero exit, the variable in the output and the value nowhere.
expect_refusal() {
  label=$1; var=$2; value=$3; shift 3
  rc=0
  "$@" > "$tmp/out" 2>&1 || rc=$?
  if [ "$rc" -eq 0 ]; then bad "$label: exit 0, expected a refusal"; return; fi
  if ! grep -q -F -- "$var" "$tmp/out"; then bad "$label: output does not name $var: $(head -n 3 "$tmp/out")"; return; fi
  if [ -n "$value" ] && grep -q -F -- "$value" "$tmp/out"; then bad "$label: output echoes the secret value"; return; fi
  if grep -q PSQL_REACHED "$tmp/out"; then bad "$label: reached psql"; return; fi
  ok "$label (rc=$rc)"
}

# --- stub psql: proves the refusal came before the database was touched
mkdir -p "$tmp/bin"
printf '#!/bin/sh\necho PSQL_REACHED\nexit 0\n' > "$tmp/bin/psql"
chmod +x "$tmp/bin/psql"

echo "== backend/db/bootstrap.sh"
VARS="POOLROUTER_DB_USER POOLROUTER_DB_PASSWORD"
boot() { # boot <extra env assignments...>: the account and its password set to synthetic values, then the extras
  env -i PATH="$tmp/bin:/usr/bin:/bin" $(for v in $VARS; do printf '%s=sintetis0%s ' "$v" "$v"; done) "$@" \
    sh "$repo/backend/db/bootstrap.sh" poolrouter
}
expect_refusal "bootstrap.sh refuses a GANTI- value" POOLROUTER_DB_PASSWORD "GANTI-DI-HOST-TARGET" \
  boot POOLROUTER_DB_PASSWORD=GANTI-DI-HOST-TARGET
expect_refusal "bootstrap.sh refuses a missing password" POOLROUTER_DB_PASSWORD "" \
  boot POOLROUTER_DB_PASSWORD=
expect_refusal "bootstrap.sh refuses a missing account name" POOLROUTER_DB_USER "" \
  boot POOLROUTER_DB_USER=
rc=0
boot > "$tmp/out" 2>&1 || rc=$?
if [ "$rc" -eq 0 ] && grep -q PSQL_REACHED "$tmp/out"; then ok "bootstrap.sh still reaches psql with clean values"; else bad "bootstrap.sh clean run: rc=$rc"; fi

echo "== deploy/compose/backup/pr-pg-entrypoint.sh"
mkdir -p "$tmp/run-secrets"
printf 'sintetis-berkas-1\n' > "$tmp/run-secrets/pgbackrest_repo1_cipher_pass"
expect_refusal "pr-pg-entrypoint refuses env and file together" PGBACKREST_REPO1_CIPHER_PASS "sintetis-env-1" \
  env -i PATH="/usr/bin:/bin" SECRETS_DIR="$tmp/run-secrets" PGBACKREST_REPO1_CIPHER_PASS=sintetis-env-1 \
  sh "$repo/deploy/compose/backup/pr-pg-entrypoint.sh" postgres

echo "== deploy/compose/backup/drill/pr-drill.sh"
expect_refusal "pr-drill refuses env and file together" PGBACKREST_REPO1_CIPHER_PASS "sintetis-env-1" \
  env -i PATH="/usr/bin:/bin" DRILL_LABEL=arctiva.issue=ARC-1 REPO_VOLUME=v SECRETS_DIR="$tmp/run-secrets" \
  PGBACKREST_REPO1_CIPHER_PASS=sintetis-env-1 sh "$repo/deploy/compose/backup/drill/pr-drill.sh" checksum x

echo "== scripts/dev-env.sh"
command -v openssl >/dev/null 2>&1 || { echo "openssl not on PATH" >&2; exit 2; }
mkdir -p "$tmp/out-ok"
expect_refusal "dev-env refuses an output path inside the repository" "repositor" "" \
  sh "$here/dev-env.sh" gen "$repo/deploy/compose/env/dev-env-test-$$.env"
[ ! -e "$repo/deploy/compose/env/dev-env-test-$$.env" ] || { bad "dev-env created a file inside the repository"; rm -f "$repo/deploy/compose/env/dev-env-test-$$.env"; }
ln -s "$repo/deploy" "$tmp/link-into-repo"
expect_refusal "dev-env refuses a path that reaches the repository through a symlink" "repositor" "" \
  sh "$here/dev-env.sh" gen "$tmp/link-into-repo/compose/env/dev-env-test-$$.env"
[ ! -e "$repo/deploy/compose/env/dev-env-test-$$.env" ] || { bad "dev-env created a file through the symlink"; rm -f "$repo/deploy/compose/env/dev-env-test-$$.env"; }
expect_refusal "make target without OUT is refused" OUT "" make -s -C "$repo" dev-env
expect_refusal "make target with OUT inside the repository is refused" repositor "" \
  make -s -C "$repo" dev-env OUT="$repo/deploy/compose/env/make-test-$$.env"
if sh "$here/dev-env.sh" gen "$tmp/out-ok/dev.env" > /dev/null 2>&1 && [ -s "$tmp/out-ok/dev.env" ]; then
  ok "dev-env writes outside the repository"
else
  bad "dev-env gen outside the repository failed"
fi

# A write error must be fatal and must not leave a truncated file. `ulimit -f` makes writes beyond 1 block fail;
# SIGXFSZ is ignored so the write returns EFBIG instead of killing the shell.
rc=0
( ulimit -f 1; trap '' XFSZ; sh "$here/dev-env.sh" gen "$tmp/out-ok/full.env" ) > "$tmp/out" 2>&1 || rc=$?
if [ "$rc" -ne 0 ] && [ ! -e "$tmp/out-ok/full.env" ]; then ok "dev-env: write failure is fatal and removes the file (rc=$rc)"; else bad "dev-env: write failure rc=$rc, file left: $(ls "$tmp/out-ok")"; fi

# An interrupted run removes the partial file. The stub openssl signals the script itself, so the
# interruption point is deterministic: the signal is pending when the script is mid-write.
for sig in TERM INT; do
  mkdir -p "$tmp/stub-$sig"
  cat > "$tmp/stub-$sig/openssl" <<EOF
#!/bin/sh
if [ -s "$tmp/stub-$sig/pid" ]; then kill -$sig "\$(cat "$tmp/stub-$sig/pid")"; fi
case "\$1" in rand) echo 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff ;; esac
exit 0
EOF
  chmod +x "$tmp/stub-$sig/openssl"
  rm -f "$tmp/out-ok/sig.env"
  # The wrapper shell publishes its own pid (the script's pid after exec), then runs the script.
  ( PATH="$tmp/stub-$sig:$PATH" sh -c 'echo $$ > "$1"; exec sh "$2" gen "$3"' sh "$tmp/stub-$sig/pid" "$here/dev-env.sh" "$tmp/out-ok/sig.env" ) > "$tmp/out" 2>&1 || true
  if [ ! -e "$tmp/out-ok/sig.env" ]; then ok "dev-env: $sig leaves no partial file"; else bad "dev-env: $sig left a partial file"; fi
done

# The archive lane (BE-4) is off by default: random bucket credentials with no bucket would be a half-configured lane and
# the worker refuses to start. --arsip turns it on; the archive KEK is never regenerated silently from a secrets dir.
echo "== scripts/dev-env.sh: archive lane"
valor() { grep "^$2=" "$1" | cut -d= -f2-; } # valor <file> <VAR>
sh "$here/dev-env.sh" gen "$tmp/out-ok/tanpa-arsip.env" > /dev/null 2>&1 || bad "dev-env gen (no archive) failed"
tanpa=
for v in POOLROUTER_ARSIP_BUCKET POOLROUTER_ARSIP_ENDPOINT POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID POOLROUTER_ARSIP_JOB_SECRET_ACCESS_KEY POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID POOLROUTER_ARSIP_RESTORE_SECRET_ACCESS_KEY POOLROUTER_OBJSTORE_ROOT_ACCESS_KEY POOLROUTER_OBJSTORE_ROOT_SECRET_KEY POOLROUTER_ARSIP_KEK; do
  tanpa="$tanpa$(valor "$tmp/out-ok/tanpa-arsip.env" "$v")"
done
if [ -z "$tanpa" ]; then ok "dev-env gen leaves the POOLROUTER_ARSIP_* group empty by default"; else bad "dev-env gen filled the archive group without --arsip"; fi
sh "$here/dev-env.sh" gen "$tmp/out-ok/dengan-arsip.env" --arsip > /dev/null 2>&1 || bad "dev-env gen --arsip failed"
kek=$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_KEK)
if [ "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_BUCKET)" = poolrouter-arsip-dev ] && [ "${#kek}" -eq 64 ] \
   && [ -n "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID)" ] \
   && [ -n "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID)" ] \
   && [ -n "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_OBJSTORE_ROOT_ACCESS_KEY)" ] \
   && [ "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_JOB_ACCESS_KEY_ID)" != "$(valor "$tmp/out-ok/dengan-arsip.env" POOLROUTER_ARSIP_RESTORE_ACCESS_KEY_ID)" ]; then
  ok "dev-env gen --arsip fills the bucket group, two different bucket key pairs and a 64-hex KEK"
else
  bad "dev-env gen --arsip did not fill the group"
fi
# a secrets dir without the archive files: from-dir stays off; with --arsip it refuses to invent the KEK
mkdir -p "$tmp/sec-lama"
for b in db_password poolrouter_db_password redis_password rabbitmq_password poolrouter_nik_hmac_key poolrouter_idempotency_hmac_key; do
  printf 'sintetis-%s-0123456789abcdef\n' "$b" > "$tmp/sec-lama/$b"
done
printf '%s\n' 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef > "$tmp/sec-lama/poolrouter_kek"
openssl genpkey -algorithm ed25519 > "$tmp/sec-lama/poolrouter_jwt_signing_key" 2>/dev/null
if sh "$here/dev-env.sh" from-dir "$tmp/sec-lama" "$tmp/out-ok/lama.env" > "$tmp/out" 2>&1 && [ -z "$(valor "$tmp/out-ok/lama.env" POOLROUTER_ARSIP_KEK)" ]; then
  ok "dev-env from-dir without --arsip keeps the archive group empty"
else
  bad "dev-env from-dir without --arsip: $(head -n 3 "$tmp/out")"
fi
# first admin (ADR-0013): gen sets username admin and a random alphanumeric password of 15+ characters (the backend
# policy minimum); from-dir has no source file, so it leaves the pair empty instead of inventing a value
adm_u=$(valor "$tmp/out-ok/tanpa-arsip.env" POOLROUTER_BOOTSTRAP_ADMIN_USERNAME)
adm_p=$(valor "$tmp/out-ok/tanpa-arsip.env" POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD)
case $adm_p in *[!A-Za-z0-9]*) adm_p_ok=0 ;; *) [ "${#adm_p}" -ge 15 ] && adm_p_ok=1 || adm_p_ok=0 ;; esac
if [ "$adm_u" = admin ] && [ "$adm_p_ok" = 1 ] && ! grep -q 'GANTI-' "$tmp/out-ok/tanpa-arsip.env"; then
  ok "dev-env gen sets the first admin (username admin, random alphanumeric password >= 15 characters), no GANTI- left"
else
  bad "dev-env gen: first admin pair not set as expected"
fi
sh "$here/dev-env.sh" gen "$tmp/out-ok/admin2.env" > /dev/null 2>&1 || bad "dev-env gen (second run) failed"
if [ "$adm_p" != "$(valor "$tmp/out-ok/admin2.env" POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD)" ]; then ok "dev-env gen makes a new admin password on every run"; else bad "dev-env gen repeated the admin password"; fi
if [ -z "$(valor "$tmp/out-ok/lama.env" POOLROUTER_BOOTSTRAP_ADMIN_USERNAME)" ] && [ -z "$(valor "$tmp/out-ok/lama.env" POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD)" ] \
   && grep -q '^POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD=$' "$tmp/out-ok/lama.env"; then
  ok "dev-env from-dir leaves the first admin pair empty"
else
  bad "dev-env from-dir did not leave the first admin pair empty"
fi
expect_refusal "dev-env from-dir --arsip refuses to regenerate a missing KEK" POOLROUTER_ARSIP_KEK "" \
  sh "$here/dev-env.sh" from-dir "$tmp/sec-lama" "$tmp/out-ok/lama2.env" --arsip
[ ! -e "$tmp/out-ok/lama2.env" ] || bad "dev-env left a file after refusing the missing KEK"
if grep -q -F -- "--arsip-kek-baru" "$tmp/out"; then ok "the refusal names the explicit flag"; else bad "the refusal does not name --arsip-kek-baru"; fi
if sh "$here/dev-env.sh" from-dir "$tmp/sec-lama" "$tmp/out-ok/lama3.env" --arsip-kek-baru > /dev/null 2>&1 \
   && [ "$(valor "$tmp/out-ok/lama3.env" POOLROUTER_ARSIP_BUCKET)" = poolrouter-arsip-dev ] && [ -n "$(valor "$tmp/out-ok/lama3.env" POOLROUTER_ARSIP_KEK)" ]; then
  ok "dev-env from-dir --arsip-kek-baru creates the KEK when asked to"
else
  bad "dev-env from-dir --arsip-kek-baru failed"
fi
# a dir that does hold the archive files: dropping them silently is refused, --arsip carries the KEK over unchanged
printf '%s\n' fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 > "$tmp/sec-lama/poolrouter_arsip_kek"
expect_refusal "dev-env from-dir refuses to drop an archive KEK that is in the directory" poolrouter_arsip_kek "" \
  sh "$here/dev-env.sh" from-dir "$tmp/sec-lama" "$tmp/out-ok/lama4.env"
if sh "$here/dev-env.sh" from-dir "$tmp/sec-lama" "$tmp/out-ok/lama5.env" --arsip > /dev/null 2>&1 \
   && [ "$(valor "$tmp/out-ok/lama5.env" POOLROUTER_ARSIP_KEK)" = fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 ]; then
  ok "dev-env from-dir --arsip carries the existing KEK over unchanged"
else
  bad "dev-env from-dir --arsip did not carry the KEK over"
fi

echo "== deploy/compose/test/scan-secrets.sh"
scan="$repo/deploy/compose/test/scan-secrets.sh"
mkdir -p "$tmp/scan"
printf 'POOLROUTER_KEK=%s\nPOOLROUTER_DB_PASSWORD=%s\nPGBACKREST_REPO1_CIPHER_PASS=%s\nX_SECRET=%s\nPOOLROUTER_ADMIN_LOGIN_PASSWORD=platform_admin\nPOOLROUTER_REDIS_HOST=redis\n' \
  kekkekkek1234567 apiapiapi1234567 cipher1234567890 secret1234567890 > "$tmp/scan/env"
printf 'normal line\nplatform_admin is allowed\n' > "$tmp/scan/clean.log"
rc=0; sh "$scan" "$tmp/scan/env" "$tmp/scan/clean.log" > "$tmp/out" 2>&1 || rc=$?
if [ "$rc" -eq 0 ] && grep -q "4 " "$tmp/out"; then ok "scan: clean log passes, 4 values checked, admin login password excluded"; else bad "scan clean rc=$rc: $(cat "$tmp/out")"; fi
for v in kekkekkek1234567 apiapiapi1234567 cipher1234567890 secret1234567890; do
  printf 'leak: %s\n' "$v" > "$tmp/scan/leak.log"
  expect_refusal "scan: planted value $(printf %.3s "$v")... is caught" SECRET_BOCOR "$v" sh "$scan" "$tmp/scan/env" "$tmp/scan/leak.log"
done
printf 'POOLROUTER_REDIS_HOST=redis\nPOOLROUTER_ADMIN_LOGIN_PASSWORD=platform_admin\n' > "$tmp/scan/empty-env"
expect_refusal "scan: no secret values in the env file fails instead of passing" "tidak ada nilai secret" "" \
  sh "$scan" "$tmp/scan/empty-env" "$tmp/scan/clean.log"
mkdir -p "$tmp/scan/dir"
printf 'x\n' > "$tmp/scan/dir/a.log"; printf 'leak %s\n' kekkekkek1234567 > "$tmp/scan/dir/b.log"
expect_refusal "scan: a directory is scanned recursively" SECRET_BOCOR kekkekkek1234567 sh "$scan" "$tmp/scan/env" "$tmp/scan/dir"

if [ "$fails" -ne 0 ]; then echo "test-secret-sh: $fails case(s) failed" >&2; exit 1; fi
echo "test-secret-sh: all cases passed"
