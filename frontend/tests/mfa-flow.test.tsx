import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError, type ApiClient } from '../src/api/client';
import { LoginScreen } from '../src/features/auth/LoginScreen';
import { KUNCI_LOGIN_PEMULIHAN } from '../src/features/auth/RecoveryBanner';
import { renderWithI18n } from './render';

// Semua nilai sintetis dan jelas palsu; tidak ada kode TOTP atau secret nyata.
function stub(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    login: vi.fn().mockResolvedValue('mfa'),
    verifikasiMfa: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

async function masuk() {
  await userEvent.type(screen.getByLabelText('Nama pengguna'), 'a');
  await userEvent.type(screen.getByLabelText('Kata sandi'), 'b');
  await userEvent.click(screen.getByRole('button', { name: 'Masuk' }));
}

describe('login dua langkah (AC-29, ADR-0011)', () => {
  it('never offers pre-session enrolment: a password-only login goes straight to the session', async () => {
    const client = stub({ login: vi.fn().mockResolvedValue(null) });
    const onBerhasil = vi.fn();
    renderWithI18n(<LoginScreen client={client} onBerhasil={onBerhasil} />);
    await masuk();
    await vi.waitFor(() => expect(onBerhasil).toHaveBeenCalledTimes(1));
    expect(screen.queryByText('Kode pendaftaran')).not.toBeInTheDocument();
  });

  it('shows the code screen after a password-only 200 and finishes with the TOTP code', async () => {
    const client = stub();
    const onBerhasil = vi.fn();
    renderWithI18n(<LoginScreen client={client} onBerhasil={onBerhasil} />);
    await masuk();

    expect(await screen.findByRole('heading', { name: 'Verifikasi dua langkah' })).toBeVisible();
    expect(onBerhasil).not.toHaveBeenCalled();
    await userEvent.type(screen.getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));

    expect(client.verifikasiMfa).toHaveBeenCalledWith({ kode: '123456' });
    expect(onBerhasil).toHaveBeenCalledTimes(1);
  });

  it('sends a recovery code under kode_pemulihan, not kode', async () => {
    const client = stub();
    renderWithI18n(<LoginScreen client={client} onBerhasil={vi.fn()} />);
    await masuk();
    await userEvent.click(await screen.findByRole('button', { name: 'Pakai kode pemulihan' }));
    await userEvent.type(screen.getByRole('textbox', { name: 'Kode pemulihan' }), 'contoh-pm00');
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));

    expect(client.verifikasiMfa).toHaveBeenCalledWith({ kode_pemulihan: 'CONTOHPM00' });
  });

  it('marks the session after a recovery-code login, but not after a TOTP login (AC-32)', async () => {
    sessionStorage.clear();
    const totp = stub();
    const { unmount } = renderWithI18n(<LoginScreen client={totp} onBerhasil={vi.fn()} />);
    await masuk();
    const kolom = await screen.findByRole('textbox', { name: 'Kode authenticator' });
    await userEvent.type(kolom, '123456');
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));
    expect(sessionStorage.getItem(KUNCI_LOGIN_PEMULIHAN)).toBeNull();
    unmount();

    renderWithI18n(<LoginScreen client={stub()} onBerhasil={vi.fn()} />);
    await masuk();
    await userEvent.click(await screen.findByRole('button', { name: 'Pakai kode pemulihan' }));
    await userEvent.type(screen.getByRole('textbox', { name: 'Kode pemulihan' }), 'contoh-pm00');
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));
    expect(sessionStorage.getItem(KUNCI_LOGIN_PEMULIHAN)).toBe('1');
    sessionStorage.clear();
  });

  it('keeps the user on the code screen with an error on a 401, and the back link returns to login', async () => {
    const client = stub({
      verifikasiMfa: vi
        .fn()
        .mockRejectedValue(new ApiError(401, { status: 401, code: 'invalid_credentials' })),
    });
    const onBerhasil = vi.fn();
    renderWithI18n(<LoginScreen client={client} onBerhasil={onBerhasil} />);
    await masuk();
    await userEvent.type(
      await screen.findByRole('textbox', { name: 'Kode authenticator' }),
      '000000',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));

    expect(await screen.findByText(/Kode tidak cocok atau sesi sudah habis/)).toBeInTheDocument();
    expect(onBerhasil).not.toHaveBeenCalled();

    await userEvent.click(screen.getByRole('button', { name: 'Kembali ke login' }));
    expect(screen.getByRole('heading', { name: 'Masuk ke akun' })).toBeVisible();
    // Kata sandi tidak dibawa kembali ke form.
    expect(screen.getByLabelText('Kata sandi')).toHaveValue('');
  });

  it('maps a 429 without Retry-After on the code step to the generic throttle copy', async () => {
    const client = stub({
      verifikasiMfa: vi
        .fn()
        .mockRejectedValue(new ApiError(429, { status: 429, code: 'login_rate_limited' })),
    });
    renderWithI18n(<LoginScreen client={client} onBerhasil={vi.fn()} />);
    await masuk();
    await userEvent.type(
      await screen.findByRole('textbox', { name: 'Kode authenticator' }),
      '000000',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));

    expect(
      await screen.findByText('Terlalu banyak percobaan. Coba lagi beberapa saat lagi.'),
    ).toBeInTheDocument();
  });
});

describe('langkah kode: 429 dengan Retry-After', () => {
  it.each([
    [30, '30 detik'],
    [300, '5 menit'],
  ])('reports %i seconds as "%s" on the code step', async (detik, teks) => {
    const client = stub({
      verifikasiMfa: vi
        .fn()
        .mockRejectedValue(new ApiError(429, { status: 429, code: 'login_rate_limited' }, detik)),
    });
    renderWithI18n(<LoginScreen client={client} onBerhasil={vi.fn()} />);
    await masuk();
    await userEvent.type(
      await screen.findByRole('textbox', { name: 'Kode authenticator' }),
      '000000',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(teks);
  });
});
