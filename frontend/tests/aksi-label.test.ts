import { describe, expect, it } from 'vitest';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { AKSI_AUDIT, aksiLabel } from '../src/features/audit-akses/aksi';

describe('aksiLabel', () => {
  it.each([
    ['nonaktifkan_mfa', 'id', 'Nonaktifkan MFA'],
    ['ganti_kode_pemulihan', 'id', 'Ganti kode pemulihan'],
    ['verifikasi_mfa', 'id', 'Verifikasi MFA'],
    ['tautkan_sso', 'id', 'Tautkan SSO'],
    ['lepas_sso', 'id', 'Lepas SSO'],
    ['ekspor_log', 'id', 'Ekspor log operasional'],
    ['nonaktifkan_mfa', 'en', 'Turn off MFA'],
    ['lepas_sso', 'en', 'Unlink SSO'],
    ['ekspor_log', 'en', 'Export operational log'],
  ] as const)('%s in %s reads "%s"', async (aksi, lng, label) => {
    const instance = createI18n({ throwOnMissingKey: true });
    await loadLanguage(instance, lng);
    expect(aksiLabel(instance, aksi)).toBe(label);
  });

  it('knows all 22 values of the contract and falls back to a neutral label for others', () => {
    expect(AKSI_AUDIT).toHaveLength(22);
    const i18n = createI18n({ throwOnMissingKey: true, lng: 'id' });
    expect(aksiLabel(i18n, 'aksi_baru_asing')).toBe('Aksi tidak dikenal');
    expect(aksiLabel(i18n, undefined)).toBe('Aksi tidak dikenal');
  });
});
