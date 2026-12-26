import type { DownstreamPool, DownstreamPoolConfig, Problem, StrategiRute } from '../../api/client';
import { type JenisAlokasi, type SifatAlokasi } from './alokasi';
import {
  BOBOT_RANGE,
  emptyRute,
  PRIORITAS_RANGE,
  RUTE_MAKS,
  ruteDariApi,
  ruteKeBody,
  type RuteDraft,
} from './ruteDraft';
import { batasDari, fieldDari, kodeDari } from '../../api/galat';

/**
 * Model form downstream pool (S07, ARC-102; rute multi akun ADR-0014 D11). Form selalu mengirim
 * bentuk baru (`rute[]` dan `strategi_rute`), tidak pernah `upstream_pool_ids`, jadi pool multi rute
 * tidak pernah diciutkan menjadi satu rute saat disunting. `prioritas` diturunkan server dan tidak
 * pernah dikirim. TTL antrean tampil dalam jam dan dikirim dalam detik; kosong berarti tidak dikirim
 * (bawaan server 24 jam).
 */

export const JENIS_ALOKASI: readonly JenisAlokasi[] = ['none', 'tetap', 'persentase'];
export const SIFAT_ALOKASI: readonly Exclude<SifatAlokasi, null>[] = ['reserved', 'shareable'];

export const ALASAN_MIN = 10;
export const ALASAN_MAKS = 500;

export interface DownstreamDraft {
  nama: string;
  ttl_jam: string;
  strategi: StrategiRute;
  rute: RuteDraft[];
  alasan: string;
}

/** Field tingkat pool. Alokasi (`jenis` dan seterusnya) milik rute pertama dan hanya tampil bila rute tunggal. */
export type DraftField =
  | 'nama'
  | 'ttl_jam'
  | 'strategi'
  | 'rute'
  | 'jenis'
  | 'nilai'
  | 'sifat'
  | 'boleh_pinjam'
  | 'alasan';

/** Field per baris rute. `alokasi` mewakili tiga anggota alokasi sekaligus. */
export type RuteField =
  'upstream_pool_id' | 'prioritas_rute' | 'bobot' | 'alokasi' | 'boleh_pinjam';

export interface FieldIssue {
  /** Kunci pesan di `downstream.form.error.*`. */
  kode: string;
  min?: number;
  max?: number;
  batas?: number;
}

export interface DraftErrors {
  fields: Partial<Record<DraftField, FieldIssue>>;
  baris: Partial<Record<number, Partial<Record<RuteField, FieldIssue>>>>;
}

export function noErrors(): DraftErrors {
  return { fields: {}, baris: {} };
}

export function errorCount(errors: DraftErrors): number {
  return (
    Object.keys(errors.fields).length +
    Object.values(errors.baris).reduce((n, row) => n + Object.keys(row ?? {}).length, 0)
  );
}

const RUTE_FIELD_ORDER: readonly RuteField[] = [
  'upstream_pool_id',
  'prioritas_rute',
  'bobot',
  'alokasi',
  'boleh_pinjam',
];

/** Nilai `data-field` dari kolom baris rute; dipakai untuk fokus dan oleh layar. */
export function ruteKey(index: number, field: RuteField): string {
  return `rute-${index}-${field}`;
}

/** `data-field` galat pertama menurut urutan di layar, atau `undefined` bila tidak ada galat. */
export function firstInvalid(errors: DraftErrors, jumlahRute: number): string | undefined {
  if (errors.fields.nama) return 'nama';
  for (let i = 0; i < jumlahRute; i += 1) {
    const row = errors.baris[i];
    const field = RUTE_FIELD_ORDER.find((f) => row?.[f] !== undefined);
    if (field) return ruteKey(i, field);
  }
  const rest: readonly DraftField[] = [
    'rute',
    'strategi',
    'ttl_jam',
    'jenis',
    'nilai',
    'sifat',
    'boleh_pinjam',
    'alasan',
  ];
  return rest.find((f) => errors.fields[f] !== undefined);
}

export function emptyDraft(): DownstreamDraft {
  return { nama: '', ttl_jam: '', strategi: 'urutan', rute: [emptyRute()], alasan: '' };
}

/**
 * Legacy read shape (pre-ADR-0014, an older backend behind a newer console): no `rute[]` and no
 * `strategi_rute`, only `upstream_pool_ids`. Treated as one route per id with that route's flat
 * allocation fields, `urutan` strategy. The current shape passes through untouched.
 */
export function normaliseDownstreamPool(pool: DownstreamPool): DownstreamPool {
  if (Array.isArray(pool.rute)) return pool;
  const ids = Array.isArray(pool.upstream_pool_ids) ? pool.upstream_pool_ids : [];
  return {
    ...pool,
    strategi_rute: pool.strategi_rute ?? 'urutan',
    upstream_pool_ids: ids,
    rute: ids.map((upstream_pool_id, i) => ({
      upstream_pool_id,
      prioritas_rute: i + 1,
      bobot: 1,
      aktif: true,
      alokasi_jenis: pool.alokasi_jenis ?? null,
      alokasi_nilai: pool.alokasi_nilai ?? null,
      sifat: pool.sifat ?? null,
      boleh_pinjam: pool.boleh_pinjam,
    })),
  };
}

export function draftFromPool(raw: DownstreamPool): DownstreamDraft {
  const pool = normaliseDownstreamPool(raw);
  const rute = pool.rute.map(ruteDariApi);
  return {
    nama: pool.nama,
    // 86 400 detik = 24 jam; dibulatkan dua desimal supaya detik ganjil tidak jadi ekor panjang.
    ttl_jam: String(Math.round((pool.ttl_antrean_detik / 3600) * 100) / 100),
    strategi: pool.strategi_rute,
    rute: rute.length > 0 ? rute : [emptyRute()],
    alasan: '',
  };
}

/** Kolom urutan hanya bermakna pada `urutan`, kolom bobot hanya pada `berbobot`, dan keduanya hanya dengan dua rute atau lebih. */
export function kolomTampil(draft: Pick<DownstreamDraft, 'strategi' | 'rute'>): {
  prioritas: boolean;
  bobot: boolean;
} {
  const banyak = draft.rute.length >= 2;
  return {
    prioritas: banyak && draft.strategi === 'urutan',
    bobot: banyak && draft.strategi === 'berbobot',
  };
}

export type BuildResult =
  { ok: true; body: DownstreamPoolConfig } | { ok: false; errors: DraftErrors };

function intDalam(raw: string, min: number, max: number): boolean {
  const n = Number(raw.trim());
  return raw.trim() !== '' && Number.isInteger(n) && n >= min && n <= max;
}

export function toDownstreamConfig(draft: DownstreamDraft, mode: 'create' | 'update'): BuildResult {
  const errors = noErrors();
  const nama = draft.nama.trim();
  if (nama === '') errors.fields.nama = { kode: 'wajib' };

  const banyak = draft.rute.length;
  if (banyak < 1 || banyak > RUTE_MAKS) errors.fields.rute = { kode: 'jumlah' };
  else if (!draft.rute.some((r) => r.aktif)) errors.fields.rute = { kode: 'minimal_satu_aktif' };

  const tampil = kolomTampil(draft);
  const dilihat = new Set<string>();
  draft.rute.forEach((r, i) => {
    const row: Partial<Record<RuteField, FieldIssue>> = {};
    if (r.upstream_pool_id === '') row.upstream_pool_id = { kode: 'wajib' };
    else if (dilihat.has(r.upstream_pool_id)) row.upstream_pool_id = { kode: 'ganda' };
    dilihat.add(r.upstream_pool_id);
    if (tampil.prioritas && !intDalam(r.prioritas_rute, PRIORITAS_RANGE.min, PRIORITAS_RANGE.max)) {
      row.prioritas_rute = { kode: 'rentang', ...PRIORITAS_RANGE };
    }
    if (tampil.bobot && !intDalam(r.bobot, BOBOT_RANGE.min, BOBOT_RANGE.max)) {
      row.bobot = { kode: 'rentang', ...BOBOT_RANGE };
    }
    if (Object.keys(row).length > 0) errors.baris[i] = row;
  });

  let ttl: number | null = null;
  if (draft.ttl_jam.trim() !== '') {
    const jam = Number(draft.ttl_jam.trim().replace(',', '.'));
    if (!Number.isFinite(jam) || jam <= 0) errors.fields.ttl_jam = { kode: 'ttl_positif' };
    else ttl = Math.round(jam * 3600);
  }

  // Alokasi hanya untuk rute tunggal (ADR-0014 D12); pada dua rute atau lebih form tidak mengirimnya.
  const satu = banyak === 1 ? draft.rute[0] : undefined;
  if (satu && satu.jenis !== 'none') {
    const nilai = Number(satu.nilai.trim().replace(',', '.'));
    if (satu.nilai.trim() === '' || !Number.isFinite(nilai)) {
      errors.fields.nilai = { kode: 'wajib' };
    } else if (satu.jenis === 'tetap' && (!Number.isInteger(nilai) || nilai < 1)) {
      errors.fields.nilai = { kode: 'tetap_bulat' };
    } else if (satu.jenis === 'persentase' && (nilai < 0.01 || nilai > 100)) {
      errors.fields.nilai = { kode: 'rentang', min: 0.01, max: 100 };
    }
    if (satu.sifat === null) errors.fields.sifat = { kode: 'wajib' };
  }

  const alasan = draft.alasan.trim();
  if (mode === 'update' && (alasan.length < ALASAN_MIN || alasan.length > ALASAN_MAKS)) {
    errors.fields.alasan = { kode: 'alasan_rentang', min: ALASAN_MIN, max: ALASAN_MAKS };
  }

  if (errorCount(errors) > 0) return { ok: false, errors };

  return {
    ok: true,
    body: {
      nama,
      strategi_rute: draft.strategi,
      rute: draft.rute.map((r) => ruteKeBody(r, banyak)),
      ...(ttl !== null && { ttl_antrean_detik: ttl }),
      ...(alasan !== '' && { alasan }),
    },
  };
}

/** Field datar di body ke field draft. */
const SERVER_FIELD: Record<string, DraftField> = {
  nama: 'nama',
  upstream_pool_ids: 'rute',
  strategi_rute: 'strategi',
  ttl_antrean_detik: 'ttl_jam',
  alokasi_jenis: 'jenis',
  alokasi_nilai: 'nilai',
  sifat: 'sifat',
  boleh_pinjam: 'boleh_pinjam',
  alasan: 'alasan',
};

/** Anggota alokasi satu rute ke field alokasi rute tunggal. */
const ALOKASI_TUNGGAL: Record<string, DraftField> = {
  alokasi_jenis: 'jenis',
  alokasi_nilai: 'nilai',
  sifat: 'sifat',
  boleh_pinjam: 'boleh_pinjam',
};

/** Jenis galat server yang punya kalimat sendiri; sisanya jatuh ke `server`. */
const KODE_DIKENAL: ReadonlySet<string> = new Set([
  'wajib',
  'jumlah',
  'ganda',
  'provider_berbeda',
  'tidak_diizinkan',
  'tidak_ada',
  'minimal_satu_aktif',
  'alokasi_multi_rute_belum_didukung',
  'alokasi_kelebihan',
]);

function issueDari(
  err: Parameters<typeof kodeDari>[0] & Parameters<typeof batasDari>[0],
): FieldIssue {
  const kode = kodeDari(err);
  const batas = batasDari(err);
  return {
    kode: KODE_DIKENAL.has(kode) ? kode : 'server',
    ...(batas !== undefined && { batas }),
  };
}

/**
 * 422 server ke galat per field dan per baris. Letaknya `rute/<i>/<field>` untuk baris, `rute` untuk
 * galat daftar (jumlah, minimal satu aktif, provider berbeda tanpa baris tertentu). `alokasi_kelebihan`
 * membawa jumlah kelebihan di `batas` dan, pada rute tunggal, tampil di kolom nilai. Tiga anggota
 * alokasi yang ditolak untuk satu sebab (multi rute) dijadikan satu galat baris.
 */
export function serverErrors(
  problem: Problem | null,
  jumlahRute: number,
): { errors: DraftErrors; lainnya: number } {
  const errors = noErrors();
  let lainnya = 0;
  const setField = (field: DraftField, issue: FieldIssue) => {
    errors.fields[field] = issue;
  };
  const setRow = (index: number, field: RuteField, issue: FieldIssue) => {
    errors.baris[index] = { ...errors.baris[index], [field]: issue };
  };

  for (const err of problem?.errors ?? []) {
    const path = fieldDari(err)
      .replace(/^\/+/, '')
      .split('/')
      .filter((p) => p !== '');
    const issue = issueDari(err);
    const [head, second, third] = path;

    if (head === 'rute') {
      if (second === undefined) {
        setField('rute', issue);
        continue;
      }
      const index = Number(second);
      if (!Number.isInteger(index) || third === undefined) {
        lainnya += 1;
        continue;
      }
      if (third === 'upstream_pool_id') {
        setRow(index, 'upstream_pool_id', issue);
      } else if (third === 'prioritas_rute') {
        setRow(
          index,
          'prioritas_rute',
          issue.kode === 'server' ? { kode: 'rentang', ...PRIORITAS_RANGE } : issue,
        );
      } else if (third === 'bobot') {
        setRow(
          index,
          'bobot',
          issue.kode === 'server' ? { kode: 'rentang', ...BOBOT_RANGE } : issue,
        );
      } else if (third in ALOKASI_TUNGGAL) {
        const target = ALOKASI_TUNGGAL[third];
        if (jumlahRute === 1 && target !== undefined) setField(target, issue);
        else setRow(index, third === 'boleh_pinjam' ? 'boleh_pinjam' : 'alokasi', issue);
      } else {
        lainnya += 1;
      }
      continue;
    }

    const field = head === undefined ? undefined : SERVER_FIELD[head];
    if (field === undefined) lainnya += 1;
    else setField(field, issue);
  }
  return { errors, lainnya };
}
