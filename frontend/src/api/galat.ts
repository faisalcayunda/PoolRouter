import type { Problem, ValidasiErrorAdmin } from './client';

/**
 * One error item of an admin 422/409 body: `{ loc, type, msg, ctx? }`. The server `type` is English
 * (Pydantic-style); the console catalogue keys below the form namespaces predate it and stay as
 * they are, so this one table is the only place that knows both. A type without an entry is its
 * own key, which the catalogue then falls back from.
 */
export const KUNCI_KATALOG: Record<string, string> = {
  missing: 'wajib',
  extra_forbidden: 'tidak_dikenal',
  string_type: 'tipe_salah',
  string_pattern_mismatch: 'format',
  enum: 'nilai_tidak_diizinkan',
  string_too_short: 'terlalu_pendek',
  string_too_long: 'terlalu_panjang',
  value_error: 'tidak_valid',
  out_of_range: 'rentang',
  range_too_long: 'rentang_terlalu_panjang',
  already_exists: 'sudah_dipakai',
  client_required: 'butuh_client',
  expired: 'lewat',
  not_allowed: 'tidak_diizinkan',
  not_found: 'tidak_ditemukan',
  does_not_exist: 'tidak_ada',
  duplicate: 'duplikat',
  one_required: 'wajib_pilih_satu',
  too_common: 'terlalu_umum',
  same_as_current: 'sama_dengan_lama',
  literal_missing: 'literal_tidak_ada',
  looser_than_provider: 'lebih_longgar_dari_provider',
  required_metadata_missing: 'metadata_wajib_hilang',
  template_unbalanced: 'template_tidak_seimbang',
  template_secret_missing: 'template_secret_tidak_ada',
  template_parameter_missing: 'template_parameter_tidak_ada',
  template_placeholder_unknown: 'template_placeholder_tidak_dikenal',
  return_data_invalid: 'data_balikan_tidak_sah',
  return_data_schema_too_old: 'data_balikan_skema_terlalu_tua',
  return_data_schema_too_new: 'data_balikan_skema_terlalu_baru',
  config_schema_version_unsupported: 'config_schema_version_tidak_didukung',
  allocation_exceeded: 'alokasi_kelebihan',
  invalid_order: 'urutan',
  not_for_http: 'tidak_untuk_http',
  not_for_mode: 'tidak_untuk_mode',
  invalid_pem: 'pem_tidak_sah',
  too_large: 'terlalu_besar',
  invalid_count: 'jumlah',
  invalid_pin: 'pin_tidak_sah',
  repeated: 'ganda',
  provider_mismatch: 'provider_berbeda',
  at_least_one_active: 'minimal_satu_aktif',
  multi_route_allocation_unsupported: 'alokasi_multi_rute_belum_didukung',
  required_for_version_2: 'required_untuk_versi_2',
  invalid_tls_material: 'tidak_sah',
  role_already_held: 'peran_sudah_ada',
  role_not_held: 'peran_tidak_ada',
  already_active: 'sudah_aktif',
  already_inactive: 'sudah_nonaktif',
  no_mfa: 'mfa_tidak_ada',
  no_sso_link: 'sso_tidak_ada',
  password_changed: 'password_berubah',
  password_login_disabled: 'kata_sandi_dimatikan',
  sso_disabled: 'sso_tidak_aktif',
  already_linked: 'sudah_tertaut',
  not_linked: 'tidak_tertaut',
};

/** `loc` as a slash path without a leading slash: `['peran', 0, 'berlaku_sampai']` is `peran/0/berlaku_sampai`. */
export function fieldDari(e: ValidasiErrorAdmin): string {
  return e.loc.map(String).join('/');
}

/** The console catalogue key suffix of an item's server `type`. */
export function kodeDari(e: Pick<ValidasiErrorAdmin, 'type'>): string {
  return KUNCI_KATALOG[e.type] ?? e.type;
}

/** Numeric bound of the violated rule (`ctx.limit`), when the server sent one. */
export function batasDari(e: ValidasiErrorAdmin): number | undefined {
  const v = e.ctx?.limit;
  return typeof v === 'number' ? v : undefined;
}

/** Template position (`ctx.line`, `ctx.column`) of a provider template error. */
export function posisiDari(e: ValidasiErrorAdmin): { baris: number; kolom: number } | undefined {
  const { line, column } = e.ctx ?? {};
  return typeof line === 'number' && typeof column === 'number'
    ? { baris: line, kolom: column }
    : undefined;
}

/** Name of the parameter or secret a template referenced that does not exist (`ctx.name`). */
export function namaDari(e: ValidasiErrorAdmin): string | undefined {
  const v = e.ctx?.name;
  return typeof v === 'string' ? v : undefined;
}

/**
 * The sub-case of a 409 state conflict (`sso_state_conflict`, `user_state_conflict`): the one
 * `errors[]` item the server puts there, as a catalogue key suffix. `null` when the body has none.
 */
export function keadaanDari(problem: Problem | null | undefined): string | null {
  const e = problem?.errors?.[0];
  return e ? kodeDari(e) : null;
}
