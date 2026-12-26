#!/bin/sh
# Create or update the one PoolRouter database login and hand the database to it (dev only). Run as a PostgreSQL superuser.
#
#   POOLROUTER_DB_USER=poolrouter POOLROUTER_DB_PASSWORD=... \
#     PGHOST=... PGUSER=... PGPASSWORD=... sh backend/db/bootstrap.sh poolrouter
#
# Both variables are required. A value starting with GANTI- is the public template placeholder and is refused. Values are
# never printed or put on a command line: bootstrap.sql reads them with \getenv.
# Staging and prod do not use this script: BGN Infra creates the login and the database by hand (docs/runbook/deploy.md).
set -eu

dbname="${1:?usage: bootstrap.sh <database>}"

for var in POOLROUTER_DB_USER POOLROUTER_DB_PASSWORD; do
  eval "val=\${$var:-}"
  if [ -z "$val" ]; then
    echo "missing $var" >&2
    exit 2
  fi
  case $val in
    GANTI-*)
      echo "$var holds a template placeholder (GANTI-...): generate a real value (scripts/dev-env.sh gen)" >&2
      exit 2 ;;
  esac
done
unset val

here=$(cd "$(dirname "$0")" && pwd)
exec psql --no-psqlrc --quiet -v ON_ERROR_STOP=1 -v dbname="$dbname" -d postgres -f "$here/bootstrap.sql"
