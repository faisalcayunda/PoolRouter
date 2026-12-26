# Desain kontrak OpenAPI PoolRouter F0 (downstream dan admin)

Pemilik: Flik. Issue: SHAA-175 (induk SHAA-162).

> **Kepala dokumen: yang berlaku adalah YAML.** `downstream-api.yaml` dan
> `admin-api.yaml` dibangkitkan dari kode (`openapi-gen`) dan diperiksa
> `make openapi-check`. Dokumen ini catatan desain dan riwayat keputusan; bila
> ada pertentangan, YAML dan ADR yang menang, bukan tabel di sini. Keputusan
> review desain sudah ditutup: B-1/F-1 (mode ditentukan path, `upstream_pool_ids`,
> `nama`, `prioritas` hanya baca), F-2 (`ttl_antrean_detik`), F-3 (peran PA/OP
> pada quota tracker, read-only), F-5, F-6, dan U-1…U-11 (lihat §7).

## 0. Acuan yang dipakai

Body issue SHAA-175 masih menyebut data contract v0.7.7 dan ADR-0001 rev 11. Dokumen ini memakai versi yang lebih baru, berdasarkan perubahan acuan yang tertulis di body issue yang sama (bagian "Perubahan acuan: data contract v0.7.10 dan ADR-0001 rev 15", Fitcher, 2026-11-03, SHAA-218):

| Acuan | Versi dipakai | Sumber yang membuatnya berlaku |
|---|---|---|
| ADR-0001 | **rev 15** | Final Shu, lampiran SHAA-218 komentar `01a19ffd…`; sudah ada di repo (`docs/adr/0001-arsitektur-poolrouter.md`, commit `8904199`). Menggantikan rev 11 sampai 14 dan melipat errata E-1…E-4 serta keputusan SHAA-200 (502 `retries_exhausted` untuk sync) |
| Data contract | **v0.7.10** | Final Klaus, lampiran SHAA-218 komentar `01a1a000-8767…`. Menggantikan v0.7.7 sampai v0.7.9. Menurut body issue, v0.7.10 menyatukan cabang v0.7.8 tanpa kode HTTP, nilai status, `cancel_reason`, `failure_reason`, atau kolom baru dibanding v0.7.9. Perubahan v0.7.8→v0.7.10 yang menyentuh kontrak ini: sync `retries_exhausted` (§3.2.5) dan K-20 (§3.2.6). Saya tidak membandingkan v0.7.7 dengan v0.7.10 baris per baris. Rujukan "v0.7.7/v0.7.8/v0.7.9 §…" tetap sah. v0.8.0 ditarik |
| ADR-0003 | **rev 5** (§3.6 dan §3.6f) + **Addendum A rev 2** (i18n) | Body issue: "Perubahan scope A-01" (SHAA-196) dan "Tambahan i18n Web UI" (SHAA-214). **Catatan:** `docs/adr/0003-stack-web-ui.md` di repo masih rev 4; rev 5 dan Addendum A ada di lampiran SHAA-196 dan SHAA-214, belum masuk repo |
| ADR-0002 | rev 5 (D6) | Body issue; ADR-0002 di repo belum diperiksa ulang untuk dokumen ini |
| ADR-0004 | rev 4 | Metode `utoipa` 6.0 + `utoipa-axum` 0.3 (code-first), disetujui Shu |
| BRD/US | **v0.17** (§7) | Body issue (SHAA-188) |
| UX v0.3, handoff spec UI v0.2/v0.3 | tidak dibaca ulang untuk dokumen ini | Kesesuaian dengan layar UI dicek Fitcher saat review |

Aturan benturan dari body issue: bila PRD v0.4.7 dan ADR-0001 rev 11 berbeda soal nilai teknis, ADR-0001 berlaku; di dalam ADR-0001 rev 15, bagian 9 mengalahkan bila contract dan ADR berbeda.

Penanda kolom **Sumber** di bawah: **S** = tertulis di acuan (dengan rujukan), **U** = usulan saya yang tidak ditetapkan acuan manapun dan perlu keputusan di review (daftar di §7).

## 1. Aturan lintas operasi

| Aturan | Isi | Sumber |
|---|---|---|
| Versi dan prefix | Downstream `/v1/…`, admin `/admin/v1/…`. Setelah SHAA-175 selesai, perubahan breaking di `downstream-api.yaml` dilarang tanpa versi API baru dan keputusan Shu | Body issue |
| Format error | Semua 4xx/5xx di kedua API: `application/problem+json` RFC 9457 dengan `status`, `title` (reason phrase HTTP dari `status`), `code`, `detail` (satu kalimat Inggris tanpa nilai input, NIK, atau secret), dan anggota ekstensi bila relevan (`errors`, `request_id`, `current_status` (downstream; `status_api` tidak ada lagi), dan `object_kind` serta `withheld_name_count` pada API downstream, yang di API admin tetap `jenis_objek` dan `jumlah_nama_tidak_cocok`; token endpoint menambah `error` RFC 6749). Tidak ada anggota `type` (tiadanya berarti `about:blank`, RFC 9457 §4.2.1) dan tidak ada `kode`. Semua nilai `code` berbahasa Inggris (`validation_error`, `sync_timeout`, `service_unavailable`, dan seterusnya; daftar di `docs/masalah.md`). Keputusan owner 2026-11-16: belum ada produksi, `type` diganti `about:blank`. **Keputusan owner 2026-11-20 (kedua API, tanpa dukungan nama lama):** `type` dihapus karena situs dokumentasi hanya ada di staging sehingga URL dokumen tidak bisa diandalkan; `kode` diganti nama `code` dan semua nilainya diterjemahkan ke Inggris; `detail` selalu ada. Ini perubahan breaking yang disengaja di kedua kontrak (belum ada produksi): `oasdiff-breaking` menandainya terhadap baseline lama, dan aturan "tanpa perubahan breaking" di baris Versi tidak berlaku untuk perubahan ini. `failure_reason` dan `cancel_reason` pada polling dan webhook memakai nama Inggris yang sama (nilai yang tersimpan di database tidak berubah; satu fungsi pemetaan di `core::status_api`). Webhook bukan body problem dan tidak memuat objek problem | R-10, ADR-0001 §5a.7 |
| Error 422 | `errors: [{loc, type, msg, ctx?}]` di kedua API, mengikuti galat Pydantic v2 tanpa `input`. `loc` array lokasi (`["input", "NIK"]`, `["metadata", "tujuan"]`, admin `["parameters", 0, "rule", "pola"]`); `type` bergaya Pydantic (`missing`, `extra_forbidden`, `string_type`, `string_pattern_mismatch`, `date_format`, `enum`, `string_too_short`, `string_too_long`, `value_error`) ditambah jenis khusus admin (`already_exists`, `client_required`, `expired`, `not_allowed`, `out_of_range`, `template_unbalanced`, dan seterusnya); `msg` kalimat Inggris; `ctx` hanya nilai konfigurasi aman (`min_length`, `max_length`, `expected`, `format`, admin `limit`, `line`, `column`, `name`). Tidak ada nilai input dan tidak ada pola regex. `msg` bawaan dapat digantikan `message` yang diatur administrator pada aturan parameter provider (hanya untuk pelanggaran aturan: `string_pattern_mismatch`, `date_format`, `enum`, `string_too_short`, `string_too_long`). 409 keadaan admin (`sso_state_conflict`, `user_state_conflict`) membawa satu item `errors` ber-`loc` kosong yang `type`-nya menyebut sub-kasus | Addendum A §6.1; ADR-0002 D6 |
| Respons 429 | Selalu `Retry-After` (detik bulat, naik, minimal 1) dan `code` dari `RateLimitKode`. `too_many_rejections` hanya memuat `status`, `title`, `code`, `detail` | ADR-0001 §5a.7; contract L-05 |
| `Cache-Control: no-store` | Pada **semua** respons kedua API, termasuk error dan 204. Dipasang satu layer di akar router, jadi spec mendeklarasikannya sebagai header respons komponen yang dirujuk semua operasi | R-16, ADR-0001 §5a.8 |
| `Idempotency-Key` | Hanya `enqueueAsync`. Opsional, 1 sampai 128 karakter ASCII yang tampak tanpa spasi (0x21 sampai 0x7E, sama dengan CHECK kolom `request.idempotency_key`), tanpa data pribadi. Dipakai sync → 400 | ADR-0001 §4.1 |
| Tipe | `request_id` = `queue_id` = UUIDv7; waktu `date-time` UTC | ADR-0001 §4.1 |
| Input ketat | Body request `additionalProperties: false` di level amplop. Isi `input` dicocokkan runtime dengan kontrak input endpoint (OpenAPI statis tidak bisa mengekspresikannya): nama persis, field tak dikenal → 422, kunci JSON ganda dan JSON tidak valid → 400 | ADR-0002 rev 5 D6; US-03 |
| Skema keamanan downstream | `oauth2` clientCredentials (`tokenUrl: /v1/oauth/token`, TTL 15 menit, tanpa refresh token) dan `apiKey` di header. **Nama header API key tidak ditetapkan acuan**; usulan `X-API-Key` (U-2) | R-05, ADR-0001 §5a.5 |
| Skema keamanan admin | Cookie `__Host-pr_session` (`HttpOnly; Secure; SameSite=Strict`). Method selain GET/HEAD memeriksa `Origin` = `${POOLROUTER_UI_ORIGIN}` dan `Sec-Fetch-Site`; gagal → 403 | ADR-0003 rev 5 §3.6 |

### 1.1 Daftar `code` (enum terpisah per dokumen, D-2)

`ProblemKode` **dipisah per dokumen** supaya menambah satu kode khusus admin tidak
mengubah enum respons eksternal (yang akan ditandai oasdiff dan memaksa versi API
baru). `docs/masalah.md` tetap **satu dokumen gabungan** berisi semua anchor.
Kode baru selalu butuh perubahan enum dokumennya **dan** `masalah.md` sekaligus.

- `ProblemCode` (16, `downstream-api.yaml`): `unauthenticated`, `token_rate_limited`, `validation_error`, `invalid_metadata`, `idempotency_key_unsupported`, `idempotency_key_conflict`, `quota_exhausted`, `sync_share_exhausted`, `too_many_rejections`, `object_inactive` (+ `jenis_objek` ∈ `endpoint|downstream_pool|upstream_pool|provider`), `cannot_cancel`, `service_unavailable`, `retries_exhausted`, `provider_error`, `sync_timeout`, `not_found`.
- `ProblemKodeAdmin` (26, `admin-api.yaml`; `hmac_key_unavailable` dan `active_restore_limit_reached` ditambah BE-4): `validation_error`, `unauthenticated`, `not_found`, `service_unavailable`, `invalid_credentials`, `login_rate_limited`, `invalid_origin`, `forbidden`, `nik_search_forbidden`, `secret_in_use`, `credential_revoked`, `credential_limit_reached`, `webhook_domain_not_allowed`, `webhook_not_https`, `required_metadata_missing`, `export_too_large`, `reauthentication_failed`, `mfa_required`, `mfa_state_conflict`, `sso_state_conflict`, `password_change_required`, `user_state_conflict`, `self_action_forbidden`, `last_admin`, `hmac_key_unavailable`, `active_restore_limit_reached`.

`ValidationErrorItem` tidak memuat `posisi`; `ValidasiErrorAdmin` memuatnya
(Addendum A §6.1). Uji `masalah_anchors` menjaga gabungan kedua enum == anchor
`masalah.md`, dan setiap dokumen ⊆ anchor.

### 1.2 Pemetaan nama lama ke nama Inggris (keputusan owner 2026-11-20)

Satu sumber kebenaran: nama wire ada di enum Rust (`ProblemCode`, `ProblemKodeAdmin`, `FailureReason`, `CancelReason`) dan di `tipe_dari_kode` (`api/problem.rs`) untuk jenis galat per field. Nama lama hanya tersisa sebagai pengenal internal Rust dan nilai yang tersimpan di database.

**`code` (kedua API) dan nama API untuk `failure_reason`/`cancel_reason`**

| Nama lama (internal, database) | Nama wire |
|---|---|
| `tidak_terautentikasi` | `unauthenticated` |
| `token_dibatasi` | `token_rate_limited` |
| `validasi_gagal` | `validation_error` |
| `metadata_tidak_valid` | `invalid_metadata` |
| `idempotency_key_tidak_didukung` | `idempotency_key_unsupported` |
| `idempotency_key_konflik` | `idempotency_key_conflict` |
| `kuota_habis` | `quota_exhausted` |
| `porsi_sync_habis` | `sync_share_exhausted` |
| `penolakan_berlebih` | `too_many_rejections` |
| `objek_nonaktif` | `object_inactive` |
| `tidak_bisa_dibatalkan` | `cannot_cancel` |
| `layanan_tidak_tersedia` | `service_unavailable` |
| `retry_habis` | `retries_exhausted` |
| `provider_error_permanen` | `provider_error` |
| `timeout_sync` | `sync_timeout` |
| `tidak_ditemukan` | `not_found` |
| `kredensial_salah` | `invalid_credentials` |
| `login_dibatasi` | `login_rate_limited` |
| `origin_tidak_valid` | `invalid_origin` |
| `akses_ditolak` | `forbidden` |
| `pencarian_nik_dilarang` | `nik_search_forbidden` |
| `secret_dipakai` | `secret_in_use` |
| `kredensial_dicabut` | `credential_revoked` |
| `batas_kredensial` | `credential_limit_reached` |
| `webhook_domain_tidak_diizinkan` | `webhook_domain_not_allowed` |
| `webhook_tidak_https` | `webhook_not_https` |
| `metadata_wajib_hilang` | `required_metadata_missing` |
| `ekspor_terlalu_besar` | `export_too_large` |
| `reautentikasi_gagal` | `reauthentication_failed` |
| `mfa_diperlukan` | `mfa_required` |
| `mfa_keadaan_tidak_cocok` | `mfa_state_conflict` |
| `sso_keadaan_tidak_cocok` | `sso_state_conflict` |
| `ganti_password_diperlukan` | `password_change_required` |
| `pengguna_keadaan_tidak_cocok` | `user_state_conflict` |
| `aksi_diri_sendiri_dilarang` | `self_action_forbidden` |
| `admin_terakhir` | `last_admin` |
| `kunci_hmac_tidak_tersedia` | `hmac_key_unavailable` |
| `batas_restore_aktif` | `active_restore_limit_reached` |
| `dibatalkan_client` (`cancel_reason`) | `cancelled_by_client` |
| `client_nonaktif` (`cancel_reason`) | `client_inactive` |
| `kredensial_nonaktif` (`cancel_reason`) | `credential_inactive` |
| `endpoint_nonaktif` (`cancel_reason`) | `endpoint_inactive` |
| `pool_nonaktif` (`cancel_reason`) | `pool_inactive` |
| `provider_nonaktif` (`cancel_reason`) | `provider_inactive` |

**`errors[].type` (kode per field lama menjadi jenis galat)**

| Kode per field lama | `type` |
|---|---|
| `wajib` | `missing` |
| `tidak_dikenal` | `extra_forbidden` |
| `field_tak_dikenal` | `extra_forbidden` |
| `tipe_salah` | `string_type` |
| `format` | `string_pattern_mismatch` |
| `nilai_tidak_diizinkan` | `enum` |
| `terlalu_pendek` | `string_too_short` |
| `terlalu_panjang` | `string_too_long` |
| `tidak_valid` | `value_error` |
| `rentang` | `out_of_range` |
| `rentang_terlalu_panjang` | `range_too_long` |
| `sudah_dipakai` | `already_exists` |
| `butuh_client` | `client_required` |
| `lewat` | `expired` |
| `tidak_diizinkan` | `not_allowed` |
| `tidak_ditemukan` | `not_found` |
| `tidak_ada` | `does_not_exist` |
| `duplikat` | `duplicate` |
| `wajib_pilih_satu` | `one_required` |
| `terlalu_umum` | `too_common` |
| `sama_dengan_lama` | `same_as_current` |
| `literal_tidak_ada` | `literal_missing` |
| `lebih_longgar_dari_provider` | `looser_than_provider` |
| `metadata_wajib_hilang` | `required_metadata_missing` |
| `template_tidak_seimbang` | `template_unbalanced` |
| `template_secret_tidak_ada` | `template_secret_missing` |
| `template_parameter_tidak_ada` | `template_parameter_missing` |
| `template_placeholder_tidak_dikenal` | `template_placeholder_unknown` |
| `data_balikan_tidak_sah` | `return_data_invalid` |
| `data_balikan_skema_terlalu_tua` | `return_data_schema_too_old` |
| `data_balikan_skema_terlalu_baru` | `return_data_schema_too_new` |
| `config_schema_version_tidak_didukung` | `config_schema_version_unsupported` |
| `alokasi_kelebihan` | `allocation_exceeded` |
| `urutan` | `invalid_order` |
| `tidak_untuk_http` | `not_for_http` |
| `tidak_untuk_mode` | `not_for_mode` |
| `pem_tidak_sah` | `invalid_pem` |
| `terlalu_besar` | `too_large` |
| `provider_berbeda` | `provider_mismatch` |
| `required_untuk_versi_2` | `required_for_version_2` |
| `tidak_sah` | `invalid_tls_material` |
| `jumlah` | `invalid_count` |
| `pin_tidak_sah` | `invalid_pin` |
| `ganda` | `repeated` |

Downstream memakai jenis gaya Pydantic langsung: `missing`, `extra_forbidden`, `string_type`/`float_type`/`int_type`/`bool_type`/`dict_type`, `string_pattern_mismatch`, `date_format`, `enum`, `string_too_short`, `string_too_long`, `value_error`. Kode per field yang belum terpetakan jatuh ke `value_error`; `kode_per_field_admin_terpetakan_ke_type_inggris` (api/tests.rs) menjaga tabel di atas.

**Sub-kasus 409 keadaan (satu item `errors` ber-`loc` kosong)**

| Code | `errors[0].type` |
|---|---|
| `sso_state_conflict` | `sso_disabled`, `already_linked`, `not_linked`, `password_login_disabled` |
| `user_state_conflict` | `already_active`, `already_inactive`, `role_already_held`, `role_not_held`, `no_mfa`, `no_sso_link`, `password_changed`, `password_login_disabled` |

Belum diterjemahkan (di luar keputusan ini, perlu keputusan owner): enum tersimpan yang dikembalikan admin API apa adanya (`reject_reason`, `status_akses`, `error_class`, nilai aksi audit, mode TLS, dan sejenisnya).

## 2. Downstream API (`downstream-api.yaml`)

Semua operasi (kecuali `issueToken`) memakai `oauth2` atau `apiKey`. Respons umum di setiap operasi bertanda auth: 401 `unauthenticated` (tidak disimpan, tanpa baris `request`, tanpa kuota) dan 503 `service_unavailable` + `Retry-After: 5` (Redis fail-closed). Keduanya tidak diulang di tabel.

| operationId | Method dan path | Auth | Request | Respons per status | Sumber |
|---|---|---|---|---|---|
| `issueToken` | `POST /v1/oauth/token` | HTTP Basic atau body `client_id`/`client_secret` (U-3) | `application/x-www-form-urlencoded`: `grant_type=client_credentials` | 200 `TokenResponse{access_token, token_type: "Bearer", expires_in: 900}`; 400 `validation_error` (`grant_tidak_didukung`, `permintaan_tidak_valid`); 401 `unauthenticated`; 429 `token_rate_limited` + `Retry-After` (GCRA 60/menit per `client_id`, burst 10; 120/menit per IP) | S: R-05. Format error problem+json menyimpang dari RFC 6749 §5.2; lihat U-3 |
| `getEndpointContract` | `GET /v1/endpoints/{endpoint_id}/contract` | token/API key | Path `endpoint_id` | 200 `EndpointContract{endpoint_id, input_fields[{name, type, required}], metadata_fields[{name, type, required, allowed_values?, description, version}], endpoint_config_version}`; 404 `not_found` (endpoint bukan milik client) | S: US-15 (isi dari contract §4); U: path dan bentuk (U-4) |
| `submitSync` | `POST /v1/endpoints/{endpoint_id}/sync` | token/API key | `SubmitRequest{input: object, metadata: object}` (`additionalProperties: false` di amplop). Header `Idempotency-Key` **tidak boleh** ada | 200 `SyncResult{request_id, status: "done", result}`; 400 `validation_error` (JSON tidak valid / kunci ganda) atau `idempotency_key_unsupported`; 403 `object_inactive`+`object_kind=endpoint`; 404 `not_found`; 422 `validation_error` (field tak dikenal, termasuk `TRESHOLD`, `USER_ID`, `PASSWORD`, `IP_USER`, `transactionId`) atau `invalid_metadata`; 429 `quota_exhausted` / `sync_share_exhausted` / `too_many_rejections`, semua dengan `Retry-After`; 502 `retries_exhausted` atau `provider_error` (+`request_id`, tanpa `Retry-After`); 503 `object_inactive`+`object_kind` (pool/provider, tanpa `Retry-After`); 504 `sync_timeout` (+`request_id`, tanpa `Retry-After`) | S: ADR-0001 §4.1, contract §3.2.2, §3.2.5; US-03, 07, 08, 09 |
| `enqueueAsync` | `POST /v1/endpoints/{endpoint_id}/async` | token/API key | `SubmitRequest`; header opsional `Idempotency-Key` | 202 `EnqueueResponse{queue_id, status: "queued"}` (request baru); **200** `EnqueueResponse` dengan `queue_id` dan status terkini (kunci dan sidik sama, tidak ada request baru); 400 `validation_error`; 403/503 `object_inactive`; 404; 422 `validation_error`, `invalid_metadata`, atau `idempotency_key_conflict` (kunci sama, sidik beda); 429 `quota_exhausted` / `too_many_rejections` | S: ADR-0001 §4.1; US-07. Kode 202 untuk request baru adalah U-5 (acuan hanya menyebut "respons berisi `queue_id`"). **Path menggantikan stub `/v1/async` di `4e7ea9e`** (U-4) |
| `getRequest` | `GET /v1/requests/{queue_id}` | token/API key | Path `queue_id` (UUID) | 200 `RequestStatus{queue_id, status: ApiStatus, result?, failure_reason?, cancel_reason?}`; 404 `not_found` (milik client lain atau tidak dikenal, tidak dibedakan, penolakan tercatat) | S: US-17, contract §3.2.4 S-01…S-05, ADR-0001 §4.1 |
| `cancelRequest` | `POST /v1/requests/{queue_id}/cancel` | token/API key | Tanpa body | 200 `RequestStatus{status: "cancelled", cancel_reason: "dibatalkan_client"}`; 404 `not_found`; 409 `cannot_cancel` dengan status API saat ini di body (`status`) | S: US-19, ADR-0001 §4.1, contract T-02. Path dan method: U-4 |

Catatan bentuk:
- `status` memakai enum `ApiStatus` (enam nilai, tidak pernah mundur). `attempt_count > 0` → `processing` (ADR-0001 §4.1). `failure_reason` hanya bila `failed`, `cancel_reason` hanya bila `cancelled`; `expired` tidak punya kode alasan dalam acuan.
- `result` hanya pada `done`: objek `{ "<elemen>": {"status": "match"|"mismatch", "score": 0..100|null} }`, hanya elemen yang dikirim client, tanpa `NIK` (K-32, contract O-01/O-02). Nama properti `result` adalah U-6 (diganti dari `hasil` pada 2026-11-21); contract memakai nama kolom `output_payload`, yang tetap menyimpan `sesuai`/`tidak_sesuai` dan `skor` (satu fungsi pemetaan, `core::status_api::result_api`).
- Hasil `done` bisa dipolling minimal selama TTL downstream pool sejak `completed_at` (S-05). Polling tidak memakai kuota.

### 2.1 Blok `webhooks:` (OpenAPI 3.1)

| Nama | Method | Dikirim ke | Isi |
|---|---|---|---|
| `requestTerminal` | `POST` ke `webhook_url` client (HTTPS) | Per request async yang mencapai `done`, `failed`, `expired`, atau `cancelled`, bila client punya webhook aktif. Di-retry hanya untuk HTTP 408, 429, 5xx dan kegagalan jaringan (`gagal_jaringan`, `klaim_kedaluwarsa`); semua hasil lain final setelah percobaan pertama (lihat di bawah) | Body `WebhookBody` = bentuk yang sama dengan `RequestStatus` (fungsi pemetaan yang sama, ADR-0001 §3a.6): `queue_id`, `status`, `result?`, `failure_reason?`, `cancel_reason?` |

Header Standard Webhooks pada setiap pengiriman (ADR-0001 §5a.6; contract W-08):

| Header | Nilai | Ditandatangani |
|---|---|---|
| `webhook-id` | `request_id` (= `queue_id`), tetap sama pada setiap retry | Ya |
| `webhook-timestamp` | Detik Unix | Ya |
| `webhook-signature` | `v1,<base64(HMAC-SHA256(kunci, "{webhook-id}.{webhook-timestamp}.{body}"))>`; kunci = byte hasil decode secret `whsec_…` | — |
| `poolrouter-secret-version` | Integer `secret_versi` yang dipakai (contract §3.7) | **Tidak** (informatif) |

Respons client: 2xx = `terkirim`. Retry hanya untuk HTTP 408, 429, dan 5xx, serta kegagalan jaringan (`gagal_jaringan`) dan klaim kedaluwarsa (`klaim_kedaluwarsa`). Semua lainnya final setelah percobaan pertama: 3xx (redirect tidak diikuti, `redirect_ditolak`), 4xx selain 408 dan 429 (`http_bukan_2xx`), penerima di alamat terlarang (`ip_terlarang`), domain di luar allowlist (`domain_tidak_diizinkan`), dan kegagalan internal termasuk gagal DNS (`gagal_internal`). Jeda `min(cap, base × 4^(n−1))` dengan jitter; bawaan 6 percobaan, `base` 30 detik, `cap` 7200 detik, `Retry-After` dihormati sampai `cap`. Diselaraskan dengan kode 2026-11-16. Panduan client di spec: bandingkan tanda tangan dengan waktu-konstan, tolak selisih timestamp >5 menit, dedupe per `webhook-id`.

### 2.2 Contoh yang wajib ada di spec (butir R)

| Butir | Contoh di spec | Tempat |
|---|---|---|
| R-05 | Contoh request `issueToken` (`grant_type=client_credentials`, `client_id`, `client_secret`) dan responsnya (`expires_in: 900`, `access_token` JWT mentah tanpa prefix `Bearer`, tanpa `refresh_token`); 429 `token_rate_limited` | `issueToken` |
| R-09 | Webhook `requestTerminal`: contoh request `done` dan `cancelled` (dengan `cancel_reason`), masing-masing dengan contoh keempat header (`webhook-id`, `webhook-timestamp`, `webhook-signature`, `poolrouter-secret-version`) | `requestTerminal` |
| R-10 | Satu contoh problem+json per `kode` pada tabel §2, termasuk 422 dengan `errors[{loc, type, msg, ctx?}]` dan 429 `too_many_rejections` dengan hanya empat anggota (`status`, `title`, `code`, `detail`). Contoh request `submitSync` dan `enqueueAsync`; `getRequest` punya contoh `queued`, `processing`, `done`, `failed` (dengan `failure_reason`), `cancelled`, dan `expired` | Komponen `responses`, `submitSync`, `enqueueAsync`, `getRequest` |
| R-16 | Header `Cache-Control: no-store` di komponen `headers`, dirujuk semua respons | Komponen |
| R-18 | Ekspor auditor → admin API (§3) | `exportLogAuditor` |

## 3. Admin API (`admin-api.yaml`)

Auth: sesi cookie. Kolom **Peran** memakai nama dari contract §8.1: `platform_admin` (PA), `auditor` (AU), `operator` (OP), `client_owner` (CO). Peran di luar kolom → 403 `forbidden` dan baris `audit_akses` `forbidden`. Semua respons `no-store`. Semua operasi tulis: 401 tanpa sesi, 403 `invalid_origin` bila `Origin` gagal, 422 `validation_error`. Penolakan body dipetakan satu tempat (RFC 9110): JSON yang sintaksnya rusak 400, body yang bukan `application/json` 415, dan JSON sah yang tidak cocok dengan skema 422 dengan `errors[{field, kode}]` (nama field, tidak pernah nilainya). Id di path yang bukan UUID 400. Semuanya `application/problem+json` dengan `kode` `validation_error`. Pengelolaan pengguna dan peran ada di §3.1a (`/admin/v1/users`, platform admin saja); CLI tetap jalur darurat (§3.6c).

### 3.1 Sesi dan identitas (ADR-0003 rev 5 §3.6, §3.6f; Addendum A §7.2)

| operationId | Method dan path | Peran | Request | Respons | Sumber |
|---|---|---|---|---|---|
| `login` | `POST /admin/v1/auth/login` | publik | `LoginRequest{username, password}` | 204 + `Set-Cookie: __Host-pr_session=…; HttpOnly; Secure; SameSite=Strict; Path=/`; **200 `LangkahLogin{langkah: mfa}` + cookie pra-sesi `__Host-pr_mfa` bila akun punya TOTP aktif** (langkah kode ditentukan status TOTP, bukan peran: ADR-0011); 401 `invalid_credentials` (tidak membedakan username/password, juga bila `POOLROUTER_ADMIN_LOGIN_PASSWORD` menolak kata sandi akun itu); 429 `login_rate_limited` + `Retry-After` (5 gagal/15 menit per username); 422 | S §3.6; kode: U-1 |
| `logout` | `POST /admin/v1/auth/logout` | semua | — | 204 + cookie kedaluwarsa; 401 | S |
| `getMe` | `GET /admin/v1/auth/me` | semua | — | 200 `Me{pengguna_id, username, peran[], client_id?, bahasa_ui: BahasaUi\|null, mfa{aktif, dikonfirmasi_at?, sisa_kode_pemulihan}, metode_login: password\|sso, sso{tertaut}, ganti_password_wajib}`; `peran[]` berurutan platform_admin, auditor, operator, client_owner (elemen pertama = peran yang ditampilkan shell); 401. Tidak ada bendera "wajib": MFA opsional untuk semua peran (ADR-0011). `getMe` tidak ikut gerbang ganti kata sandi: dari sinilah klien tahu `ganti_password_wajib` | S (field dasar: "identitas, peran, `client_id`"; nama field U) |
| `updatePreferensi` | `PATCH /admin/v1/auth/me/preferensi` | semua | `{bahasa_ui: BahasaUi}`, tanpa ID pengguna | 200 `{bahasa_ui}`; 401; 403; 422 | S Addendum A §7.2 |
| `getSesi` | `GET /admin/v1/auth/sesi` | semua | — | 200 `SesiStatus`; 401. **Tidak menggeser idle** | S rev 5 §3.6f (final) |
| `perpanjangSesi` | `POST /admin/v1/auth/sesi/perpanjang` | semua | tanpa body | 200 `SesiStatus`; 401; 403. Reset idle, tidak menggeser batas absolut, tanpa `Set-Cookie` | S rev 5 §3.6f (final) |

MFA mandiri dan metode login (ADR-0011). MFA TOTP tidak wajib untuk peran apa pun; setiap pengguna mengaturnya sendiri. Semua operasi di bawah memakai sesi cookie, cek `Origin`, `no-store`, dan **tidak pernah 401 di dalam sesi** (klien menganggap 401 sebagai sesi berakhir): kata sandi atau kode yang salah 403 `reauthentication_failed`, keadaan yang tidak cocok 409 `mfa_state_conflict`. Satu bucket pembatas per username (5 pemeriksaan kata sandi atau kode per 15 menit) dibagi dengan `login` dan langkah kode; slot dipesan secara atomik sebelum pemeriksaan, hanya keberhasilan penuh yang mengosongkannya; terkunci 429 `login_rate_limited`. Setiap perubahan tercatat di `audit_akses` dalam transaksi yang sama.

| operationId | Method dan path | Peran | Request | Respons |
|---|---|---|---|---|
| `getMetodeAuth` | `GET /admin/v1/auth/metode` | publik | — | 200 `{sso: bool, password: semua\|platform_admin\|mati}` (`sso` true persis bila `POOLROUTER_OIDC_ISSUER` terisi) |
| `mfaVerifikasi` | `POST /admin/v1/auth/mfa` | publik (cookie pra-sesi) | `{kode}` atau `{kode_pemulihan}` | 204 + cookie sesi; 401 `invalid_credentials`; 429 |
| `mulaiDaftarMfaMandiri` | `POST /admin/v1/auth/me/mfa/daftar` | semua | `{password}` | 200 `{otpauth_uri, rahasia_base32, kedaluwarsa_at}` (secret tertunda berumur 10 menit); 403 `reauthentication_failed`; 409 sudah aktif; 429 |
| `konfirmasiDaftarMfaMandiri` | `POST /admin/v1/auth/me/mfa/daftar/konfirmasi` | semua | `{kode_totp}` | 200 `{kode_pemulihan[10]}` (sekali tampil). Satu transaksi: MFA aktif, kode pemulihan lama dihapus, sesi lain dihapus, sesi ini berstempel, audit `daftar_mfa`. 403 `reauthentication_failed`; 409 tidak ada pendaftaran tertunda atau lebih dari 10 menit |
| `nonaktifkanMfaMandiri` | `POST /admin/v1/auth/me/mfa/nonaktifkan` | semua | `{password, kode}` atau `{password, kode_pemulihan}` | 204. Satu transaksi: baris MFA dan kode pemulihan dihapus, sesi lain dihapus, stempel sesi ini dibersihkan, audit `nonaktifkan_mfa`. 403; 409 MFA tidak aktif; 422 kedua jenis kode atau tidak ada |
| `gantiKodePemulihan` | `POST /admin/v1/auth/me/mfa/kode-pemulihan` | semua | `{password, kode}` | 200 `{kode_pemulihan[10]}`; kode lama dihapus; audit `ganti_kode_pemulihan`; 403; 409 |
| `verifikasiMfaSesi` | `POST /admin/v1/auth/me/mfa/verifikasi` | semua | `{kode}` atau `{kode_pemulihan}` | 204 dan stempel sesi ini; audit `verifikasi_mfa` (berhasil dan gagal); 403; 409 MFA tidak aktif |

SSO admin lewat OIDC (ADR-0011), backend for frontend: authorization code, PKCE S256, `state` dan `nonce` 256 bit, client rahasia. Ada atau tidaknya SSO ditentukan `POOLROUTER_OIDC_ISSUER`; kosong berarti keempat operasi di bawah menjawab 404 atau 409 dan `getMetodeAuth` mengembalikan `sso: false`. Start dan `/readyz` tidak pernah bergantung pada IdP: discovery dan JWKS diambil malas, di-cache, dan IdP yang mati membuat pengguna diarahkan ke `/login?sso=tidak_tersedia`. Dua operasi pertama adalah navigasi peramban biasa (bukan `fetch`), jadi jawabannya redirect, bukan JSON; keduanya tanpa sesi dan dibatasi 60 permintaan per menit per alamat IP (`X-Real-IP`; lebih dari itu 429 `login_rate_limited` + `Retry-After`).

| operationId | Method dan path | Peran | Request | Respons |
|---|---|---|---|---|
| `mulaiOidc` | `GET /admin/v1/auth/oidc/mulai?kembali=` | publik | `kembali`: path relatif satu origin (mulai dengan satu `/`; tanpa `//`, `\`, skema, karakter kontrol atau non-ASCII; bawaan `/`) | 302 ke IdP + `Set-Cookie: __Host-pr_oidc=…; HttpOnly; Secure; SameSite=Lax; Max-Age=600` (nilai yang sama dipakai ulang antar tab); 302 ke `/login?sso=tidak_tersedia` bila IdP atau Redis tidak tersedia; 404 SSO mati; 422 `kembali` tidak sah; 429 |
| `callbackOidc` | `GET /admin/v1/auth/oidc/callback?code=&state=&error=` | publik | query dari IdP (tidak pernah dicatat) | selalu 302 ke UI (lihat di bawah), kecuali 404 SSO mati dan 429. Tidak ada isi dan tidak ada teks dari IdP yang ikut |
| `tautkanSsoMandiri` | `POST /admin/v1/auth/me/sso/tautkan` | semua | `{password}` | 200 `{url}`: URL otorisasi IdP untuk alur mode `tautkan`, terikat ke pemanggil; sekali pakai, berlaku 10 menit; halaman membukanya dengan `location.assign`. Cookie pengikat `__Host-pr_oidc` dipasang di respons ini. 403 `reauthentication_failed` atau `mfa_required` (pengguna ber-TOTP: lihat verifikasi segar di bawah; kata sandi diperiksa lebih dulu); 409 `sso_state_conflict` (`detail`: `sso_tidak_aktif` atau `sudah_tertaut`); 429; 503 IdP tidak tersedia |
| `lepasSsoMandiri` | `POST /admin/v1/auth/me/sso/lepas` | semua | `{password}` | 204; audit `lepas_sso`. 403 `reauthentication_failed`; 409 `sso_state_conflict` (`detail`: `tidak_tertaut`, atau `kata_sandi_dimatikan` bila `POOLROUTER_ADMIN_LOGIN_PASSWORD` membuat kata sandi tidak bisa memasukkan akun itu kembali: melepas akan mengunci pengguna); 429. Sesi yang sudah terbit tetap berlaku |

Tujuan redirect `callbackOidc`, semuanya relatif dan selalu `no-store`:

| Hasil | Tujuan | Cookie |
|---|---|---|
| Login berhasil | `kembali` yang dipilih di `mulaiOidc` (default `/`) | `__Host-pr_session` (Strict). Sesi `metode_login = sso`; berstempel MFA bila ID token membuktikan faktor kedua (`POOLROUTER_OIDC_MFA_CLAIM`) |
| Akun punya TOTP aktif dan ID token tidak membuktikan faktor kedua | `/login?langkah=mfa` (`kembali` tidak dibawa; UI kembali ke `/`) | `__Host-pr_mfa` (pra-sesi 5 menit). Lanjut dengan `mfaVerifikasi`; sesi dan baris audit yang terbit tetap `metode = sso` |
| IdP tidak terjangkau, jawabannya rusak, atau Redis gagal | `/login?sso=tidak_tersedia` | tidak ada |
| IdP mengembalikan `error=access_denied`, `login_required`, `consent_required`, `interaction_required` atau `account_selection_required` | `/login?sso=ditolak_idp` | tidak ada |
| `state` tidak dikenal atau lewat 10 menit | `/login?sso=kedaluwarsa` | tidak ada |
| `state` sudah dipakai, cookie pengikat hilang atau milik peramban lain, kode ditolak, ID token tidak lolos, `error` lain | `/login?sso=gagal` | tidak ada |
| Subjek tidak tertaut ke akun, atau akun nonaktif (jawaban sama, supaya status akun tidak bisa ditebak) | `/login?sso=akun_tidak_terdaftar` + baris `audit_login` gagal `metode = sso` (tanpa pengguna bila tidak dikenal, tanpa subjek) | tidak ada |
| Mode `tautkan`: berhasil | `/keamanan?sso=tertaut` (tidak menerbitkan sesi) | tidak ada |
| Mode `tautkan`: identitas sudah tertaut ke akun (ini atau lain) | `/keamanan?sso=sudah_tertaut` | tidak ada |
| Mode `tautkan`: kegagalan lain | `/keamanan?sso=<tidak_tersedia\|ditolak_idp\|gagal>` (sebelum state terbaca: `/login?sso=…`; UI yang sudah punya sesi mengalihkan ke `/`) | tidak ada |

Verifikasi ID token: algoritma dari daftar `POOLROUTER_OIDC_ID_TOKEN_ALGS` (bawaan `RS256`, boleh `ES256`; `none` dan HMAC tidak pernah), kunci dari JWKS menurut `kid` (tanpa `kid` hanya bila tepat satu kunci cocok), `iss` sama dengan issuer discovery dan konfigurasi, `aud` memuat client id (`azp` sama bila ada, wajib bila `aud` lebih dari satu), `exp`, `nbf`, `iat` dengan toleransi 60 detik dan `iat` tidak lebih tua dari 10 menit, `nonce`, klaim subjek (`sub` bawaan) berupa string tidak kosong. Access token diabaikan. Cache: discovery 1 jam dengan stale-if-error 24 jam; JWKS menurut `Cache-Control: max-age` dibatasi 5 menit sampai 1 jam, `kid` yang tidak ada memicu satu pengambilan ulang paling sering sekali per 60 detik (serentak berbagi satu pengambilan). Timeout 3 detik untuk discovery dan JWKS, 5 detik untuk token endpoint. Peran tetap dari basis data PoolRouter, bukan dari klaim.

Verifikasi segar. Bagi pengguna yang PUNYA TOTP aktif, dua puluh delapan operasi ini butuh stempel MFA sesi paling lama 15 menit, selain itu 403 `mfa_required` (verifikasi lewat `verifikasiMfaSesi`, lalu ulangi): `searchLogByNik`, `openPayload`, `exportLogAuditor` (membuka NIK utuh, payload, ekspor); `createArsipRestore` (restore arsip untuk auditor; `listArsipRestore` dan `listProvidersAuditor` hanya membaca dan tidak meminta kode); `createCredential`, `aktifkanCredential`, `putSecret`, `deleteSecret`, `putUpstreamPoolSecret`, `deleteUpstreamPoolSecret`, `rotateWebhookSecret`, `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry` (secret, kredensial, allowlist); `createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint`, `setClientEndpoints`, `putWebhookConfig` (isinya menentukan ke mana secret dan NIK dikirim: `base_url`, `body_template`, TLS, endpoint client, alamat webhook client). `tautkanSsoMandiri` (menautkan identitas IdP yang bisa melewati kode TOTP lewat `POOLROUTER_OIDC_MFA_CLAIM`; kata sandi saja tidak cukup untuk sesi yang dicuri). Delapan operasi tulis pengelolaan pengguna (§3.1a): `createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa`, `unlinkUserSso` (satu sesi platform admin yang dicuri bisa memberi peran apa pun, ADR-0012, jadi setiap tulis menanyakan kode); pembacaan `listUsers` dan `getUser` dan `gantiPasswordMandiri` (dibuktikan dengan kata sandi lama) tidak. Pengguna tanpa TOTP tetap diizinkan. Operasi lain tidak pernah menanyakan kode.

`SesiStatus` (`additionalProperties: false`, semua wajib): `idle_berakhir_pada`, `absolut_berakhir_pada`, `waktu_server`, semuanya `date-time` UTC.

### 3.1a Pengelolaan pengguna (docs/superpowers/specs/2026-11-18-user-management-design.md; ADR-0012)

Semua operasi `/admin/v1/users` hanya untuk `platform_admin` (peran dibaca dari basis data pada setiap permintaan). Urutan gerbang: `Origin`, sesi, gerbang kata sandi sementara, peran, verifikasi segar (delapan operasi tulis, §3.1), baru body, sehingga body salah tidak pernah mengalahkan gerbang. Aturannya satu: `core::admin::kelola_pengguna`, dipakai juga `backend-cli`; baris `audit_akses` dari API membawa `sumber_ip` dan `sesi_id` yang sebenarnya (CLI: `cli`). Kata sandi sementara dan hash tidak pernah masuk audit, log, atau galat.

| operationId | Method dan path | Request | Respons |
|---|---|---|---|
| `listUsers` | `GET /admin/v1/users` | - | 200 `PenggunaAdmin[]` urut username (tanpa paginasi: puluhan pengguna) |
| `getUser` | `GET /admin/v1/users/{id}` | - | 200 `PenggunaAdmin`; 404; 400 bila `id` bukan UUID |
| `createUser` | `POST /admin/v1/users` | `{username, client_id?, peran?: [{peran, berlaku_sampai?}], alasan}` | 201 `{pengguna: PenggunaAdmin, password_sementara}`; 409 `user_state_conflict` (`kata_sandi_dimatikan`: login kata sandi mati untuk pengguna baru; dengan `POOLROUTER_ADMIN_LOGIN_PASSWORD=platform_admin` pembuatan selalu ditolak, apa pun isi `peran`, sebelum peran diperiksa); 422 `username` (`sudah_dipakai`, `format`: hanya `[a-z0-9._-]`, 3 sampai 100 karakter), `client_id` (`not_found`), `alasan` (`rentang`), `peran/{i}/peran` (`butuh_client`: `client_owner` tanpa `client_id`; `sudah_dipakai`: peran yang sama dua kali, ditunjuk pada butir yang kedua), `peran/{i}/berlaku_sampai` (`wajib` untuk auditor di `poc`, `lewat`, `tidak_diizinkan` untuk `platform_admin`; aturan `grantUserRole`). `peran` opsional: akun dan semua peran ditulis dalam satu transaksi (satu butir ditolak = tidak ada yang dibuat; hanya butir pertama yang ditolak dilaporkan) dan jejak auditnya sama dengan membuat akun lalu memanggil `grantUserRole` satu per satu |
| `resetUserPassword` | `POST /admin/v1/users/{id}/password/reset` | `{alasan}` | 200 `{password_sementara}`; semua sesi target dihapus; 404; 409 `self_action_forbidden` (akun sendiri), `user_state_conflict` (`kata_sandi_dimatikan`: login kata sandi mati untuk target) |
| `grantUserRole` | `POST /admin/v1/users/{id}/peran` | `{peran, berlaku_sampai?, alasan}` | 200 `PenggunaAdmin`; 404; 409 `user_state_conflict` (`peran_sudah_ada`); 422 `peran` (`butuh_client`), `berlaku_sampai` (`wajib` untuk auditor di `poc`, `lewat`, `tidak_diizinkan` untuk `platform_admin`: peran itu tidak boleh kedaluwarsa) |
| `revokeUserRole` | `POST /admin/v1/users/{id}/peran/{peran}/cabut` | `{alasan}` | 200 `PenggunaAdmin`; 404; 409 `user_state_conflict` (`peran_tidak_ada`), `self_action_forbidden` (`platform_admin` sendiri), `last_admin`; 422 `peran` (`tidak_dikenal`) |
| `nonaktifkanUser` | `POST /admin/v1/users/{id}/nonaktifkan` | `{alasan}` | 200 `PenggunaAdmin`; semua sesi target dihapus; 404; 409 `user_state_conflict` (`sudah_nonaktif`), `self_action_forbidden`, `last_admin` |
| `aktifkanUser` | `POST /admin/v1/users/{id}/aktifkan` | `{alasan}` | 200 `PenggunaAdmin`; 404; 409 `user_state_conflict` (`sudah_aktif`) |
| `resetUserMfa` | `POST /admin/v1/users/{id}/mfa/reset` | `{alasan}` | 204; MFA (aktif atau tertunda), kode pemulihan, dan semua sesi target dihapus; audit `reset_mfa`; 404; 409 `user_state_conflict` (`mfa_tidak_ada`), `self_action_forbidden` |
| `unlinkUserSso` | `POST /admin/v1/users/{id}/sso/lepas` | `{alasan}` | 204; audit `lepas_sso` (tanpa subjek); semua sesi target dihapus (melepas tautan adalah jawaban atas identitas IdP yang bocor); 404; 409 `user_state_conflict` (`sso_tidak_ada`, `kata_sandi_dimatikan`: login kata sandi mati untuk target, melepas SSO akan mengunci pengguna), `self_action_forbidden` |
| `gantiPasswordMandiri` | `POST /admin/v1/auth/me/password` | `{password_lama, password_baru}` | 204; semua peran, juga pengguna tanpa peran; sesi lain dihapus, sesi ini tetap; 403 `reauthentication_failed` (kata sandi lama salah, bukan 401); 409 `user_state_conflict` (`password_berubah`: kata sandi akun berubah, misalnya reset admin, antara pemeriksaan kata sandi lama dan penulisan; tidak ada yang ditulis); 422 `password_baru` (`rentang`, `terlalu_umum`, `sama_dengan_lama`); 429 `login_rate_limited` |

`PenggunaAdmin` (`additionalProperties: false`): `pengguna_id`, `username`, `aktif`, `client_id|null`, `client_nama|null`, `peran[{peran, berlaku_sampai|null, diberikan_at}]` (hanya yang berlaku sekarang), `mfa{status: tidak_ada|tertunda|aktif}`, `sso{tertaut, ditautkan_at|null}`, `ganti_password_wajib`, `dibuat_at`. Hash dan subjek SSO tidak pernah keluar.

Jawaban 409 membawa `detail` berisi satu token tetap (tabel di atas), tidak pernah nilai dari permintaan. Admin tidak bisa, lewat jalur ini, menonaktifkan dirinya, mencabut `platform_admin` miliknya, atau mereset kata sandi, MFA, atau tautan SSO miliknya (`self_action_forbidden`; pengaturan akun sendiri ada di `/auth/me`). `last_admin` menjaga agar sistem tidak kehilangan `platform_admin` aktif terakhir; penjaga hanya menghitung `platform_admin` lain yang perannya tidak kedaluwarsa (`berlaku_sampai` kosong), dan `grantUserRole` menolak `berlaku_sampai` untuk `platform_admin` (422 `tidak_diizinkan`). Karena pelaku sendiri harus platform admin aktif dan tidak boleh menargetkan dirinya, penjaga ini tidak tercapai lewat HTTP kecuali pelakunya memegang `platform_admin` berbatas waktu (baris lama yang dibuat sebelum larangan itu, atau lewat SQL), dan lewat CLI yang pelakunya diklaim. Pencabutan sesi: sesi target dihapus semua, kecuali saat target adalah pelaku sendiri (memberi atau mencabut peran lain miliknya): sesi yang dipakai tetap, supaya admin yang memberi dirinya sebuah peran tidak keluar.

Kata sandi sementara (`createUser`, `resetUserPassword`): 20 karakter base32 (`A-Z2-7`, 100 bit) dari CSPRNG, hanya ada di satu body 2xx. `admin_user.ganti_password_wajib = true` sampai pemiliknya memanggil `gantiPasswordMandiri`. Selama flag itu `true`, semua operasi menjawab 403 `password_change_required` (sebelum cek peran, tanpa baris audit), kecuali: `gantiPasswordMandiri`, `getMe`, `getSesi`, `perpanjangSesi`, `updatePreferensi`, `getMetodeAuth` (publik), dan `logout`. `linkUserSso` (menautkan identitas SSO pengguna lain lewat API) belum menjadi operasi: menunggu jawaban Platform atas cara admin mengetahui `sub` pengguna; tautan dibuat dari CLI (`pengguna tautkan-sso`) atau oleh pemiliknya (`tautkanSsoMandiri`).

### 3.2 Konfigurasi (US-01, 02, 04, 05, 06, 15)

Sumber umum: peran PA (hak ubah), audit konfigurasi di setiap tulis (siapa, kapan, lama → baru). Nama path adalah usulan (ADR-0003 menyerahkan path ke OpenAPI). Detail per field mengikuti contract; di sini hanya batas yang menentukan respons.

| operationId | Method dan path | Peran | Request (field kunci) | Respons |
|---|---|---|---|---|
| `listProviders` / `getProvider` | `GET /admin/v1/providers`, `…/{id}` | PA | — | 200; 404 |
| `createProvider` | `POST /admin/v1/providers` | PA | `ProviderConfig`: endpoint/base URL, template body, parameter + rule validasi, skema respons, `tls_trust` (+ `tls_ca_pem` untuk `ca_kustom`, `tls_pin_spki` untuk `pin_spki`; bahan wajib cocok dengan mode, bila tidak 422 `tidak_untuk_mode`/`wajib`), `log_mode`, `config_schema_version: 1` | 201 `Provider` (menaikkan `provider_config_version`); 422 `validation_error` untuk template tidak seimbang (lokasi kesalahan di `errors`), `{{secret.X}}` yang tidak ada (nama secret yang hilang di `errors`), `config_schema_version` salah atau field tak dikenal; kunci template tersimpan persis (`USER_ID`, `TRESHOLD`, `NAMA_LGKP`) |
| `updateProvider` | `PUT /admin/v1/providers/{id}` | PA | `ProviderConfig` + `alasan` | 200 versi baru; versi lama tetap utuh (V-03); 404; 422 |
| `listSecrets` | `GET /admin/v1/secrets` | PA | — | 200 daftar `{nama, tersamar, dipakai_oleh_provider_count}`; nilai tidak pernah dikembalikan |
| `putSecret` | `PUT /admin/v1/secrets/{nama}` | PA | `{nilai}` (write-only) | 204; 422 |
| `deleteSecret` | `DELETE /admin/v1/secrets/{nama}` | PA | — | 204; 404; 409 `secret_in_use` dengan daftar provider aktif yang memakainya (US-02 AC4), atau daftar upstream pool yang menimpanya (ADR-0014 D2) |
| `listUpstreamPoolSecrets` | `GET /admin/v1/upstream-pools/{id}/secrets` | PA | — | 200 `{ditimpa: [{nama_secret, secret_versi, diubah_at}], dirujuk_template: [nama]}` (hanya nama dan versi; `dirujuk_template` = nama `{{secret.X}}` di `base_url` dan `body_template` konfigurasi aktif provider pool itu); 404 (ADR-0014 D2) |
| `putUpstreamPoolSecret` | `PUT /admin/v1/upstream-pools/{id}/secrets/{nama}` | PA, step-up | `{nilai}` (write-only) | 204; 404 (pool tidak ada); 422 `nama` (`format`, `rentang`, `tidak_ada`: secret global bernama itu belum ada). Disegel dengan AAD `upstream_pool:<id>:<nama>`; audit `upstream_pool_secret` (`entitas_id` = upstream pool, nama dan versi saja); menghapus kunci `pr:sehat` akun itu (best effort) |
| `deleteUpstreamPoolSecret` | `DELETE /admin/v1/upstream-pools/{id}/secrets/{nama}` | PA, step-up | — | 204; 404 (tidak ada override); akun kembali ke nilai global; audit dan reset kesehatan seperti `putUpstreamPoolSecret` |
| `getUpstreamPoolKesehatan` | `GET /admin/v1/upstream-pools/{id}/kesehatan` | PA, operator | — | 200 `{keadaan: tertutup\|istirahat\|terbuka\|setengah_terbuka, sampai, alasan, gagal_beruntun}`; akun tanpa catatan = `tertutup`; 404; 503 bila Redis tidak tersedia (ADR-0014 D3) |
| `listUpstreamPools` / `getUpstreamPool` | `GET /admin/v1/upstream-pools`, `…/{id}` | PA | — | 200; 404 |
| `createUpstreamPool` / `updateUpstreamPool` | `POST /admin/v1/upstream-pools`, `PUT …/{id}` | PA | `nama?` (1–200 karakter, unik: 422 `sudah_dipakai`; tanpa `nama` create memakai `upstream-<id>` dan PUT mempertahankan nama tersimpan; ADR-0014 D1), `provider_id` (422 `provider_berbeda` bila perubahan membuat downstream pool multi rute punya dua provider), `kuota_harian`, `rate_limit_per_jam`, `porsi_sync`, `margin_kuota` (0,001–0,200), `batas_percobaan` (1–5), `retry_backoff_base_detik`, `retry_backoff_cap_detik`, `retry_rasio`, `retry_min_per_jam`, `jendela_kuota` (`bergulir_24j`\|`kalender`), `reset_kuota_jam`, `reset_kuota_zona` (IANA), `jeda_min`, `jeda_maks`, `ambang_berdampingan`, `alasan` (wajib saat ubah) | 201/200; 422 di luar rentang KP-01, offset tetap pada zona, `kalender` tanpa sumber kepastian di `alasan`; `reset_kuota_*` berlaku di akhir periode (KP-02) |
| `listDownstreamPools` / `getDownstreamPool` | `GET /admin/v1/downstream-pools`, `…/{id}` | PA | — | 200; 404 |
| `createDownstreamPool` / `updateDownstreamPool` | `POST …`, `PUT …/{id}` | PA | `nama` (wajib, unik), `ttl_antrean_detik` (default 24 jam), **salah satu** dari dua bentuk rute (keduanya sekaligus: 422 `not_allowed`; tidak satu pun: 422 `missing` pada `rute`): bentuk lama `upstream_pool_ids[]` (`minItems`/`maxItems` 1) dengan alokasi datar `alokasi_jenis`, `alokasi_nilai`, `sifat`, `boleh_pinjam`; atau bentuk baru `rute[]` (1 sampai 10 entri `{upstream_pool_id, prioritas_rute?, bobot?, aktif?, alokasi_jenis?, alokasi_nilai?, sifat?, boleh_pinjam?}`; bawaan `prioritas_rute` 1 (1–100), `bobot` 1 (1–1000), `aktif` true) dengan `strategi_rute?` (`urutan` \| `round_robin` \| `berbobot`, bawaan `urutan`; PUT adalah penggantian penuh, jadi yang tidak dikirim kembali ke `urutan`). `alasan` wajib saat ubah. **Tanpa `mode`**: mode ditentukan path. Respons menambah `prioritas` (`readOnly`, selalu 1), `strategi_rute`, dan `rute[]` (urut `prioritas_rute`, lalu `upstream_pool_id`); `upstream_pool_ids` diturunkan dari semua rute, dan field alokasi datar hanya terisi bila tepat satu rute (dengan dua rute atau lebih: `null`, `boleh_pinjam` true). `aktif` per rute adalah sakelar lunak (bukan K-20: tidak menutup atau memindahkan request) dan diaudit sebagai perubahan `downstream_pool` (`nilai_lama`/`nilai_baru` memuat `strategi_rute` dan `rute[]`); tidak ada step-up tambahan (ADR-0014 D11 butir 5) | 201/200; 422 `validation_error` dengan `type`: `invalid_count` (`rute` kosong atau lebih dari 10; bentuk lama: bukan tepat satu id), `repeated` (id ganda, `rute/<i>/upstream_pool_id`), `out_of_range` (`prioritas_rute`, `bobot`), `at_least_one_active` (tidak ada rute `aktif`), `provider_mismatch` (dua rute atau lebih dengan provider berbeda dari rute pertama atau dari endpoint downstream pool itu; satu rute tidak diperiksa), `multi_route_allocation_unsupported` (alokasi pada dua rute atau lebih, ADR-0014 D12), `allocation_exceeded`, `does_not_exist` (upstream pool tidak ada) |

| `listClients` / `getClient` | `GET /admin/v1/clients`, `…/{id}` | PA; CO hanya clientnya | — | 200; 404 |
| `createClient` / `updateClient` | `POST /admin/v1/clients`, `PUT …/{id}` | PA | `nama`, `limiter_penolakan_burst` (1–1000, default 20), `limiter_penolakan_isi_ulang_per_detik` (0,10–100,00, default 1,00), `alasan` wajib saat ubah limiter | 201/200; 422 di luar rentang (L-04) |
| `getClientEndpoints` | `GET /admin/v1/clients/{id}/endpoints` | PA | — | 200 `ClientEndpoints{endpoint_ids[]}` terurut menurut id, kosong bila belum ada penugasan; bentuknya sama dengan body `setClientEndpoints`; 404 client tidak ada |
| `setClientEndpoints` | `PUT /admin/v1/clients/{id}/endpoints` | PA | `{endpoint_ids[]}` | 200; 422. Client tanpa penugasan → 404 saat memanggil downstream. **Bentuk penugasan client↔endpoint tidak ditetapkan acuan (U-7)** |
| `listCredentials` | `GET /admin/v1/clients/{id}/credentials` | PA; CO clientnya | — | 200 `[{credential_id, jenis, status, kedaluwarsa_at, dicabut_at?}]`; tanpa hash |
| `createCredential` | `POST /admin/v1/clients/{id}/credentials` | PA; CO clientnya | `{jenis: "oauth2"\|"api_key", kedaluwarsa_at?}` (default dan maksimum 365 hari) | 201 `CredentialSecret{credential_id, client_id, secret, kedaluwarsa_at}` dengan `secret` **sekali** (256 bit, base64url), `no-store`; 409 `credential_limit_reached` (>2 aktif); 422 |
| `getWebhookConfig` | `GET /admin/v1/clients/{id}/webhook` | PA; CO clientnya | — | 200 `{webhook_url, aktif, secret_versi}`; tanpa secret; 404 |
| `putWebhookConfig` | `PUT /admin/v1/clients/{id}/webhook` | PA; CO clientnya | `{webhook_url, aktif}` | 200; 403 `mfa_required` (operasi verifikasi segar, bagi pengguna ber-TOTP); 422 `webhook_not_https`, 422 `webhook_domain_not_allowed` (hanya bila `aktif: true`; allowlist dicek saat simpan dan saat kirim, simpan dengan `aktif: false` tidak mengecek allowlist supaya webhook selalu bisa dimatikan) |
| `rotateWebhookSecret` | `POST /admin/v1/clients/{id}/webhook/rotasi-secret` | PA; CO clientnya | tanpa body | 200 `WebhookSecret{secret_versi, secret}`; `secret` = `whsec_` + base64 32 byte, **sekali**, `no-store`; bila belum ada secret, operasi ini membuat secret pertama dengan `secret_versi: 1`; berlaku untuk pengiriman berikutnya |
| `listWebhookLog` | `GET /admin/v1/clients/{id}/webhook/log` | CO clientnya; PA | Query: rentang waktu, `hasil`, kursor | 200 `[{request_id, sent_at, hasil, http_status?, error_class?, secret_versi?}]`; kegagalan pengiriman milik client terlihat (US-06) |
| `listWebhookAllowlist` / `putWebhookAllowlistEntry` / `deleteWebhookAllowlistEntry` | `GET`, `PUT`, `DELETE /admin/v1/webhook-allowlist[/{domain}]` | PA | `{aktif}` | 200/204; 422 |
| `listEndpoints` / `getEndpoint` | `GET /admin/v1/endpoints`, `…/{id}` | PA | — | 200 (membawa `nama`); 404 |
| `createEndpoint` / `updateEndpoint` | `POST /admin/v1/endpoints`, `PUT …/{id}` | PA | `nama?` (1 sampai 80 karakter setelah trim, tanpa karakter kontrol; bila tidak dikirim saat buat, bawaannya `endpoint-<endpoint_id>`, saat ubah nama lama dipertahankan; unik global, tabrakan 422 `sudah_dipakai`), `provider_id`, `downstream_pool_id`, `parameter_literal` (termasuk `TRESHOLD`), `log_mode`, `metadata_fields[]` (`nama_field`, `tipe`, `wajib`, `nilai_diizinkan?`, `aturan_validasi?`, `klasifikasi`, `kirim_ke_data_balikan`, `deskripsi`), `config_schema_version: 1`, `alasan` | 201/200 (menaikkan `endpoint_config_version`); 422: rujukan `{{endpoint.*}}` tanpa literal, endpoint Dukcapil tanpa `status_penerima_manfaat` (`required_metadata_missing`, M-R1), field tak dikenal |
| `listEndpoints` / `getEndpoint` | `GET /admin/v1/endpoints`, `…/{id}` | PA | — | 200; 404 |
| `createEndpoint` / `updateEndpoint` | `POST /admin/v1/endpoints`, `PUT …/{id}` | PA | `nama?` (1 sampai 80 karakter setelah trim, tanpa karakter kontrol; bila tidak dikirim saat buat, bawaannya `endpoint-<endpoint_id>`, saat ubah nama lama dipertahankan; unik global, tabrakan 422 `sudah_dipakai`), `provider_id`, `downstream_pool_id`, `parameter_literal` (termasuk `TRESHOLD`), `log_mode`, `metadata_fields[]` (`nama_field`, `tipe`, `wajib`, `nilai_diizinkan?`, `aturan_validasi?`, `klasifikasi`, `kirim_ke_data_balikan`, `deskripsi`), `config_schema_version: 1`, `alasan` | 201/200 (menaikkan `endpoint_config_version`); 422: rujukan `{{endpoint.*}}` tanpa literal, endpoint Dukcapil tanpa `status_penerima_manfaat` (`required_metadata_missing`, M-R1), field tak dikenal |



`UpstreamPoolConfig` membawa rentang KP-01 eksplisit sejak SHAA-280 (ADR-0001 §5a). Angka di bawah adalah keputusan Shu (2026-11-03) dan **final**; `KP01` di `backend/crates/webserver/src/api/tests.rs` menguji tabel ini terhadap dokumen yang di-generate, jadi mengubah satu batas berarti mengubah keduanya.

`jeda_min`, `jeda_maks`, `ambang_berdampingan`, `kuota_harian`, `rate_limit_per_jam`, `porsi_sync`, dan `provider_id` **wajib diisi tanpa `default`**: `POST` harus menyebut nilainya, dan `PUT` (penggantian penuh) tidak boleh mengisi field yang hilang dengan nilai bawaan server.

| Field | `minimum`–`maximum` | `default` |
|---|---|---|
| `kuota_harian` | ≥ 1, tanpa maksimum (seperti sebelum SHAA-280) | — (wajib) |
| `rate_limit_per_jam` | ≥ 1, tanpa maksimum (seperti sebelum SHAA-280) | — (wajib) |
| `porsi_sync` | 0–1 | — (wajib) |
| `margin_kuota` | 0,001–0,200 | 0,01 |
| `batas_percobaan` | 1–5 | 3 |
| `retry_backoff_base_detik` | 1–300 | 5 |
| `retry_backoff_cap_detik` | 1–3600, dan ≥ `retry_backoff_base_detik` (batas silang) | 300 |
| `retry_rasio` | 0–0,5 | 0,1 |
| `retry_min_per_jam` | 0–10.000 | 20 |
| `reset_kuota_jam` | 0–23 | 0 |
| `jeda_min` | 0–60.000, dan ≤ `floor(3.600.000 / rate_limit_per_jam)` (batas silang) | — (wajib) |
| `jeda_maks` | 0–60.000, dan ≤ `floor(3.600.000 / rate_limit_per_jam)`, serta ≥ `jeda_min` (batas silang) | — (wajib) |
| `ambang_berdampingan` | ≥ 1, tanpa maksimum | — (wajib) |

`floor(3.600.000 / rate_limit_per_jam)` adalah jarak rata-rata antar-permintaan yang diizinkan batas per jam, jadi jeda yang lebih panjang akan menurunkan pool di bawah `rate_limit_per_jam` dengan sendirinya. Batas statis 60.000 di atas hanya plafon untuk `rate_limit_per_jam` ≥ 60; pada 36.000 batas jedanya 100 ms. Contoh batas silang lain: `retry_backoff_cap_detik` tidak boleh di bawah `retry_backoff_base_detik`, dan `jeda_maks` tidak boleh di bawah `jeda_min`.

Batas silang di atas tidak bisa dinyatakan lewat `minimum`/`maximum` JSON Schema, jadi ditulis di `description` tiap field dan di `description` skema, lalu ditegakkan fungsi murni `UpstreamPoolConfig::validate() -> Result<(), Vec<FieldError>>` di `admin.rs` (satu `FieldError { field, message }` per field; semua pelanggaran dikembalikan sekaligus). Fungsi itu sudah ada dan ber-unit test; **wiring ke handler `create_upstream_pool`/`update_upstream_pool` (masih stub) menyusul di SHAA-175**, yang akan memetakan `Vec<FieldError>` ke 422.

`reset_kuota_zona` hanya punya `default: Asia/Jakarta` (tanpa rentang); `alasan` tanpa `default` (konteks, bukan setelan). `example` sengaja berbeda dari `default` agar tidak terbaca sebagai nilai yang dipakai server saat field kosong; entitas baca `UpstreamPool` tidak memuat `default`. Diuji `e2e_upstream_pool`, `upstream_pool_tanpa_default`, `validate_pool_*` (`backend/crates/webserver/src/api/tests.rs`).



### 3.3 Penonaktifan dan reaktivasi K-20 (ADR-0001 §3a; contract EN-01…EN-09)

Pola sama untuk enam entitas. Pratinjau memakai `GET` tanpa body dan hanya mengembalikan angka.

| Entitas | Pratinjau | Nonaktifkan | Aktifkan |
|---|---|---|---|
| Client | `previewDeactivateClient` `GET /admin/v1/clients/{id}/pratinjau-nonaktif` | `deactivateClient` `POST …/nonaktifkan` | `activateClient` `POST …/aktifkan` |
| Kredensial | `previewRevokeCredential` `GET /admin/v1/credentials/{id}/pratinjau-cabut` | `revokeCredential` `POST …/cabut` | `activateCredential` `POST …/aktifkan`: **selalu 409 `credential_revoked`** untuk kredensial `dicabut` (U-54b); penggantinya kredensial baru |
| Endpoint | `previewDeactivateEndpoint` | `deactivateEndpoint` | `activateEndpoint` |
| Downstream pool | `previewDeactivateDownstreamPool` | `deactivateDownstreamPool` | `activateDownstreamPool` |
| Upstream pool | `previewDeactivateUpstreamPool` | `deactivateUpstreamPool` | `activateUpstreamPool` |
| Provider | `previewDeactivateProvider` | `deactivateProvider` | `activateProvider` |

- Peran: PA. Body nonaktifkan/cabut: `{alasan}`. 404 untuk id tidak dikenal.
- Pratinjau 200 `PratinjauK20{akan_cancelled, akan_failed, dihitung_pada}`, tanpa `request_id`, NIK, atau payload, dan tidak disimpan. **Pratinjau upstream pool** menambah `upstream_aktif_terakhir_untuk[]` (`downstream_pool_id`, `nama`) bila pool itu upstream pool aktif terakhir bagi minimal satu downstream pool (ADR-0001 §3a.10), serta `dipakai_oleh_downstream_pool_count` (integer); dua angka tidak berubah.
- Nonaktifkan 200 `HasilK20{jumlah_cancelled, jumlah_failed, dilakukan_pada}`. Angka yang sama masuk audit konfigurasi. `in_flight` tidak dihitung.
- Aktifkan 200 entitas; hanya berlaku untuk request yang masuk sesudahnya. Tanpa dialog K-20.
- Cache entitas ≤30 s: copy dan deskripsi operasi tidak boleh menulis "seketika" (§3a.4).

### 3.4 Quota tracker (US-12)

| operationId | Method dan path | Peran | Respons |
|---|---|---|---|
| `getQuotaTracker` | `GET /admin/v1/kuota?upstream_pool_id=` | PA, OP (read-only) | 200 `[{upstream_pool_id, periode_mulai, periode_selesai, kuota_harian, kuota_efektif, terpakai_periode, sisa_periode, porsi_sync_maks, terpakai_sync_jam_berjalan, terpakai_jam_berjalan, rate_limit_per_jam, dihitung_pada}]`; tanpa NIK; 404 |

Sumber angka: `upstream_attempt_daily` / `transaction_log` (bukan counter Redis; KP-07). Nama field U.

### 3.4a Dashboard dan ambang alert (US-11; ADR-0006 §7)

| operationId | Method dan path | Peran | Request | Respons |
|---|---|---|---|---|
| `getDashboard` | `GET /admin/v1/dashboard?rentang=1h\|24h` | PA, OP (read-only) | Query `rentang` (default `1h`) | 200 `Dashboard{dihitung_pada, upstream_pools[{upstream_pool_id, nama, percobaan, galat[{error_class, jumlah}], antrean{queued, dispatched, in_flight}, umur_tertua_detik, keadaan, rute_dipilih}], webhook{terkirim, gagal_http, gagal_jaringan, ditolak_allowlist, gagal_internal}, dlq_pesan, data_balikan{tertunda, gagal_permanen}}`; 422 `rentang` di luar himpunan; **503 `service_unavailable`** dengan `Retry-After: 5` bila Prometheus tidak diisi (`POOLROUTER_PROMETHEUS_URL`), tidak terjangkau, melewati 2 detik, atau database gagal dibaca (semua 503 yang dijawab handler dasbor membawa `Retry-After: 5`; 503 dari gerbang sesi yang dipakai bersama semua operasi tidak) |
| `listAlertThresholds` | `GET /admin/v1/alert/ambang` | PA, OP | — | 200 `[{nama, nilai, satuan, batas_min, batas_maks, diubah_at}]`, urutan tetap (`kuota_peringatan`, `kuota_kritis`, `dlq_pesan`, `kredensial_sisa_hari`, `admin_mfa_aktif_min`); **503 `service_unavailable`** dengan `Retry-After: 5` bila database gagal dibaca |
| `updateAlertThreshold` | `PUT /admin/v1/alert/ambang/{nama}` | PA | `{nilai, alasan}` (alasan 10–500 karakter) | 200 `AmbangAlert`; 404 `nama` tidak dikenal; 422 `nilai` di luar rentang atau bukan bilangan bulat/dua desimal sesuai kunci, `kuota_peringatan` harus di bawah `kuota_kritis` (kode `urutan`), atau `alasan` buruk; satu baris `audit_konfigurasi` (nilai lama dan baru, alasan) di transaksi yang sama; **503 `service_unavailable`** dengan `Retry-After: 5` bila database atau penulisan audit gagal (perubahan dibatalkan) |

Dashboard: kueri PromQL tetap di kode (`admin/dasbor.rs`), tidak ada PromQL dari pengguna; label yang dibaca kembali di-parse (UUID, himpunan tertutup) sebelum dipakai. Seri tanpa data bernilai `null` dan tidak pernah `0` (field selalu ada, `null` dan wajib di skema); nol yang benar-benar diukur Prometheus tetap `0`. `galat` bernilai `null` bila `percobaan` `null`, dan `[]` bila ada percobaan tanpa galat. Angka hitungan memakai `increase()` Prometheus: seri baru dan seri sesudah restart proses bisa kehilangan kenaikan pertamanya, jadi `percobaan` dapat sedikit di bawah angka sebenarnya. Tidak ada baris audit pada sukses; peran yang ditolak mendapat 403 dan satu baris `audit_akses` sebelum kueri apa pun dikirim. Kuota tidak diulang di sini (`getQuotaTracker`). Gauge dari job controller yang hanya jalan di leader (kedalaman dan umur antrean, DLQ) dibaca lewat `* on(instance) group_left() (poolrouter_controller_leader == 1)`: controller yang kehilangan lock tetap mengekspor nilai terakhirnya sampai restart, dan nilai itu tidak boleh tampil sebagai angka kini. Bila tidak ada instance yang melapor leader 1, field-nya `null`.

Panel akun (ADR-0014 D10, bagian dari `upstream_pools[]` dengan `nama` dari `upstream_pool.nama`): `keadaan` (`tertutup` \| `istirahat` \| `terbuka` \| `setengah_terbuka`) adalah keadaan yang serinya bernilai 1 di `poolrouter_akun_keadaan` (kueri `Q_AKUN_KEADAAN`, join leader seperti gauge antrean), dan `rute_dipilih` adalah jumlah token yang diberikan pemilih rute ke akun itu dalam rentang (`increase(poolrouter_rute_pilih_total[rentang])` dijumlahkan per `upstream_pool_id`; counter webserver dan dispatcher, jadi tanpa join leader). Keduanya `null` tanpa data, seperti field lain. Porsi satu akun terhadap akun lain dibaca dengan membandingkan `rute_dipilih` antar akun satu provider; API tidak menghitung persentase. Downstream pool satu rute tidak menghitung `rute_dipilih` (jalur F0), jadi nilainya `null` untuk akun yang hanya melayani downstream pool satu rute.

Ambang: disimpan di `konfigurasi_platform` (`ambang_alert.<nama>`), diekspor controller sebagai gauge `poolrouter_ambang_alert{nama}`, dibandingkan aturan Prometheus statis (`deploy/compose/monitoring/aturan.yml`). Bawaan dan rentang (asumsi, ADR hanya memberi bawaan): `kuota_peringatan` 0,80 (0,50–0,99), `kuota_kritis` 0,95 (0,51–1,00; harus di atas `kuota_peringatan`, yang batas bawahnya 0,50), `dlq_pesan` 0 (0–10000), `kredensial_sisa_hari` 30 (1–365), `admin_mfa_aktif_min` 2 (1–10). Rentang yang sama ditegakkan trigger `tg_konfigurasi_f1`.

Leader controller: gauge `poolrouter_controller_leader` (tanpa label) bernilai 1 selama proses ini memegang advisory lock dan menjalankan job, 0 sesudah kehilangan lock; diisi setiap siklus penjadwal (10 detik). Saat siklus mendapati lock hilang, job `metrik_platform` dan job DLQ menimpa gauge mereka dengan `NaN` (trait `Recorder` di `metrics` 0.24 hanya punya `describe_*` dan `register_*`, tanpa operasi hapus; `PrometheusBuilder::idle_timeout` berlaku per builder dan per jenis metrik, jadi ikut mengenai gauge kuota webserver dan worker). Setiap aturan di `aturan.yml` dan setiap kueri dasbor yang membaca gauge job (`poolrouter_ambang_alert`, `poolrouter_antrean_*`, `poolrouter_kredensial_sisa_hari`, `poolrouter_admin_mfa_aktif`, `poolrouter_dlq_pesan`) menggabungkannya dengan `* on(instance) group_left() (poolrouter_controller_leader == 1)`, sehingga hanya seri dari leader sekarang yang dihitung, juga selama proses lama belum restart. Perubahan ambang lewat `updateAlertThreshold` sampai ke aturan lewat siklus leader berikutnya (paling lama 10 detik) lalu evaluasi aturan berikutnya, bukan saat PUT; selama tidak ada leader, aturan tidak membaca ambang dan diam, dan `PoolRouterAmbangTidakDiekspor` menyala. Join memakai label `instance` yang berbeda per replika controller (satu target scrape per replika).

### 3.4b Katalog metrik rute multi akun (ADR-0014 D10)

Lima seri, semua dengan label dari himpunan tertutup (UUID, atau kode kawat downstream); tidak ada secret, NIK, atau teks bebas. Nama dan label hidup di `poolrouter_core::rute::metrik` (counter dan gauge) dan `poolrouter_core::platform_metrik` (job controller).

| Seri | Jenis | Label | Ditulis oleh | Arti |
|---|---|---|---|---|
| `poolrouter_sync_tanpa_akun_total` | counter | `downstream_pool_id`, `kode` (`quota_exhausted`, `sync_share_exhausted`, `service_unavailable`) | webserver | Keputusan routing sync saat tidak ada akun yang bisa melayani (D6 butir 2); satu-satunya jejak 503 kesehatan, yang tidak punya baris `request` |
| `poolrouter_akun_transisi_total` | counter | `upstream_pool_id`, `ke` (keadaan baru), `sebab` (`rate_limit`, `kuota_provider`, `auth`, `gagal_beruntun`, `probe_gagal`, `probe_berhasil`) | webserver, worker | Satu perubahan keadaan kesehatan yang dilaporkan `sehat_catat.lua` |
| `poolrouter_rute_pilih_total` | counter | `downstream_pool_id`, `upstream_pool_id`, `peran` (`utama`, `limpahan`, `probe`) | webserver, dispatcher | Satu token yang diberikan di jalur multi rute. `utama` = akun pertama dalam urutan pemilih; `limpahan` = akun lain karena yang sebelumnya menolak atau terblokir putaran itu; `probe` = token itu probe half-open. Downstream pool satu rute tidak menghitung |
| `poolrouter_akun_keadaan` | gauge 0/1 | `upstream_pool_id`, `keadaan` (`tertutup`, `istirahat`, `terbuka`, `setengah_terbuka`) | controller leader, tiap 10 detik | Empat seri per upstream pool, yang bernilai 1 adalah keadaan tersimpan di `pr:sehat:{<pool>}` (kunci hilang = `tertutup`). `NaN` bila Redis tidak terbaca atau leader kehilangan lock |
| `poolrouter_rute_akun_tersedia` | gauge | `downstream_pool_id` | controller leader, tiap 10 detik | Berapa rute aktif (sakelar rute hidup, upstream pool aktif, downstream pool aktif) yang akunnya bisa menerima request sekarang. Dibaca seperti gerbang token: `tertutup` dan `setengah_terbuka` dihitung; `istirahat` dan `terbuka` dihitung setelah `sampai` lewat (request berikutnya menjadi probe), karena keadaan tersimpan tidak dibersihkan oleh waktu, hanya oleh lalu lintas. **Hanya untuk downstream pool dengan dua rute aktif atau lebih**, karena jalur satu rute memakai skrip F0 yang tidak pernah membaca kesehatan; selain itu, dan bila ada akun yang tidak terbaca, `NaN`. Alert `PoolRouterSemuaAkunTerbuka` = nilai 0 selama 5 menit tanpa putus (`deploy/compose/monitoring/aturan.yml`); karena gauge kembali tersedia begitu jeda lewat, dan jeda buka karena 5xx dan timeout tumbuh berlipat (30 s, 60, 120, ...), alert biasanya menyala sekitar 10 sampai 15 menit sesudah gangguan mulai (401/403 lebih singkat). `poolrouter_akun_keadaan` dan `keadaan` di dasbor menampilkan keadaan tersimpan, bukan keadaan efektif menurut gerbang |

Gauge job dibaca dengan `* on(instance) group_left() (poolrouter_controller_leader == 1)` dan ditimpa `NaN` saat controller kehilangan lock, seperti gauge antrean (§3.4a). Counter tidak digabung dengan leader: ditulis webserver, worker, dan dispatcher, bukan job.

### 3.5 Log, audit akses, ekspor (US-14, 16; ADR-0003 §3.6b, §3.6d, §3.6e)

| operationId | Method dan path | Peran | Request | Respons |
|---|---|---|---|---|
| `searchLog` | `POST /admin/v1/log/cari` | OP, AU | `{dari, sampai, kode_transaksi?, queue_id?, client_id?, status_akses?, kursor?}` (rentang waktu wajib; `POST` agar filter tidak masuk access log) | 200 `LogPage{baris[{nik, requested_at, status_akses, kode_transaksi, queue_id, client_id, client_nama, provider_id, sumber}], kursor?, di_luar_retensi_online}`; `sumber` selalu `online` di sini; `di_luar_retensi_online` benar bila `dari` lebih tua dari jendela online (`retensi_online_hari`, 90 hari [asumsi Q-02]); `nik` tersamar (`************1234`) untuk OP, dibentuk server. Parameter yang memuat NIK atau potongannya → 403 `nik_search_forbidden`, tercatat `forbidden`. 422. Satu baris `audit_akses` per panggilan (`cari_log`) |
| `getLogEntry` | `GET /admin/v1/log/{kode_transaksi}` | OP, AU | — | 200 `LogEntry` (tersamar untuk OP); 404; baris `lihat_log` |
| `searchLogByNik` | `POST /admin/v1/auditor/log/cari-nik` | AU | `{nik: "^[0-9]{16}$", dari, sampai, kursor?, alasan: 10..500}` | 200 `LogPage` (NIK utuh; tanpa payload/metadata Rahasia); setiap baris membawa `sumber`: `online` atau `arsip` (baris dari restore `siap` milik pemanggil sendiri, `arsip_pulih`) dan `provider_id` (konsol mengisi form restore dari situ); 403 peran lain (`forbidden`); 422 tanpa NIK utuh, wildcard, atau prefiks; 503 `service_unavailable` bila server tidak memegang kunci HMAC NIK. Tepat satu baris `audit_akses` `cari_nik` (sumber `online`) per panggilan, termasuk pindah halaman dan hasil kosong, ditambah satu baris `cari_nik` dengan `sumber = arsip` dan `target_restore_id` per restore yang dikonsultasikan. HMAC NIK di baris audit berkunci dan berversi (`kunci_hmac_versi`) |
| `createArsipRestore` | `POST /admin/v1/auditor/arsip/restore` | AU, MFA segar; paling banyak 5 permintaan `antre`/`berjalan`/`siap` per auditor (setelan `restore_aktif_maks_per_auditor`) | `{provider_id, dari, sampai (date, WIB, inklusif), nik?: "^[0-9]{16}$", alasan: 10..500}`; dengan NIK rentang ≤ 12 bulan, tanpa NIK ≤ 7 hari (`restore_rentang_dengan_nik_maks_bulan`, `restore_rentang_tanpa_nik_maks_hari`; divalidasi handler, trigger hanya lapis kedua) | 202 `{restore_id, status: antre}`; 403 peran lain (`forbidden`) atau MFA tidak segar (`mfa_required`); 404 provider tidak dikenal; 409 `hmac_key_unavailable` (objek dalam rentang memakai versi kunci NIK yang tidak dipegang server) atau `active_restore_limit_reached` (auditor sudah di batas permintaan aktif, ditegakkan basis data per auditor); 422 `validation_error` (`nik` `format`, `alasan` `rentang`, `sampai` `rentang` atau `rentang_terlalu_panjang` dengan `batas`); 503 bila kunci HMAC NIK belum dipasang. Satu transaksi menulis baris `minta_restore` (alasan, NIK tersamar, HMAC berkunci) dan baris permintaan; NIK utuh tidak pernah disimpan atau dikirim ke broker. Dengan NIK, `nik_hmac_per_versi` selalu larik (satu HMAC per versi kunci di manifest rentang itu), tidak pernah NULL |
| `listArsipRestore` | `GET /admin/v1/auditor/arsip/restore?status=&kursor=` | AU (tanpa step-up) | Query `status` (`antre`, `berjalan`, `siap`, `gagal`, `kedaluwarsa`), `kursor` | 200 `ArsipRestorePage{baris[{restore_id, provider_id, dari, sampai, nik_tersamar?, status, diminta_at, siap_at?, kedaluwarsa_at?, jumlah_baris_pulih?, error_terakhir?}], kursor?}`: hanya permintaan milik pemanggil, terbaru dulu, 50 per halaman, urutan total `(diminta_at, restore_id)`; tidak pernah `nik`, HMAC, atau alasan; 403; 422 `status` atau `kursor` tidak valid |
| `listProvidersAuditor` | `GET /admin/v1/auditor/providers` | AU (tanpa step-up) | — | 200 `ProviderAuditorPage{baris[{provider_id, nama}]}` urut nama; hanya id dan nama (auditor tidak punya akses ke daftar provider konsol); 401; 403 peran lain (`forbidden`) |
| `openPayload` | `POST /admin/v1/auditor/payload` | AU | `{request_id \| kode_transaksi, alasan: 10..500}` (salah satu) | 200 `PayloadView`; 403; 404; 422. Satu baris `lihat_payload` per pembukaan; tanpa cache |
| `exportLogAuditor` | `POST /admin/v1/auditor/log/ekspor` | AU | `{nik, dari, sampai, alasan: 10..500}` | 200 `text/csv; charset=utf-8`, `Content-Disposition: attachment; filename="ekspor-log-<audit_id>.csv"`, `Cache-Control: no-store`, `Repr-Digest: sha-256=:<base64>:`; kolom: `nik`, `requested_at`, `status_akses`, `kode_transaksi`, `queue_id`, `client_id`; 403; 422 `export_too_large` (>10.000 baris, tanpa berkas, baris audit `ditolak`) atau validasi |
| `searchAuditAkses` | `POST /admin/v1/auditor/audit-akses/cari` | AU | `{dari, sampai (≤31 hari), pengguna_id?, aksi?, hasil?, kursor?}` | 200 kolom `audit_akses` tanpa `nik_hmac`; 403; 422. Baris `lihat_audit` per panggilan. Tidak ada endpoint ubah/hapus |

Contoh R-18 di spec: respons `exportLogAuditor` dengan keempat header dan 422 `export_too_large`.

## 4. Enum bersama

Ditranskripsi ke `crates/webserver/src/api/enums.rs` dari contract v0.7.10 (tanpa TODO tersisa):

| Enum | Nilai | Rujukan |
|---|---|---|
| `ApiStatus` | `queued`, `processing`, `done`, `failed`, `expired`, `cancelled` | ADR-0001 §4.1; contract §3.2.4 |
| `FailureReason` | `retries_exhausted`, `provider_error`, `sync_timeout`, `object_inactive` | §3.2.5 |
| `CancelReason` | `cancelled_by_client`, `client_inactive`, `credential_inactive`, `endpoint_inactive`, `pool_inactive`, `provider_inactive` | §3.2.3 |
| `RateLimitKode` | `quota_exhausted`, `sync_share_exhausted`, `too_many_rejections` | ADR-0001 §5a.7 |
| `BahasaUi` | `id`, `en` | Addendum A §7.2 |
| `JendelaKuota` | `bergulir_24j`, `kalender` | KP-01; CHECK skema `main` |
| `Peran` | `auditor`, `operator`, `platform_admin`, `client_owner` | contract §8.1 |
| `StatusKredensial` | `aktif`, `kedaluwarsa`, `dicabut` | EN-02/EN-03 |
| `HasilWebhook` | `terkirim`, `gagal_http`, `gagal_jaringan`, `ditolak_allowlist`, `gagal_internal` | CHECK skema `main` |
| `KelasErrorWebhook` | `timeout`, `koneksi`, `rate_limit_provider`, `respons_tidak_valid`, `tls`, `provider_sementara` | contract §3.2.5 |

`Me.peran`, `Credential.status`, `WebhookLog.hasil`, dan `WebhookLog.error_class`
adalah **enum tertutup**, bukan `String`.

Nilai `reject_reason` (`validasi_gagal`, `metadata_tidak_valid`, `kuota_habis`, `porsi_sync_habis`, `objek_nonaktif`) tidak menjadi enum sendiri; mereka muncul sebagai `kode` di `ProblemKode`. Nilai `reject_reason` yang tersimpan di database tetap memakai nama Indonesia; yang berubah hanya nama di respons API (2026-11-20).

## 5. Tabel story → operationId (BRD v0.17 §7)

Semua story F0 yang punya permukaan API. Story tanpa permukaan API tercantum di bagian bawah.

| Story | Operasi |
|---|---|
| US-01 Daftarkan provider | `listProviders`, `getProvider`, `createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint` (nilai `TRESHOLD` di `parameter_literal`) |
| US-02 Secret storage | `listSecrets`, `putSecret`, `deleteSecret` |
| US-03 Rule validasi bawaan | `createProvider`, `updateProvider` (rule); perilaku tolak: 400/422 pada `submitSync`, `enqueueAsync`; limiter penolakan: 429 `too_many_rejections` pada keduanya; ubah limiter: `createClient`, `updateClient` |
| US-04 Upstream pool | `listUpstreamPools`, `getUpstreamPool`, `createUpstreamPool`, `updateUpstreamPool`; nonaktif lewat US-20 |
| US-05 Downstream pool | `listDownstreamPools`, `getDownstreamPool`, `createDownstreamPool`, `updateDownstreamPool` |
| US-06 Webhook dan kredensial | `createClient`, `setClientEndpoints`, `createCredential`, `listCredentials`, `getWebhookConfig`, `putWebhookConfig`, `rotateWebhookSecret`, `listWebhookLog`, `listWebhookAllowlist`, `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry`; akses ke pool yang tidak ditugaskan: 404 pada `submitSync`/`enqueueAsync` |
| US-07 Kirim massal async | `enqueueAsync` (+ `Idempotency-Key`), `getEndpointContract`; hasil lewat US-17 |
| US-08 Validasi sync | `submitSync` |
| US-09 429 kuota habis | 429 pada `submitSync` dan `enqueueAsync` (`quota_exhausted`, `sync_share_exhausted`, `too_many_rejections` + `Retry-After`) |
| US-12 Quota tracker | `getQuotaTracker` |
| US-14 Pencarian log online | `searchLogByNik`, `searchLog` (`di_luar_retensi_online`) |
| US-14B Pencarian arsip (ADR-0006 §8) | `createArsipRestore`, `listArsipRestore`, `listProvidersAuditor`, `searchLogByNik` (`LogBaris.sumber`, `LogBaris.provider_id`) |
| US-15 Kontrak metadata | `createEndpoint`, `updateEndpoint` (`metadata_fields`), `getEndpointContract`; tolak `invalid_metadata` pada `submitSync`/`enqueueAsync` |
| US-16 Kontrol akses log NIK dan audit | `searchLog`, `getLogEntry`, `searchLogByNik`, `openPayload`, `exportLogAuditor`, `searchAuditAkses` |
| US-17 Polling dan webhook | `getRequest`, `webhooks.requestTerminal` |
| US-18 Autentikasi client | `issueToken`; skema `oauth2`/`apiKey` pada semua operasi downstream; 401 |
| US-19 Pembatalan oleh client | `cancelRequest` |
| US-20 Pembatalan massal | `previewDeactivate*`, `deactivate*`, `previewRevokeCredential`, `revokeCredential`, `activate*` (enam entitas, §3.3); webhook `cancelled` lewat `webhooks.requestTerminal` |
| US-21 TTL dan `expired` | `getRequest` (`status: expired`), `webhooks.requestTerminal`; TTL di `createDownstreamPool`/`updateDownstreamPool` |
| US-22 Anti-pola NIK | `createUpstreamPool`, `updateUpstreamPool` (`jeda_min`, `jeda_maks`, `ambang_berdampingan`); tanpa permukaan API client |
| US-23 Log transaksi | Tanpa operasi sendiri; dibaca lewat `searchLog`, `getLogEntry`, `searchLogByNik` |
| A-01 WCAG 2.2.1 (SHAA-200) | `getSesi`, `perpanjangSesi` |
| i18n (Addendum A, SHAA-214) | `getMe`, `updatePreferensi` |

Bukan story F0 di §7 v0.17, jadi tidak dipetakan: US-10 (F2), US-11 dan US-13 (F1), lihat §9 dan §14 BRD. Autentikasi UI (`login`, `logout`) tidak ditautkan ke story F0; keduanya diturunkan dari ADR-0003 §3.6.

## 6. Yang dikerjakan dan belum

Sudah dikompilasi: generator `openapi-gen`, seluruh tipe `Problem`/`ProblemAdmin`,
dan handler `utoipa` beserta stub yang mengembalikan 501. `make openapi` menghasilkan
kedua YAML; `make test-rust` hijau. Gate penuh `make setup test lint` dijalankan pada
hash yang di-review (lihat komentar issue untuk hash dan exit code per target).

`enqueueAsync` memakai path `/v1/endpoints/{endpoint_id}/async` (U-4, diputuskan).
Penolakan yang masih terbuka dicatat di tabel §7.

## 7. Keputusan review (U-1…U-16 sudah ditutup)

Semua butir di bawah sudah diputuskan oleh Shu dan berlaku di YAML. Tabelnya
dipertahankan sebagai riwayat keputusan, bukan permintaan baru.

| # | Pertanyaan | Keputusan |
|---|---|---|
| U-1 | Daftar `kode` tambahan (§1.1), khususnya satu `unauthenticated` untuk semua 401 | **Diterima.** Satu kode; rincian penyebab hanya di metrik MT-03 |
| U-2 | Nama header API key | **Diterima:** `X-API-Key` |
| U-3 | `issueToken` memakai problem+json (R-10) bukan `{"error": …}` RFC 6749 §5.2 | **Diterima:** problem+json plus field `error` yang kompatibel RFC 6749 |
| U-4 | Endpoint dipilih lewat path (`/v1/endpoints/{endpoint_id}/sync\|async`) bukan body. Sidik idempotensi memakai `downstream_endpoint_id`, dan kontrak input berbeda per endpoint | **Diterima:** path. `EndpointContract` tidak lagi memuat `mode_diizinkan`; mode ditentukan path |
| U-5 | 202 untuk request baru, 200 untuk replay idempoten | **Diterima:** ya |
| U-6 | Nama properti hasil: `hasil` | **Diterima:** `result`, konsisten di sync, polling, dan webhook. **Keputusan owner 2026-11-21 (API downstream saja, tanpa nama lama):** semua nama dan nilai kabel yang didefinisikan PoolRouter memakai bahasa Inggris. `hasil`→`result`, `skor`→`score`, `sesuai`/`tidak_sesuai`→`match`/`mismatch`, path `/kontrak`→`/contract` (`getEndpointContract`), `field_input`→`input_fields`, `field_metadata`→`metadata_fields`, `nama`/`nama_field`→`name`, `tipe`→`type`, `wajib`→`required`, `nilai_diizinkan`→`allowed_values`, `deskripsi`→`description`, `versi`→`version`, `jenis_objek`→`object_kind`, `jumlah_nama_tidak_cocok`→`withheld_name_count`, header `poolrouter-secret-versi`→`poolrouter-secret-version`, header `Referensi-Client`→`Client-Reference`, label contoh `aturan_dilanggar`→`rule_violation`, anggota 409 `status_api`→`current_status`, dan nama komponen OpenAPI (`JenisObjek`→`ObjectKind`, `JumlahNamaTidakCocok`→`WithheldNameCount`, `LocSegmen`→`LocSegment`, `ProblemKodeDown`→`ProblemCode`, `TipeToken`→`TokenType`, `ValidasiErrorDown`→`ValidationErrorItem`, `Problem400Down`/`Problem401Down`/`Problem404Down`→`Problem400`/`Problem401`/`Problem404`, `Problem403ObjekNonaktif`→`Problem403ObjectInactive`, `Problem503Layanan`→`Problem503ServiceUnavailable`; tiga yang dipakai bersama ikut berganti nama di `admin-api.yaml`). Nilai yang tersimpan di database dan API admin tidak berubah; terjemahan hanya di batas API downstream. Ini perubahan breaking yang disengaja (belum ada konsumen): `oasdiff-breaking` menandainya terhadap baseline lama |
| U-7 | Penugasan client ↔ endpoint belum dimodelkan di acuan | **Diterima:** `setClientEndpoints`; `endpoint_ids` `minItems: 0`, set kosong mencabut semua penugasan. Jalur baca `getClientEndpoints` sudah ada, mengembalikan skema `ClientEndpoints` yang sama |
| U-8 | Kode untuk 429 "rate limit jam berjalan penuh" pada sync | **Diterima:** satu kode `sync_share_exhausted` untuk porsi sync maupun rate limit jam berjalan (satu kode, seperti enum tertutup `RateLimitKode`) |
| U-9 | Lokasi kesalahan template di `errors[{loc, type, msg, ctx}]` | **Diterima:** `loc` = lokasi sebagai array; `ctx.limit` = parameter angka aturan; `ctx.line` dan `ctx.column` = posisi di template |
| U-10 | Daftar request milik client untuk CO tidak punya story F0 | **Diterima:** tidak dimasukkan |
| U-11 | Pembacaan audit konfigurasi di UI tidak ada di lingkup issue | **Diterima:** tidak dimasukkan |
| U-12 | Bentuk `client_id` di kabel (SHAA-198 bagian 1b) | **Diputuskan Shu:** UUID `client.client_id`, bukan `client.nama` (nama bisa diubah dan berspasi). `sub` JWT dan label metrik `client_id` memakai UUID yang sama. `TokenRequest.client_id` mendapat `format: uuid`. `client_id` yang tidak bisa di-parse → 401 `unauthenticated` tanpa query DB |
| U-13 | Format API key dan lookup | **Diputuskan Shu:** `pr_<credential_id 32 hex>_<secret 256 bit base64url>`. `kunci_hash` = SHA-256 atas bagian secret saja. Lookup dari `credential_id`, bandingkan waktu-konstan; format rusak → 401 tanpa query DB. Lolos bila jenis API key, aktif, `kedaluwarsa_at` > now, dan client aktif. Client secret: lookup dari `client_id`, argon2id terhadap ≤ 2 kredensial aktif yang belum kedaluwarsa. Pembangkit dan parser satu kali di `core::kredensial` (dipakai juga SHAA-196); `CredentialSecret.secret` untuk API key berisi string `pr_…` lengkap |
| U-14 | Kunci JWT dan `kid` | **Diputuskan Shu:** `POOLROUTER_JWT_SIGNING_KEY` berisi PEM PKCS#8 (base64 dari PEM dalam satu token, atau PEM mentah; ADR-0013), atau `POOLROUTER_JWT_SIGNING_KEY_FILE` sebagai cadangan; Ed25519 → EdDSA (default), P-256 → ES256, jenis lain → gagal start. `kid` = JWK thumbprint RFC 7638 (SHA-256, base64url). `POOLROUTER_JWT_VERIFY_KEY` (atau `_FILE`) opsional, PEM kunci publik, untuk rotasi (§5a.5). Algoritma diambil dari kunci, bukan header; `kid` tak dikenal → 401; leeway 60 s |
| U-15 | Alamat dan throttle token | **Diputuskan Shu:** `POOLROUTER_API_ADDR` default `127.0.0.1:8081`, `POOLROUTER_ADMIN_ADDR` default `127.0.0.1:9090`; compose men-set `0.0.0.0` di jaringan internal tanpa port host untuk 9090. Throttle endpoint token wajib di Redis untuk F0 (kunci terpisah per `client_id` dan per IP; Redis mati → 503 fail-closed). `gcra.rs` in-process hanya transisi sampai bagian 2; R-05 (throttle) baru diklaim lulus setelah bagian 2 |

| U-16 | Pencabutan kredensial dan token yang sudah terbit (SHAA-198 bagian 1b) | **Diputuskan Shu:** klaim privat `cid` = `credential_id` yang menerbitkan token. `cid` wajib saat terbit dan verifikasi; tanpa `cid` atau `cid` bukan UUID → 401. Bearer lolos hanya bila client aktif **dan** kredensial `cid` milik `sub`, berjenis client secret, `status = aktif`, dan `kedaluwarsa_at` > now. Pencabutan satu secret karena itu membatalkan token yang terbit darinya, paling lama 30 s (TTL cache), tanpa denylist `jti`. `access_token` tetap opak bagi client, jadi kontrak tidak berubah |

Sumber U-12…U-15: keputusan Shu, komentar `01a1a57e-a4df-7720-b3af-2410e5c74294` di SHAA-198 (2026-11-04 07.38 UTC). Sumber U-16: keputusan Shu, komentar `01a1a5da-6cb9-7300-9fae-c83ee7f65a3f` di SHAA-198 (2026-11-04 09.18 UTC). Semuanya akan masuk revisi ADR-0001 §5a.5 berikutnya.

Cek terhadap UI (layar, copy) tidak saya lakukan di dokumen ini; itu bagian review Fitcher.
