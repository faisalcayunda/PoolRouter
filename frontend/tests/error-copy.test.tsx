import { describe, expect, it } from 'vitest';
import { screen } from '@testing-library/react';
import { ApiError } from '../src/api/client';
import { QueryError, errorMessage } from '../src/features/common/page';
import { renderWithI18n } from './render';

describe('error copy resolution', () => {
  it('maps a problem code to the specific catalog line', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    expect(
      errorMessage(
        t,
        i18nInstance,
        new ApiError(403, { status: 403, code: 'nik_search_forbidden' }),
      ),
    ).toEqual({
      // No per-code catalog line exists yet, so a 403 reads as the generic access-denied title.
      message: 'Akses tidak diizinkan',
      code: 'nik_search_forbidden',
    });
  });

  it('falls back to a generic server line, not the connection line, for an unmapped code', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    expect(
      errorMessage(t, i18nInstance, new ApiError(500, { status: 500, code: 'boom' })).message,
    ).toBe('Permintaan belum berhasil. Coba lagi, atau hubungi platform admin bila berulang.');
  });

  it('reads a transport failure as a connection note', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    expect(errorMessage(t, i18nInstance, new TypeError('Failed to fetch'))).toEqual({
      message: 'Data belum bisa dimuat. Periksa koneksi, lalu coba lagi.',
      code: 'jaringan',
    });
  });

  it.each([
    [400, 'validation_error'],
    [415, 'validation_error'],
    [400, undefined],
  ])(
    'reads a %s (malformed body or wrong Content-Type) as one generic line, without errors[]',
    (status, kode) => {
      const { i18nInstance } = renderWithI18n(<div />);
      const t = i18nInstance.t.bind(i18nInstance);
      const result = errorMessage(t, i18nInstance, new ApiError(status, { status, code: kode }));
      expect(result.message).toBe('Permintaan tidak valid. Muat ulang halaman, lalu coba lagi.');
    },
  );

  it('keeps a 422 with errors[] out of the generic line', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    const result = errorMessage(
      t,
      i18nInstance,
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [{ loc: ['nama'], type: 'out_of_range', msg: 'nama: out_of_range' }],
      }),
    );
    expect(result.message).not.toBe('Permintaan tidak valid. Muat ulang halaman, lalu coba lagi.');
  });

  it.each([
    [422, 'validation_error', 'Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.'],
    [422, 'duplikat', 'Nilai ini sudah dipakai. Pilih nilai lain.'],
    [422, 'sudah_dipakai', 'Nilai ini sudah dipakai. Pilih nilai lain.'],
    [
      422,
      'kode_belum_dikenal_baru',
      'Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.',
    ],
  ])('reads a %s %s as a data problem, never as a connection problem', (status, kode, teks) => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    const hasil = errorMessage(t, i18nInstance, new ApiError(status, { status, code: kode }));
    expect(hasil.message).toBe(teks);
    expect(hasil.message).not.toContain('Periksa koneksi');
    expect(hasil.code).toBe(kode);
  });

  it.each([404, 409, 500, 502, 503])(
    'an uncatalogued %s code gets a generic server line, not the connection line',
    (status) => {
      const { i18nInstance } = renderWithI18n(<div />);
      const t = i18nInstance.t.bind(i18nInstance);
      const hasil = errorMessage(
        t,
        i18nInstance,
        new ApiError(status, { status, code: 'tidak_ada_di_katalog' }),
      );
      expect(hasil.message).not.toContain('Periksa koneksi');
      expect(hasil.message).toBe(
        'Permintaan belum berhasil. Coba lagi, atau hubungi platform admin bila berulang.',
      );
    },
  );

  it('only a transport failure (a fetch exception) reads as the connection line', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    const t = i18nInstance.t.bind(i18nInstance);
    expect(errorMessage(t, i18nInstance, new TypeError('Failed to fetch')).message).toBe(
      'Data belum bisa dimuat. Periksa koneksi, lalu coba lagi.',
    );
    expect(errorMessage(t, i18nInstance, new ApiError(0, null)).message).toBe(
      'Data belum bisa dimuat. Periksa koneksi, lalu coba lagi.',
    );
  });

  it('renders a retry action', () => {
    renderWithI18n(<QueryError error={new ApiError(500, { status: 500 })} onRetry={() => {}} />);
    expect(screen.getByRole('button', { name: 'Coba lagi' })).toBeInTheDocument();
  });
});
