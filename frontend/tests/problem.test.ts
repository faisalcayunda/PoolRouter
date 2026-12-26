import { describe, expect, it } from 'vitest';
import { problemToFieldErrors } from '../src/features/common/problem';

describe('problemToFieldErrors', () => {
  it('maps prioritas error', () => {
    const r = problemToFieldErrors({
      code: 'validation_error',
      errors: [{ loc: ['prioritas'], type: 'di_atas_maks', msg: 'prioritas: di_atas_maks' }],
    });
    expect(r.prioritas).toBe('di_atas_maks');
  });

  it('maps kelebihan alokasi with jumlah', () => {
    const r = problemToFieldErrors({
      code: 'validation_error',
      errors: [
        {
          loc: ['alokasi_nilai'],
          type: 'allocation_exceeded',
          msg: 'alokasi_nilai: kelebihan',
          ctx: { limit: 120 },
        },
      ],
    });
    expect(r.alokasi_nilai).toBe('Total alokasi melebihi kuota efektif sebanyak 120 permintaan');
  });

  it('maps kuota_harian and margin_kuota', () => {
    const r = problemToFieldErrors({
      code: 'validation_error',
      errors: [
        {
          loc: ['kuota_harian'],
          type: 'allocation_exceeded',
          msg: 'kuota_harian: kelebihan',
          ctx: { limit: 50 },
        },
        {
          loc: ['margin_kuota'],
          type: 'allocation_exceeded',
          msg: 'margin_kuota: kelebihan',
          ctx: { limit: 50 },
        },
      ],
    });
    expect(r.kuota_harian).toContain('50');
    expect(r.margin_kuota).toContain('50');
  });
});
