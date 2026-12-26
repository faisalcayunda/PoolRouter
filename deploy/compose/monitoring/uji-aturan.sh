#!/bin/sh
# Uji aturan Prometheus di image yang sama dengan service `prometheus` (BE-2). Tanpa Prometheus
# terpasang di host: promtool dijalankan dari image yang di-pin digest di compose.yaml, jadi versinya
# tidak bisa menyimpang dari yang dipakai di Compose.
#
#   sh deploy/compose/monitoring/uji-aturan.sh            # CONTAINER_ENGINE default podman
#   CONTAINER_ENGINE=docker sh deploy/compose/monitoring/uji-aturan.sh
#
# Urutan: (1) kontrol negatif, berkas rusak harus ditolak dengan galat parse; (2) `promtool check config` (termasuk berkas
# aturan); (3) `promtool test rules` (menyala dan diam per alert). Exit 0 hanya bila semuanya lolos.
# CONTAINER_LABEL (arctiva.issue=ARC-<n>) diteruskan sebagai label container bila diisi.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
COMPOSE_YAML="$HERE/../compose.yaml"
ENGINE=${CONTAINER_ENGINE:-podman}
command -v "$ENGINE" >/dev/null 2>&1 || { echo "uji-aturan: '$ENGINE' tidak ada di PATH (set CONTAINER_ENGINE)" >&2; exit 127; }

IMAGE=$(sed -n 's/^    image: \(docker\.io\/prom\/prometheus:[^[:space:]]*\)$/\1/p' "$COMPOSE_YAML")
[ -n "$IMAGE" ] || { echo "uji-aturan: image prometheus tidak ditemukan di $COMPOSE_YAML" >&2; exit 1; }
case "$IMAGE" in *@sha256:*) ;; *) echo "uji-aturan: image prometheus tanpa digest: $IMAGE" >&2; exit 1 ;; esac

promtool() {
  # shellcheck disable=SC2086
  "$ENGINE" run --rm ${CONTAINER_LABEL:+--label "$CONTAINER_LABEL"} --network none \
    -v "$HERE":/etc/prometheus:ro --entrypoint promtool "$IMAGE" "$@"
}

echo "== 1. kontrol negatif: aturan rusak harus ditolak karena galat parse, bukan karena sebab lain =="
# Exit non-nol saja tidak cukup: berkas fixture yang hilang atau image yang gagal ditarik juga non-nol.
# Yang dicari adalah galat parse milik aturan ExprTidakValid di fixture.
if hasil=$(promtool check rules /etc/prometheus/fixtures/aturan-rusak.yml 2>&1); then
  echo "FAIL: promtool menerima aturan rusak; pemeriksaan tidak bermakna" >&2
  exit 1
fi
printf '%s\n' "$hasil" | grep -q 'ExprTidakValid.*could not parse expression.*parse error' || {
  echo "FAIL: promtool menolak fixture, tetapi bukan karena galat parse aturan ExprTidakValid:" >&2
  printf '%s\n' "$hasil" >&2
  exit 1
}
echo "  OK aturan rusak ditolak dengan galat parse"

echo "== 2. promtool check config (prometheus.yml dan aturan.yml) =="
promtool check config /etc/prometheus/prometheus.yml

echo "== 3. promtool test rules (aturan_uji.yml) =="
promtool test rules /etc/prometheus/aturan_uji.yml
echo "uji-aturan: LULUS"
