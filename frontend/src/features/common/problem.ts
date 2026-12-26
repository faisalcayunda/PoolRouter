import type { Problem, ValidasiErrorAdmin } from '../../api/client';
import { batasDari, fieldDari, kodeDari } from '../../api/galat';

export type FieldErrors = Record<string, string>;

function normalizeField(field: string): string {
  return field.replace(/^\/+/, '').split('/').pop() ?? field;
}

function jumlahKelebihan(problem: Problem, err?: ValidasiErrorAdmin): number | null {
  const batas = err ? batasDari(err) : undefined;
  if (batas !== undefined) return batas;
  if (typeof problem.detail === 'string') {
    const m = problem.detail.match(/(\d+)/);
    if (m) return Number(m[1]);
  }
  return null;
}

export function problemToFieldErrors(problem: Problem | null | undefined): FieldErrors {
  const errors: FieldErrors = {};
  if (!problem) return errors;

  const isKelebihan =
    (problem.errors ?? []).some((e) => kodeDari(e) === 'alokasi_kelebihan') ||
    (problem.title ?? '').toLowerCase().includes('kelebihan');

  for (const e of problem.errors ?? []) {
    const field = normalizeField(fieldDari(e));
    if (isKelebihan) {
      const jumlah = jumlahKelebihan(problem, e);
      if (jumlah !== null) {
        errors[field] = `Total alokasi melebihi kuota efektif sebanyak ${jumlah} permintaan`;
      } else if (problem.detail) {
        errors[field] = problem.detail;
      } else {
        errors[field] = kodeDari(e);
      }
    } else {
      errors[field] = kodeDari(e);
    }
  }
  return errors;
}
