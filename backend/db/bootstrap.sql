-- Dev bootstrap for the PoolRouter database (ADR-0001 section 7.2, amendment of 2026-11-19: one account).
--
-- Only for the bundled dev/test PostgreSQL, where POSTGRES_USER is a superuser: create the ONE login the migrate job and
-- every component use, and hand the database to it. In staging and prod ORG Infra does the same by hand
-- (docs/runbook/deploy.md, "Serah terima database"); this script is not part of that path.
-- Idempotent: re-running rotates the password to the value in the environment.
--
-- Required psql variable: dbname. Required environment variables (read with \getenv, psql 15 or newer, so the password
-- never appears on a command line): POOLROUTER_DB_USER and POOLROUTER_DB_PASSWORD.

\set ON_ERROR_STOP on
\set QUIET on

\getenv db_user POOLROUTER_DB_USER
\getenv db_pw POOLROUTER_DB_PASSWORD

SELECT format('CREATE ROLE %I LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS', :'db_user')
 WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'db_user') \gexec
ALTER ROLE :"db_user" PASSWORD :'db_pw';

-- A NIK must not reach the server log through a statement parameter (ADR-0001 section 7.1, contract R-04). Both settings
-- are set as per-role defaults here, which works because this script runs as a superuser (log_parameter_max_length is
-- superuser-only, the _on_error variant is user-settable); on a managed server Infra sets both for the whole server.
ALTER ROLE :"db_user" SET log_parameter_max_length_on_error = 0;
ALTER ROLE :"db_user" SET log_parameter_max_length = 0;

-- The database (and with it the public schema, which PostgreSQL 15+ gives to the database owner) belongs to that login.
SELECT format('ALTER DATABASE %I OWNER TO %I', :'dbname', :'db_user') \gexec

-- Other logins on the same server get nothing: no CONNECT or TEMP on the database, no USAGE on schema public.
SELECT format('REVOKE ALL ON DATABASE %I FROM PUBLIC', :'dbname') \gexec
\connect :dbname
REVOKE ALL ON SCHEMA public FROM PUBLIC;
