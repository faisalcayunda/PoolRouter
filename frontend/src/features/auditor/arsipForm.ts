import { parseDate, type DateValue } from '@internationalized/date';
import type { StatusRestore } from '../../api/client';

/**
 * Batas rentang restore arsip yang dipakai layar untuk memberi tahu lebih awal. Server memegang
 * angka sebenarnya (setelan platform `restore_rentang_*`) dan menolak 422 `rentang_terlalu_panjang`
 * dengan `batas`; angka di sini hanya bawaan, jadi jawaban server selalu menang.
 */
export const BATAS_BULAN_DENGAN_NIK = 12;
export const BATAS_HARI_TANPA_NIK = 7;

const NIK_FORMAT = /^\d{16}$/;
const UUID_FORMAT = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const TANGGAL_FORMAT = /^\d{4}-\d{2}-\d{2}$/;

export function nikValid(nik: string): boolean {
  return NIK_FORMAT.test(nik.trim());
}

export type RentangFault = 'urutan' | 'terlalu_panjang';

/**
 * Sama dengan penangan server: dengan NIK `sampai` paling jauh `dari` + 12 bulan kalender; tanpa NIK
 * paling banyak 7 hari terhitung inklusif, jadi `sampai` paling jauh `dari` + 6 hari.
 */
export function checkRentang(
  dari: DateValue,
  sampai: DateValue,
  denganNik: boolean,
): RentangFault | null {
  if (sampai.compare(dari) < 0) return 'urutan';
  const akhir = denganNik
    ? dari.add({ months: BATAS_BULAN_DENGAN_NIK })
    : dari.add({ days: BATAS_HARI_TANPA_NIK - 1 });
  return sampai.compare(akhir) > 0 ? 'terlalu_panjang' : null;
}

/** Status yang boleh disaring di daftar (`?status=` di API), urut seperti siklus hidup permintaan. */
export const STATUS_FILTER: readonly StatusRestore[] = [
  'antre',
  'berjalan',
  'siap',
  'gagal',
  'kedaluwarsa',
];

/** Isian awal dari tautan: tanggal, provider, dan saringan status daftar; tidak pernah NIK. */
export interface ArsipPrefill {
  dari?: string;
  sampai?: string;
  provider?: string;
  status?: StatusRestore;
}

function tanggalSah(nilai: string | null): string | undefined {
  if (nilai === null || !TANGGAL_FORMAT.test(nilai)) return undefined;
  try {
    parseDate(nilai);
    return nilai;
  } catch {
    return undefined;
  }
}

/** Query string → isian awal; nilai yang bukan tanggal, UUID, atau status sah dibuang. Parameter lain, `nik` termasuk, tidak dibaca. */
export function parsePrefill(search: string): ArsipPrefill {
  const params = new URLSearchParams(search);
  const dari = tanggalSah(params.get('dari'));
  const sampai = tanggalSah(params.get('sampai'));
  const provider = params.get('provider');
  const status = STATUS_FILTER.find((s) => s === params.get('status'));
  return {
    ...(dari ? { dari } : {}),
    ...(sampai ? { sampai } : {}),
    ...(provider && UUID_FORMAT.test(provider) ? { provider } : {}),
    ...(status ? { status } : {}),
  };
}

/** Tautan ke `/arsip` dari banner `/nik`. Hanya tanggal (dan provider bila ada); NIK tidak pernah ikut. */
export function arsipHref(prefill: ArsipPrefill): string {
  const params = new URLSearchParams();
  if (prefill.provider) params.set('provider', prefill.provider);
  if (prefill.dari) params.set('dari', prefill.dari);
  if (prefill.sampai) params.set('sampai', prefill.sampai);
  const query = params.toString();
  return query ? `/arsip?${query}` : '/arsip';
}

/** Dua tanggal pertama dari batas waktu ISO (`2026-08-01T00:00:00+07:00` → `2026-08-01`). */
export function tanggalDari(isoWaktu: string): string {
  return isoWaktu.slice(0, 10);
}
