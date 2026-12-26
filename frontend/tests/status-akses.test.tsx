import { describe, expect, it } from 'vitest';
import { screen } from '@testing-library/react';
import { StatusLabel } from '../src/components/m3/StatusLabel';
import { accessLabel, accessTone, STATUS_AKSES } from '../src/features/log/accessTone';
import { renderWithI18n } from './render';
import { createI18n, loadLanguage } from '../src/i18n/i18n';

/**
 * `transaction_log.status_akses` memakai himpunan tertutup dari CHECK di database
 * (`backend/migrations/20261103000002_request_log.sql`): berhasil, gagal_provider, gagal_jaringan,
 * tidak_diketahui. Yaml admin masih menulis `diizinkan | ditolak`; `ok` dan `timeout` adalah sisa
 * katalog lama. Sumber yang diikuti: CHECK database.
 */
const LABEL_ID: Record<(typeof STATUS_AKSES)[number], string> = {
  berhasil: 'Berhasil',
  gagal_provider: 'Gagal di provider',
  gagal_jaringan: 'Gagal di jaringan',
  tidak_diketahui: 'Hasil belum diketahui',
};
const NADA: Record<(typeof STATUS_AKSES)[number], ReturnType<typeof accessTone>> = {
  berhasil: 'success',
  gagal_provider: 'error',
  gagal_jaringan: 'error',
  tidak_diketahui: 'neutral',
};

describe('status_akses vocabulary', () => {
  it.each(STATUS_AKSES)('%s has an id label and the right tone', (status) => {
    const { i18nInstance } = renderWithI18n(<div />);
    expect(accessLabel(i18nInstance, status)).toBe(LABEL_ID[status]);
    expect(accessTone(status)).toBe(NADA[status]);
  });

  it('has an English label for every value', async () => {
    const instance = createI18n({ throwOnMissingKey: true, lng: 'en' });
    await loadLanguage(instance, 'en');
    expect(STATUS_AKSES.map((s) => accessLabel(instance, s))).toEqual([
      'Succeeded',
      'Failed at provider',
      'Failed on the network',
      'Outcome unknown',
    ]);
    expect(accessLabel(instance, 'sesuatu_baru')).toBe('Unrecognised status');
  });

  it.each(['gagal_baru_entah_apa', '', null, undefined, 42, 'constructor', '__proto__'])(
    'renders a neutral label, never the raw code, for %s',
    (status) => {
      const { i18nInstance } = renderWithI18n(<div />);
      const label = accessLabel(i18nInstance, status);
      expect(label).toBe('Status tidak dikenal');
      if (typeof status === 'string' && status !== '') expect(label).not.toContain(status);
      expect(accessTone(String(status))).toBe('neutral');
    },
  );

  it('still maps the legacy values so an older server answer is not shown raw', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    expect(accessLabel(i18nInstance, 'ok')).toBe('Berhasil');
    expect(accessLabel(i18nInstance, 'timeout')).toBe('Gagal: timeout');
    expect(accessLabel(i18nInstance, 'diizinkan')).toBe('Diizinkan');
    expect(accessLabel(i18nInstance, 'ditolak')).toBe('Ditolak');
  });

  it('draws a StatusLabel with text, not the code, for an unknown value', () => {
    const { i18nInstance } = renderWithI18n(<div />);
    renderWithI18n(
      <StatusLabel tone={accessTone('baru')}>{accessLabel(i18nInstance, 'baru')}</StatusLabel>,
      { instance: i18nInstance },
    );
    expect(screen.getByText('Status tidak dikenal')).toBeInTheDocument();
    expect(screen.queryByText('baru')).not.toBeInTheDocument();
  });
});
