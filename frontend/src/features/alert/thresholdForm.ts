import type { AmbangAlert } from '../../api/client';
import { REASON_MAX, REASON_MIN } from '../common/ReasonDialog';

export type NilaiFault =
  'empty' | 'format_int' | 'format_ratio' | 'range' | 'order_peringatan' | 'order_kritis';

/**
 * Format rule of `core::ambang::periksa`: a ratio takes at most two decimals, every other unit a
 * whole number. The check runs on the typed string, not on a float, so `0.855` is refused even
 * though float math could round it. Both `,` and `.` are accepted as the separator.
 */
export function parseNilai(raw: string, satuan: AmbangAlert['satuan']): number | null {
  const text = raw.trim().replace(',', '.');
  const pattern = satuan === 'rasio' ? /^\d+(\.\d{1,2})?$/ : /^\d+$/;
  return pattern.test(text) ? Number(text) : null;
}

/**
 * Client-side verdict on a typed value: format, range, and the rule that `kuota_peringatan` stays
 * strictly below `kuota_kritis` (checked from both sides). The server stays the authority.
 */
export function checkNilai(
  raw: string,
  row: AmbangAlert,
  all: readonly AmbangAlert[],
): { nilai: number | null; fault: NilaiFault | null } {
  if (raw.trim() === '') return { nilai: null, fault: 'empty' };
  const nilai = parseNilai(raw, row.satuan);
  if (nilai === null) {
    return { nilai: null, fault: row.satuan === 'rasio' ? 'format_ratio' : 'format_int' };
  }
  if (nilai < row.batas_min || nilai > row.batas_maks) return { nilai, fault: 'range' };
  if (row.nama === 'kuota_peringatan') {
    const kritis = all.find((r) => r.nama === 'kuota_kritis');
    if (kritis && nilai >= kritis.nilai) return { nilai, fault: 'order_peringatan' };
  }
  if (row.nama === 'kuota_kritis') {
    const peringatan = all.find((r) => r.nama === 'kuota_peringatan');
    if (peringatan && nilai <= peringatan.nilai) return { nilai, fault: 'order_kritis' };
  }
  return { nilai, fault: null };
}

/** Reason is trimmed and must be 10 to 500 characters, as the server counts them. */
export function alasanValid(raw: string): boolean {
  const length = [...raw.trim()].length;
  return length >= REASON_MIN && length <= REASON_MAX;
}
