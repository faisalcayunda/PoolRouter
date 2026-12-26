import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { renderWithI18n } from '../../../tests/render';
import type { Me } from '../../api/client';
import { KUNCI_LOGIN_PEMULIHAN, RecoveryBanner, type RecoveryBannerProps } from './RecoveryBanner';

function makeMe(sisa: number, aktif = true): Me {
  return {
    pengguna_id: '00000000-0000-0000-0000-000000000001',
    username: 'u',
    peran: ['platform_admin'],
    mfa: { aktif, sisa_kode_pemulihan: sisa },
  } as unknown as Me;
}

function renderBanner(sesi: Partial<RecoveryBannerProps['sesi']> & { me: Me | null }) {
  return renderWithI18n(<RecoveryBanner sesi={{ memuat: false, galat: false, ...sesi }} />);
}

beforeEach(() => sessionStorage.clear());

describe('RecoveryBanner (AC-32)', () => {
  it('tidak tampil saat memuat atau saat galat', () => {
    const { unmount } = renderBanner({ memuat: true, me: makeMe(2) });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    unmount();
    renderBanner({ galat: true, me: makeMe(2) });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('tidak tampil bila TOTP belum aktif (MFA opsional, tidak ada kewajiban)', () => {
    renderBanner({ me: makeMe(2, false) });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('sisa 0: alert error yang diumumkan assertive', () => {
    renderBanner({ me: makeMe(0) });
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Kode pemulihan Anda habis.');
    expect(alert).toHaveAttribute('aria-live', 'assertive');
    expect(screen.queryByRole('button', { name: 'Tutup' })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Buat kode baru' })).toHaveAttribute(
      'href',
      '/keamanan',
    );
  });

  it('sisa <= 3: peringatan dengan jumlah sisa; Tutup hanya menyembunyikan di sesi ini', async () => {
    const { unmount } = renderBanner({ me: makeMe(3) });
    expect(screen.getByRole('alert')).toHaveTextContent('tinggal 3');
    expect(screen.getByRole('link', { name: 'Buat kode baru' })).toHaveAttribute(
      'href',
      '/keamanan',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Tutup' }));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    unmount();
    renderBanner({ me: makeMe(3) });
    expect(screen.getByRole('alert')).toBeInTheDocument();
  });

  it('sisa > 3 tanpa penanda login pemulihan: tidak tampil', () => {
    renderBanner({ me: makeMe(4) });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('sisa > 3 setelah login pakai kode pemulihan: info sekali, penanda dihapus', () => {
    sessionStorage.setItem(KUNCI_LOGIN_PEMULIHAN, '1');
    const { unmount } = renderBanner({ me: makeMe(9) });
    expect(screen.getByRole('alert')).toHaveTextContent('masuk menggunakan kode pemulihan');
    expect(screen.queryByRole('link', { name: 'Buat kode baru' })).not.toBeInTheDocument();
    expect(sessionStorage.getItem(KUNCI_LOGIN_PEMULIHAN)).toBeNull();
    unmount();
    renderBanner({ me: makeMe(9) });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});
