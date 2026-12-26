import type { Endpoint, EndpointConfig, Problem, Schemas } from '../../api/client';
import { batasDari, fieldDari, kodeDari, namaDari } from '../../api/galat';

/**
 * Model form endpoint dan kontrak metadata (S04b, S07b, ARC-103). `PUT /endpoints/{id}` adalah
 * penggantian penuh (V-03): daftar `metadata_fields` dan `parameter_literal` dikirim utuh dari draft
 * setiap kali disimpan. Server tetap penjaga terakhir (aturan M-R1, log_mode terhadap provider);
 * di sini hanya pemeriksaan murah yang bisa dilakukan tanpa server.
 */

export type LogMode = Schemas['LogMode'];
export type TipeMetadata = Schemas['TipeMetadata'];
export type KlasifikasiMetadata = Schemas['KlasifikasiMetadata'];
export type MetadataFieldDef = Schemas['MetadataFieldDef'];

export const LOG_MODE: readonly LogMode[] = ['metadata_only', 'full_payload'];
export const TIPE_METADATA: readonly TipeMetadata[] = [
  'string',
  'integer',
  'boolean',
  'date',
  'enum',
];
export const KLASIFIKASI: readonly KlasifikasiMetadata[] = ['Internal', 'Terbatas', 'Rahasia'];

/** Batas kontrak: `EndpointConfig.alasan` 10..500, `nama_field` paling banyak 64 karakter. */
export const ALASAN_MIN = 10;
export const ALASAN_MAKS = 500;
export const NAMA_FIELD_MAKS = 64;
export const NAMA_FIELD_POLA = /^[a-z][a-z0-9_]*$/;
/** `EndpointConfig.nama`: opsional, 1..80 karakter setelah dipangkas, tanpa karakter kontrol. */
export const NAMA_ENDPOINT_MAKS = 80;
// eslint-disable-next-line no-control-regex -- sengaja: nama endpoint tidak boleh memuat karakter kontrol.
const KARAKTER_KONTROL = /[\u0000-\u001f\u007f]/;

/** Satu baris field metadata di form. `key` stabil supaya hapus/tambah tidak mengacak fokus. */
export interface MetadataRowDraft {
  key: number;
  nama_field: string;
  tipe: TipeMetadata;
  wajib: boolean;
  klasifikasi: KlasifikasiMetadata;
  kirim_ke_data_balikan: boolean;
  deskripsi: string;
  /** Daftar dipisah koma; hanya dikirim untuk tipe `enum`. */
  nilai_diizinkan: string;
  /** Kosong = tidak dikirim. */
  aturan_validasi: string;
}

export interface EndpointDraft {
  /** Opsional; kosong = tidak dikirim (server memberi `endpoint-<id>` saat buat, menjaga nama lama saat ubah). */
  nama: string;
  provider_id: string;
  downstream_pool_id: string;
  log_mode: LogMode;
  /** Satu `NAMA=nilai` per baris. */
  parameter_literal: string;
  metadata_fields: MetadataRowDraft[];
  alasan: string;
}

export type TopField = keyof EndpointDraft;
export type RowField = Exclude<keyof MetadataRowDraft, 'key'>;

export interface FieldIssue {
  /** Kunci pesan di `endpoint.form.error.*`. */
  kode: string;
  nama?: string | null;
  batas?: number | null;
}

export interface DraftErrors {
  fields: Partial<Record<TopField, FieldIssue>>;
  /** Galat per baris metadata, dikunci dengan `key` baris. */
  rows: Record<number, Partial<Record<RowField, FieldIssue>>>;
}

/** Urutan field di layar; fokus pindah ke field salah pertama menurut urutan ini. */
export const FIELD_ORDER: readonly TopField[] = [
  'nama',
  'provider_id',
  'downstream_pool_id',
  'log_mode',
  'parameter_literal',
  'metadata_fields',
  'alasan',
];
export const ROW_ORDER: readonly RowField[] = [
  'nama_field',
  'tipe',
  'wajib',
  'klasifikasi',
  'kirim_ke_data_balikan',
  'deskripsi',
  'nilai_diizinkan',
  'aturan_validasi',
];

export const emptyErrors = (): DraftErrors => ({ fields: {}, rows: {} });

export function hasErrors(errors: DraftErrors): boolean {
  return Object.keys(errors.fields).length > 0 || Object.keys(errors.rows).length > 0;
}

export function errorCount(errors: DraftErrors): number {
  return (
    Object.keys(errors.fields).length +
    Object.values(errors.rows).reduce((n, row) => n + Object.keys(row).length, 0)
  );
}

let nextKey = 1;

export function emptyRow(): MetadataRowDraft {
  return {
    key: nextKey++,
    nama_field: '',
    tipe: 'string',
    wajib: false,
    klasifikasi: 'Internal',
    kirim_ke_data_balikan: false,
    deskripsi: '',
    nilai_diizinkan: '',
    aturan_validasi: '',
  };
}

export function emptyDraft(): EndpointDraft {
  return {
    nama: '',
    provider_id: '',
    downstream_pool_id: '',
    log_mode: 'metadata_only',
    parameter_literal: '',
    metadata_fields: [],
    alasan: '',
  };
}

function rowFromDef(def: MetadataFieldDef): MetadataRowDraft {
  return {
    key: nextKey++,
    nama_field: def.nama_field,
    tipe: def.tipe,
    wajib: def.wajib,
    klasifikasi: def.klasifikasi,
    kirim_ke_data_balikan: def.kirim_ke_data_balikan,
    deskripsi: def.deskripsi,
    nilai_diizinkan: (def.nilai_diizinkan ?? []).join(', '),
    aturan_validasi: def.aturan_validasi ?? '',
  };
}

/** Isi form dari endpoint yang dibaca; `alasan` selalu kosong (alasan tidak dibawa antar versi). */
export function draftFromEndpoint(endpoint: Endpoint): EndpointDraft {
  return {
    nama: endpoint.nama,
    provider_id: endpoint.provider_id,
    downstream_pool_id: endpoint.downstream_pool_id,
    log_mode: endpoint.log_mode,
    parameter_literal: Object.entries(endpoint.parameter_literal)
      .map(([nama, nilai]) => `${nama}=${nilai}`)
      .join('\n'),
    metadata_fields: endpoint.metadata_fields.map(rowFromDef),
    alasan: '',
  };
}

/** `NAMA=nilai` per baris; baris kosong dilewati. Nilai boleh memuat `=` (dipotong di yang pertama). */
export function parseParameterLiteral(
  text: string,
): { ok: true; value: Record<string, string> } | { ok: false; kode: string; nama: string } {
  const value: Record<string, string> = {};
  for (const raw of text.split('\n')) {
    const line = raw.trim();
    if (!line) continue;
    const eq = line.indexOf('=');
    const nama = eq < 0 ? line : line.slice(0, eq).trim();
    if (eq < 0 || !nama || /\s/.test(nama))
      return { ok: false, kode: 'parameter_format', nama: line };
    if (Object.hasOwn(value, nama)) return { ok: false, kode: 'parameter_duplikat', nama };
    value[nama] = line.slice(eq + 1).trim();
  }
  return { ok: true, value };
}

function splitList(text: string): string[] {
  return text
    .split(',')
    .map((v) => v.trim())
    .filter((v) => v !== '');
}

function toDef(row: MetadataRowDraft): MetadataFieldDef {
  const def: MetadataFieldDef = {
    nama_field: row.nama_field.trim(),
    tipe: row.tipe,
    wajib: row.wajib,
    klasifikasi: row.klasifikasi,
    // Field Rahasia tidak pernah dikirim ke callback data balikan; form menguncinya ke false.
    kirim_ke_data_balikan: row.klasifikasi === 'Rahasia' ? false : row.kirim_ke_data_balikan,
    deskripsi: row.deskripsi.trim(),
  };
  if (row.tipe === 'enum') def.nilai_diizinkan = splitList(row.nilai_diizinkan);
  if (row.aturan_validasi.trim()) def.aturan_validasi = row.aturan_validasi.trim();
  return def;
}

export type BuildResult = { ok: true; body: EndpointConfig } | { ok: false; errors: DraftErrors };

/**
 * `providerLogMode` adalah log_mode provider terpilih bila diketahui: endpoint tidak boleh lebih
 * longgar dari provider-nya (`full_payload` pada provider `metadata_only` ditolak server dengan 422;
 * di sini ditangkap lebih awal supaya admin tidak menunggu satu putaran).
 */
export function toEndpointConfig(
  draft: EndpointDraft,
  mode: 'create' | 'update',
  providerLogMode?: LogMode,
): BuildResult {
  const errors = emptyErrors();

  const namaEndpoint = draft.nama.trim();
  if (namaEndpoint.length > NAMA_ENDPOINT_MAKS) {
    errors.fields.nama = { kode: 'rentang', batas: NAMA_ENDPOINT_MAKS };
  } else if (namaEndpoint !== '' && KARAKTER_KONTROL.test(namaEndpoint)) {
    errors.fields.nama = { kode: 'format' };
  }

  if (!draft.provider_id) errors.fields.provider_id = { kode: 'wajib' };
  if (!draft.downstream_pool_id) errors.fields.downstream_pool_id = { kode: 'wajib' };
  if (providerLogMode === 'metadata_only' && draft.log_mode === 'full_payload') {
    errors.fields.log_mode = { kode: 'log_mode_lebih_longgar' };
  }

  const parameters = parseParameterLiteral(draft.parameter_literal);
  if (!parameters.ok) {
    errors.fields.parameter_literal = { kode: parameters.kode, nama: parameters.nama };
  }

  const seen = new Set<string>();
  for (const row of draft.metadata_fields) {
    const issues: Partial<Record<RowField, FieldIssue>> = {};
    const nama = row.nama_field.trim();
    if (!nama) issues.nama_field = { kode: 'wajib' };
    else if (nama.length > NAMA_FIELD_MAKS || !NAMA_FIELD_POLA.test(nama)) {
      issues.nama_field = { kode: 'nama_field_format', batas: NAMA_FIELD_MAKS };
    } else if (seen.has(nama)) issues.nama_field = { kode: 'nama_field_duplikat', nama };
    seen.add(nama);
    if (!row.deskripsi.trim()) issues.deskripsi = { kode: 'wajib' };
    if (row.tipe === 'enum' && splitList(row.nilai_diizinkan).length === 0) {
      issues.nilai_diizinkan = { kode: 'nilai_diizinkan_wajib' };
    }
    if (Object.keys(issues).length > 0) errors.rows[row.key] = issues;
  }

  const alasan = draft.alasan.trim();
  if (mode === 'update' && (alasan.length < ALASAN_MIN || alasan.length > ALASAN_MAKS)) {
    errors.fields.alasan = { kode: 'alasan_rentang' };
  }

  if (hasErrors(errors) || !parameters.ok) return { ok: false, errors };

  const body: EndpointConfig = {
    provider_id: draft.provider_id,
    downstream_pool_id: draft.downstream_pool_id,
    parameter_literal: parameters.value,
    log_mode: draft.log_mode,
    metadata_fields: draft.metadata_fields.map(toDef),
    config_schema_version: 1,
  };
  if (namaEndpoint !== '') body.nama = namaEndpoint;
  if (mode === 'update') body.alasan = alasan;
  return { ok: true, body };
}

const TOP_FIELDS = new Set<string>([
  'nama',
  'provider_id',
  'downstream_pool_id',
  'log_mode',
  'parameter_literal',
  'metadata_fields',
  'alasan',
]);
const ROW_FIELDS = new Set<string>(ROW_ORDER);

/**
 * Petakan 422 ke galat per field. Segmen pertama JSON pointer menentukan field; di bawah
 * `metadata_fields/<n>/<field>` galat jatuh ke baris ke-n. Server selalu mengirim `errors` tak
 * kosong; untuk M-R1 isinya `{ field: 'metadata_fields', kode: 'metadata_wajib_hilang' }`, dipetakan
 * ke kalimat khusus `wajib_hilang`. Galat yang tidak menunjuk field form dikembalikan di `lainnya`.
 */
export function serverErrors(
  problem: Problem | null | undefined,
  rows: readonly MetadataRowDraft[],
): { errors: DraftErrors; lainnya: FieldIssue[] } | null {
  const errors = emptyErrors();
  const lainnya: FieldIssue[] = [];
  const list = problem?.errors ?? [];
  if (list.length === 0) return null;
  for (const e of list) {
    const segmen = fieldDari(e).replace(/^\/+/, '').split('/');
    const field = segmen[0] ?? '';
    const kode =
      field === 'metadata_fields' && kodeDari(e) === 'metadata_wajib_hilang'
        ? 'wajib_hilang'
        : kodeDari(e);
    const issue: FieldIssue = { kode, nama: namaDari(e) ?? null, batas: batasDari(e) ?? null };
    if (field === 'metadata_fields' && /^\d+$/.test(segmen[1] ?? '')) {
      const row = rows[Number(segmen[1])];
      const sub = segmen[2] ?? '';
      if (row && ROW_FIELDS.has(sub)) {
        (errors.rows[row.key] ??= {})[sub as RowField] ??= issue;
        continue;
      }
      lainnya.push(issue);
    } else if (TOP_FIELDS.has(field)) {
      errors.fields[field as TopField] ??= issue;
    } else {
      lainnya.push(issue);
    }
  }
  return { errors, lainnya };
}

/**
 * Teks utama dan sekunder untuk satu endpoint di daftar mana pun: `nama` dulu, nama provider
 * sesudahnya (DESIGN.md, "Endpoint disambiguation"). Dua endpoint dengan jalur sama tidak pernah
 * ditampilkan hanya dengan satu label yang sama.
 */
export function endpointLabel(
  endpoint: Pick<Endpoint, 'nama' | 'provider_id'>,
  providerName: (id: string) => string,
): { utama: string; sekunder: string } {
  return { utama: endpoint.nama, sekunder: providerName(endpoint.provider_id) };
}

/** Field atas yang salah pertama menurut urutan layar. */
export function firstInvalid(errors: DraftErrors): TopField | undefined {
  return FIELD_ORDER.find((field) => errors.fields[field] !== undefined);
}
