#!/bin/sh
# compose-lint (V1): ADR-0001 Addendum A §5 (D3), §3.3, §7 (D6), §8 (V1). Kontrak env v1 §3 (owner).
#
# Dipanggil dari `make compose-lint`. Variabel dari Makefile:
#   COMPOSE_CMD   perintah compose lengkap, termasuk prefix env provider
#   COMPOSE_DIR   direktori file Compose (default deploy/compose)
#
# Urutan:
#   1. Self-test: setiap fixture pelanggaran HARUS gagal DENGAN label yang tertulis di baris
#      `# expect: <label>` fixture itu. Fixture hanya memuat satu pelanggaran, supaya aturan yang
#      mati ketahuan.
#   2. Render `compose config` untuk dev, staging, prod (semua profile) dari file env contoh.
#   3. Cek file sumber (YAML) dan setiap Containerfile dengan .dockerignore pasangannya.
#   4. Aturan alert Prometheus: `promtool check config` dan `promtool test rules` di image yang di-pin
#      compose.yaml (monitoring/uji-aturan.sh).
# Exit 0 hanya jika semua cek lolos.
set -eu

COMPOSE_DIR=${COMPOSE_DIR:-deploy/compose}
COMPOSE_CMD=${COMPOSE_CMD:?COMPOSE_CMD belum diisi (lewat make compose-lint)}
LINT_DIR="$COMPOSE_DIR/lint"
RENDER_DIR="$LINT_DIR/.render"
FAILS=0

# Service yang boleh memakai cap_add (kontrak B2). Daftar eksplisit, bukan pengecualian global.
CAP_ADD_ALLOWED="postgres redis"

fail() { echo "FAIL: $*" >&2; FAILS=$((FAILS + 1)); }

# Aturan YAML: label<TAB>regex ERE, dicocokkan per baris.
# volume-U-option: opsi `U` pada token volume, di posisi mana pun (`:U`, `:U,ro`, `:ro,U`, `:z,U`).
YAML_RULES='container_name	^[[:space:]]*container_name:
userns_mode	^[[:space:]]*userns_mode:
keep-id	keep-id
volume-U-option	:([^[:space:]"'"'"',]*,)*U([,"'"'"'[:space:]]|$)
idmap	:idmap
x-podman	x-podman
privileged	^[[:space:]]*privileged:[[:space:]]*true
devices	^[[:space:]]*devices:
network_mode_host	network_mode:[[:space:]]*host
ipc_host	ipc:[[:space:]]*host
pid_host	pid:[[:space:]]*host
links	^[[:space:]]*links:
extra_hosts	^[[:space:]]*extra_hosts:|host\.docker\.internal|host\.containers\.internal|host-gateway
platform	^[[:space:]]*platform:
develop	^[[:space:]]*develop:
watch	^[[:space:]]*watch:
include	^include:|^[[:space:]]+include:
extends	^[[:space:]]*extends:
env_file	^[[:space:]]*env_file:
swarm_deploy	^[[:space:]]*(mode|placement|update_config|rollback_config):
image_latest	image:.*:latest([[:space:]"'"'"'@]|$)'

# Cek satu file YAML atau hasil render. Argumen: file, lalu mode (source|dev|staging|prod).
check_yaml() {
  file=$1; mode=$2
  echo "$YAML_RULES" | while IFS='	' read -r label re; do
    [ -n "$label" ] || continue
    if grep -nE -- "$re" "$file" >/dev/null 2>&1; then
      echo "pelanggaran [$label] di $file: $(grep -nE -- "$re" "$file" | head -n 1)" >&2
      echo x >> "$RENDER_DIR/.violations"
    fi
  done
  # Driver logging selain json-file (ADR-0001 Addendum §5).
  if grep -nE '^[[:space:]]*driver:' "$file" | grep -v 'json-file' | grep -q .; then
    echo "pelanggaran [logging-driver] di $file" >&2; echo x >> "$RENDER_DIR/.violations"
  fi
  # Image wajib berdigest di semua mode (§3.3, D6). Source: image dari variabel (${...}) diperiksa
  # saat render. Dev: image lokal `localhost/` diizinkan (build lokal). Staging dan prod: tidak.
  case "$mode" in
    source) bad=$(grep -nE '^[[:space:]]*image:' "$file" | grep -vE '@sha256:[0-9a-f]{64}' | grep -v '\${' || true) ;;
    dev)    bad=$(grep -nE '^[[:space:]]*image:' "$file" | grep -vE '@sha256:[0-9a-f]{64}' | grep -v 'localhost/' || true) ;;
    *)      bad=$(grep -nE '^[[:space:]]*image:' "$file" | grep -vE '@sha256:[0-9a-f]{64}' || true) ;;
  esac
  if [ -n "$bad" ]; then
    echo "pelanggaran [image-tanpa-digest] di $file: $(echo "$bad" | head -n 1)" >&2; echo x >> "$RENDER_DIR/.violations"
  fi
  case "$mode" in
    staging|prod)
      if grep -nE '^[[:space:]]*build:' "$file" | grep -q .; then
        echo "pelanggaran [build-di-$mode] di $file" >&2; echo x >> "$RENDER_DIR/.violations"
      fi
      ;;
  esac
  if [ "$mode" = prod ]; then
    if grep -nE 'mock-dukcapil|POOLROUTER_SEED_SYNTHETIC' "$file" | grep -q .; then
      echo "pelanggaran [mock-atau-seed-di-prod] di $file" >&2; echo x >> "$RENDER_DIR/.violations"
    fi
  fi
  # Aturan per service (source dan render): cap_add hanya untuk CAP_ADD_ALLOWED (kontrak env v1 §1.5, V1, ADR-0013).
  # Satu akun database untuk semua service, jadi tidak ada lagi aturan "password owner hanya untuk migrate".
  # Hanya mode source: kunci secret (nama berakhir PASSWORD, _PASS,
  # SECRET, _KEK, _KEY atau REDISCLI_AUTH) wajib berisi `${...}` tanpa nilai bawaan: bukan literal, bukan
  # `${X:-literal}` atau `${X-literal}` (default kosong `${X:-}` boleh), di bentuk blok `KUNCI: nilai`,
  # daftar `- KUNCI=nilai`, dan flow `{KUNCI: nilai}`. Hasil render memang berisi nilai, jadi dilewati.
  # Kunci `<NAMA>_FILE` bukan secret (isinya path) dan tidak cocok. `env_file:` dilarang oleh aturan YAML di atas.
  awk -v allow="$CAP_ADD_ALLOWED" -v mode="$mode" '
    function cek(key, val, bentuk) {
      sub(/^[\047"]/, "", val)
      if (val ~ /^\$\{[A-Za-z0-9_]+:?[-=][^}]/) print "secret-default-" key
      else if (val != "" && val !~ /^\$\{/ && val !~ /^#/) print "secret-" bentuk "literal-" key
    }
    /^[^[:space:]#]/ { insvc = ($0 ~ /^services:/); next }
    mode == "source" && match($0, /^[[:space:]]+[A-Z0-9_]*(PASSWORD|_PASS|SECRET|_KEK|_KEY|REDISCLI_AUTH):/) {
      key = substr($0, 1, RLENGTH - 1); sub(/^[[:space:]]+/, "", key)
      # POOLROUTER_ADMIN_LOGIN_PASSWORD (semua, platform_admin, mati) bukan secret.
      if (key == "POOLROUTER_ADMIN_LOGIN_PASSWORD") next
      val = substr($0, RLENGTH + 1); sub(/^[[:space:]]+/, "", val)
      cek(key, val, "")
    }
    mode == "source" && match($0, /^[[:space:]]*-[[:space:]]+[\047"]?[A-Z0-9_]*(PASSWORD|_PASS|SECRET|_KEK|_KEY|REDISCLI_AUTH)=/) {
      key = substr($0, 1, RLENGTH - 1); sub(/^[[:space:]]*-[[:space:]]+[\047"]?/, "", key)
      if (key != "POOLROUTER_ADMIN_LOGIN_PASSWORD") cek(key, substr($0, RLENGTH + 1), "list-")
    }
    mode == "source" && $0 ~ /[{,][[:space:]]*[\047"]?[A-Z0-9_]*(PASSWORD|_PASS|SECRET|_KEK|_KEY|REDISCLI_AUTH)[\047"]?:/ {
      rest = $0
      while (match(rest, /[{,][[:space:]]*[\047"]?[A-Z0-9_]*(PASSWORD|_PASS|SECRET|_KEK|_KEY|REDISCLI_AUTH)[\047"]?:[[:space:]]*/)) {
        key = substr(rest, RSTART, RLENGTH)
        # `${KUNCI:?...}` di bentuk blok bukan flow mapping: `{` yang didahului `$` dilewati.
        awal = (RSTART > 1) ? substr(rest, RSTART - 1, 1) : ""
        sub(/^[{,][[:space:]]*[\047"]?/, "", key); sub(/[\047"]?:[[:space:]]*$/, "", key)
        dolar = (awal == "$" && substr(rest, RSTART, 1) == "{")
        rest = substr(rest, RSTART + RLENGTH)
        if (dolar) continue
        if (key == "POOLROUTER_ADMIN_LOGIN_PASSWORD") continue
        r = rest; sub(/^[\047"]/, "", r)
        if (r ~ /^\$\{[A-Za-z0-9_]+:?[-=][^}]/) print "secret-default-" key
        else if (r !~ /^(\$\{|[,}]|$)/) print "secret-flow-literal-" key
      }
    }
    insvc && /^  [A-Za-z0-9_-]+:[[:space:]]*$/ { svc = $0; sub(/^  /, "", svc); sub(/:.*/, "", svc); next }
    insvc && /^    cap_add:/ && index(" " allow " ", " " svc " ") == 0 { print "cap_add-di-" svc }
  ' "$file" > "$RENDER_DIR/.svc" || true
  if [ -s "$RENDER_DIR/.svc" ]; then
    while read -r hit; do echo "pelanggaran [service] di $file: $hit" >&2; done < "$RENDER_DIR/.svc"
    echo x >> "$RENDER_DIR/.violations"
  fi
}

# Aturan Containerfile (ADR-0001 Addendum §3.3). Argumen: file.
check_containerfile() {
  file=$1
  bad=$(awk '
    BEGIN { last_user = "" }
    /^[[:space:]]*#[[:space:]]*syntax=/ { print "syntax-directive " NR }
    /^[[:space:]]*HEALTHCHECK/ { print "healthcheck " NR }
    /^[[:space:]]*SHELL/ { print "shell " NR }
    /^[[:space:]]*ONBUILD/ { print "onbuild " NR }
    /^[[:space:]]*COPY[[:space:]]/ && /--(link|parents|exclude)/ { print "copy-buildkit-flag " NR }
    /^[[:space:]]*ADD[[:space:]]+(https?:\/\/|git@)/ { print "add-remote " NR }
    /^[[:space:]]*RUN[[:space:]]+--(network|security)/ { print "run-buildkit-flag " NR }
    /^[[:space:]]*(RUN|COPY).*<</ { print "heredoc " NR }
    /^[[:space:]]*FROM[[:space:]]/ {
      i = 2; while (i <= NF && $i ~ /^--/) i++   # lewati flag seperti --platform=
      img = $i; alias_ = ""
      if (toupper($(i + 1)) == "AS") alias_ = $(i + 2)
      if (img != "scratch" && index(img, "@sha256:") == 0 && !(img in stages)) print "from-tanpa-digest " NR
      if (alias_ != "") stages[alias_] = 1
    }
    /^[[:space:]]*USER[[:space:]]/ { last_user = $2 }
    END {
      if (last_user != "10001:10001") print "user-akhir-bukan-10001:10001 (" last_user ")"
    }
  ' "$file")
  if [ -n "$bad" ]; then
    echo "pelanggaran Containerfile di $file:" >&2
    echo "$bad" | sed 's/^/  /' >&2
    echo x >> "$RENDER_DIR/.violations"
  fi
  dockerignore="$(dirname "$file")/.dockerignore"
  if [ ! -f "$dockerignore" ]; then
    echo "pelanggaran [dockerignore-hilang] untuk $file" >&2; echo x >> "$RENDER_DIR/.violations"
  fi
}

# Template env staging dan prod: kunci secret SENGAJA kosong (ADR-0013). Nilai berawalan `GANTI-` atau nilai apa
# pun yang terbit di repo bisa lolos sebagai kata sandi sungguhan bila operator lupa menggantinya; kosong membuat
# `${X:?}` menolak render dan backend menolak start. Dev dikecualikan: itu templat untuk `scripts/dev-env.sh gen`.
# Argumen: file, mode (tidak dipakai; ada supaya self-test memanggil semua cek dengan bentuk yang sama).
check_env_example() {
  file=$1
  awk '
    /^[A-Z0-9_]*(PASSWORD|_PASS|SECRET|KEK|_KEY)=/ {
      key = $0; sub(/=.*/, "", key)
      if (key == "POOLROUTER_ADMIN_LOGIN_PASSWORD") next
      if (substr($0, length(key) + 2) != "") print "example-secret-diisi-" key
    }' "$file" > "$RENDER_DIR/.ex" || true
  if [ -s "$RENDER_DIR/.ex" ]; then
    while read -r hit; do echo "pelanggaran [env-example] di $file: $hit (kosongkan; isi di host lewat scripts/dev-env.sh gen)" >&2; done < "$RENDER_DIR/.ex"
    echo x >> "$RENDER_DIR/.violations"
  fi
}

# example.env di akar repo = header + salinan persis deploy/compose/env/dev.env.example (sumber tunggal). Penanda baris
# `# ===== ISI SALINAN` memisahkan header dari salinan. Argumen: file example.env, file sumber.
check_example_env_sync() {
  ex=$1; src=$2
  if ! grep -q '^# ===== ISI SALINAN' "$ex"; then
    echo "pelanggaran [example-env-sinkron] di $ex: penanda '# ===== ISI SALINAN' hilang" >&2; echo x >> "$RENDER_DIR/.violations"; return
  fi
  sed '1,/^# ===== ISI SALINAN/d' "$ex" > "$RENDER_DIR/.ex-salinan"
  if ! cmp -s "$RENDER_DIR/.ex-salinan" "$src"; then
    echo "pelanggaran [example-env-sinkron] di $ex: isinya berbeda dari $src (regenerasi: sed '/^# ===== ISI SALINAN/q' $ex > $ex.tmp && cat $src >> $ex.tmp && mv $ex.tmp $ex)" >&2
    echo x >> "$RENDER_DIR/.violations"
  fi
}

violations() { [ -f "$RENDER_DIR/.violations" ] && wc -l < "$RENDER_DIR/.violations" | tr -d ' ' || echo 0; }
reset_violations() { rm -f "$RENDER_DIR/.violations"; }

# Self-test: fixture pelanggaran harus gagal dengan label `# expect:` miliknya.
# Argumen: file, mode, nama fungsi cek.
expect_fail() {
  f=$1; mode=$2; fn=$3
  exp=$(sed -n 's/^# expect: //p' "$f" | head -n 1)
  [ -n "$exp" ] || { fail "fixture $f tidak punya baris '# expect:'"; return; }
  msg=$($fn "$f" "$mode" 2>&1 || true)
  case "$msg" in
    *"$exp"*) echo "  OK terdeteksi [$exp]: $f" ;;
    *) fail "fixture $f tidak memicu '$exp' (linter tidak mendeteksi)" ;;
  esac
}

mkdir -p "$RENDER_DIR"
reset_violations

echo "== 1. self-test: setiap fixture pelanggaran harus gagal dengan labelnya =="
for f in "$LINT_DIR"/fixtures/bad-*.yaml; do expect_fail "$f" source check_yaml; done
for f in "$LINT_DIR"/fixtures/render-bad-*.yaml; do expect_fail "$f" prod check_yaml; done
for f in "$LINT_DIR"/fixtures/bad-env-*.env; do expect_fail "$f" "" check_env_example; done
for f in "$LINT_DIR"/fixtures/containerfile/bad-*.Containerfile; do expect_fail "$f" "" check_containerfile; done
# Self-test drift example.env: salinan yang berubah satu baris harus terdeteksi, yang identik harus lolos.
{ sed '/^# ===== ISI SALINAN/q' example.env; cat "$COMPOSE_DIR/env/dev.env.example"; echo "POOLROUTER_DRIFT=1"; } > "$RENDER_DIR/drift.env"
msg=$(check_example_env_sync "$RENDER_DIR/drift.env" "$COMPOSE_DIR/env/dev.env.example" 2>&1 || true)
case "$msg" in *"[example-env-sinkron]"*) echo "  OK terdeteksi [example-env-sinkron]: salinan yang menyimpang" ;; *) fail "drift example.env tidak terdeteksi" ;; esac
rm -f "$RENDER_DIR/drift.env"
reset_violations
# Kontrol negatif: fixture bersih harus lolos.
msg=$(check_containerfile "$LINT_DIR/fixtures/containerfile/good.Containerfile" 2>&1 || true)
[ -z "$msg" ] && echo "  OK fixture bersih lolos" || fail "fixture good.Containerfile gagal: $msg"
# Kontrol negatif: bentuk secret yang sah harus lolos (nilai bawaan kosong dan `:?` boleh).
msg=$(check_yaml "$LINT_DIR/fixtures/good-secret-forms.yaml" source 2>&1 || true)
[ -z "$msg" ] && echo "  OK fixture bentuk secret yang sah lolos" || fail "fixture good-secret-forms.yaml gagal: $msg"
reset_violations

echo "== 2. render compose config (dev, staging, prod; semua profile) =="
for env in dev staging prod; do
  out="$RENDER_DIR/$env.yaml"
  # Stdout saja yang disimpan; banner provider ada di stderr.
  # Templat staging dan prod menyimpan secret KOSONG, sedangkan `${X:?}` menolak nilai kosong. Untuk render saja,
  # baris secret yang kosong diisi nilai sekali pakai di .render (di-gitignore, dihapus sesudahnya); templatnya
  # sendiri diperiksa di langkah 3 (check_env_example).
  envf="$RENDER_DIR/$env.render.env"
  sed -E 's/^([A-Z0-9_]*(PASSWORD|_PASS|SECRET|KEK|_KEY|_KEY_ID))=$/\1=lint-render-sekali-pakai/' "$COMPOSE_DIR/env/$env.env.example" > "$envf"
  rc_render=0
  eval "$COMPOSE_CMD -p lint-$env -f $COMPOSE_DIR/compose.yaml -f $COMPOSE_DIR/compose.$env.yaml --env-file $envf --profile '*' config" > "$out" 2>"$RENDER_DIR/$env.err" || rc_render=$?
  rm -f "$envf"
  if [ "$rc_render" -ne 0 ]; then
    fail "compose config gagal untuk $env (lihat $RENDER_DIR/$env.err)"; continue
  fi
  check_yaml "$out" "$env"
  echo "  render $env: $(grep -c '^  [a-z0-9-]*:$' "$out") service, cek selesai"
done

# Dev dengan jalur arsip MATI (templat dev memang mengosongkan semua POOLROUTER_ARSIP_* dan POOLROUTER_OBJSTORE_*): compose
# menginterpolasi seluruh file walau profil `objstore` tidak aktif, jadi `${X:?}` di service objstore menggagalkan
# `make compose-config` pada env dev biasa. Render di atas mengisi *_KEY dan *_KEY_ID, jadi tidak menangkapnya. Kunci
# lain tetap diisi; hanya kedua keluarga itu yang dipaksa kosong.
envf="$RENDER_DIR/dev-arsip-mati.render.env"
sed -E -e 's/^([A-Z0-9_]*(PASSWORD|_PASS|SECRET|KEK|_KEY|_KEY_ID))=$/\1=lint-render-sekali-pakai/' \
  -e 's/^(POOLROUTER_(ARSIP|OBJSTORE)_[A-Z0-9_]*)=.*/\1=/' "$COMPOSE_DIR/env/dev.env.example" > "$envf"
rc_render=0
eval "$COMPOSE_CMD -p lint-dev-arsip-mati -f $COMPOSE_DIR/compose.yaml -f $COMPOSE_DIR/compose.dev.yaml --env-file $envf --profile '*' config" > "$RENDER_DIR/dev-arsip-mati.yaml" 2>"$RENDER_DIR/dev-arsip-mati.err" || rc_render=$?
rm -f "$envf"
if [ "$rc_render" -ne 0 ]; then
  fail "compose config dev dengan jalur arsip mati gagal (lihat $RENDER_DIR/dev-arsip-mati.err)"
else
  echo "  render dev (jalur arsip mati): ok"
fi

echo "== 3. file sumber dan Containerfile =="
for f in "$COMPOSE_DIR"/compose*.yaml; do check_yaml "$f" source; done
for f in "$COMPOSE_DIR"/env/staging.env.example "$COMPOSE_DIR"/env/prod.env.example; do check_env_example "$f"; done
check_example_env_sync example.env "$COMPOSE_DIR/env/dev.env.example"
find . \( -path ./.git -o -path ./.claude \) -prune -o \( -name Containerfile -o -name '*.Containerfile' \) -print \
  | grep -v "^./$LINT_DIR/fixtures" | while read -r cf; do
    check_containerfile "$cf"
  done

echo "== 4. aturan alert Prometheus (promtool check dan test, BE-2) =="
# Engine: CONTAINER_ENGINE bila make menerimanya dari baris perintah, jika tidak kata sebelum `compose` di COMPOSE_CMD.
ENGINE=${CONTAINER_ENGINE:-$(echo "$COMPOSE_CMD" | awk '{print $(NF-1)}')}
if ! CONTAINER_ENGINE="$ENGINE" sh "$COMPOSE_DIR/monitoring/uji-aturan.sh"; then
  fail "uji aturan Prometheus gagal (deploy/compose/monitoring/uji-aturan.sh)"
fi

rc=$(violations)
reset_violations
if [ "$rc" -gt 0 ] || [ "$FAILS" -gt 0 ]; then
  echo "compose-lint: GAGAL ($rc pelanggaran, $FAILS kegagalan self-test)"
  exit 1
fi
echo "compose-lint: LULUS"
