import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError, type ApiClient, type Me, type MetodeAuth } from '../src/api/client';
import { LoginScreen } from '../src/features/auth/LoginScreen';
import { KeamananScreen } from '../src/features/keamanan/KeamananScreen';
import { renderWithI18n } from './render';
import { galatItem } from './galat-helper';

// Semua nilai sintetis dan jelas palsu.
const SANDI = 'sandi-contoh-palsu';
const URL_IDP = 'https://sso.contoh.test/oauth2/auth?state=contoh';
const user = userEvent.setup({ delay: null });

function metode(sso: boolean, password: MetodeAuth['password'] = 'semua') {
  return vi.fn().mockResolvedValue({ sso, password });
}

function makeMe(tertaut: boolean): Me {
  return {
    pengguna_id: '00000000-0000-4000-8000-000000000001',
    username: 'pengguna.contoh',
    peran: ['operator'],
    mfa: { aktif: false, sisa_kode_pemulihan: 0 },
    metode_login: 'password',
    sso: { tertaut },
  } as unknown as Me;
}

function stub(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getMetodeAuth: metode(true),
    me: vi.fn().mockResolvedValue(makeMe(false)),
    verifikasiMfa: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

function problem(status: number, kode: string, detail?: string) {
  return new ApiError(status, {
    status,
    code: kode,
    ...(detail ? { errors: [galatItem('', detail)] } : {}),
  });
}

function setUrl(path: string) {
  window.history.replaceState(null, '', path);
}

beforeEach(() => setUrl('/'));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  setUrl('/');
});

describe('login: satu cara masuk menurut metode', () => {
  it('sso true replaces the form with one "Masuk" link to the start endpoint', async () => {
    renderWithI18n(<LoginScreen client={stub()} />);
    const tautan = await screen.findByRole('link', { name: 'Masuk' });
    expect(tautan).toHaveAttribute('href', '/admin/v1/auth/oidc/mulai?kembali=%2F');
    expect(screen.queryByLabelText('Kata sandi')).not.toBeInTheDocument();
    expect(screen.queryByText('atau')).not.toBeInTheDocument();
  });

  it('carries a safe kembali path and ignores an external one', async () => {
    const { unmount } = renderWithI18n(
      <LoginScreen client={stub()} search="?kembali=%2Fprovider%3Fa%3D1" />,
    );
    expect(await screen.findByRole('link', { name: 'Masuk' })).toHaveAttribute(
      'href',
      '/admin/v1/auth/oidc/mulai?kembali=%2Fprovider%3Fa%3D1',
    );
    unmount();
    renderWithI18n(<LoginScreen client={stub()} search="?kembali=%2F%2Fjahat.test" />);
    expect(await screen.findByRole('link', { name: 'Masuk' })).toHaveAttribute(
      'href',
      '/admin/v1/auth/oidc/mulai?kembali=%2F',
    );
  });

  it('sso false shows only the password form, no SSO link', async () => {
    const client = stub({ getMetodeAuth: metode(false) });
    renderWithI18n(<LoginScreen client={client} />);
    await vi.waitFor(() => expect(client.getMetodeAuth).toHaveBeenCalled());
    expect(screen.queryByRole('link')).not.toBeInTheDocument();
    expect(screen.getByLabelText('Kata sandi')).toBeVisible();
  });

  it('mati mode with sso shows the SSO page, also on ?metode=password', async () => {
    renderWithI18n(
      <LoginScreen
        client={stub({ getMetodeAuth: metode(true, 'mati') })}
        search="?metode=password"
      />,
    );
    expect(await screen.findByRole('link', { name: 'Masuk' })).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Masuk' })).not.toBeInTheDocument();
  });

  it.each(['semua', 'platform_admin'] as const)(
    'break-glass ?metode=password shows the form with sso on (mode %s)',
    async (mode) => {
      const client = stub({ getMetodeAuth: metode(true, mode) });
      renderWithI18n(<LoginScreen client={client} search="?metode=password" />);
      await vi.waitFor(() => expect(client.getMetodeAuth).toHaveBeenCalled());
      await act(async () => {});
      expect(screen.getByLabelText('Kata sandi')).toBeVisible();
      expect(screen.queryByRole('link')).not.toBeInTheDocument();
      if (mode === 'platform_admin') {
        expect(screen.getByText(/hanya untuk platform admin/)).toBeVisible();
      } else {
        expect(screen.queryByText(/hanya untuk platform admin/)).not.toBeInTheDocument();
      }
    },
  );

  it('platform_admin mode without sso keeps the form and adds the admin-only note', async () => {
    renderWithI18n(
      <LoginScreen client={stub({ getMetodeAuth: metode(false, 'platform_admin') })} />,
    );
    expect(await screen.findByText(/hanya untuk platform admin/)).toBeVisible();
    expect(screen.getByLabelText('Kata sandi')).toBeVisible();
  });
});

describe('login: hasil callback SSO', () => {
  it.each([
    ['tidak_tersedia', /SSO sedang tidak bisa dihubungi/],
    ['ditolak_idp', /menolak permintaan masuk/],
    ['akun_tidak_terdaftar', /belum ditautkan.*platform admin/],
    ['kedaluwarsa', /terlalu lama/],
    ['gagal', /Masuk dengan SSO gagal/],
    ['kode_asing', /Masuk dengan SSO gagal/],
  ])('?sso=%s shows its message and strips the query', async (kode, pesan) => {
    setUrl(`/login?sso=${kode}&alasan=x`);
    renderWithI18n(<LoginScreen client={stub()} search={`?sso=${kode}&alasan=x`} />);
    expect(await screen.findByText(pesan)).toBeVisible();
    expect(window.location.search).toBe('?alasan=x');
    // On the SSO page the message sits above the single "Masuk" action.
    const tautan = await screen.findByRole('link', { name: 'Masuk' });
    expect(
      screen.getByRole('alert').compareDocumentPosition(tautan) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it('?sso= also shows its message on the password variant (sso false)', async () => {
    setUrl('/login?sso=gagal');
    renderWithI18n(
      <LoginScreen client={stub({ getMetodeAuth: metode(false) })} search="?sso=gagal" />,
    );
    expect(await screen.findByText(/Masuk dengan SSO gagal/)).toBeVisible();
    expect(screen.getByLabelText('Kata sandi')).toBeVisible();
  });

  it('?langkah=mfa opens the MFA code screen and finishes through onBerhasil', async () => {
    const client = stub();
    const onBerhasil = vi.fn();
    renderWithI18n(<LoginScreen client={client} search="?langkah=mfa" onBerhasil={onBerhasil} />);
    expect(await screen.findByRole('heading', { name: 'Verifikasi dua langkah' })).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).not.toBeInTheDocument();
    await user.type(screen.getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(screen.getByRole('button', { name: 'Verifikasi' }));
    expect(client.verifikasiMfa).toHaveBeenCalledWith({ kode: '123456' });
    expect(onBerhasil).toHaveBeenCalledTimes(1);
  });
});

describe('keamanan: kartu SSO', () => {
  it('hides the card when sso is off', async () => {
    const client = stub({ getMetodeAuth: metode(false) });
    renderWithI18n(<KeamananScreen client={client} />);
    await screen.findByRole('button', { name: 'Aktifkan' });
    await vi.waitFor(() => expect(client.getMetodeAuth).toHaveBeenCalled());
    expect(screen.queryByRole('heading', { name: 'Masuk dengan SSO' })).not.toBeInTheDocument();
  });

  it('link success sends the password and navigates to the returned url', async () => {
    const assign = vi.fn();
    vi.stubGlobal('location', { ...window.location, assign });
    const client = stub({ tautkanSso: vi.fn().mockResolvedValue({ url: URL_IDP }) });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tautkan akun SSO' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut ke SSO' }));
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith(URL_IDP));
    expect(client.tautkanSso).toHaveBeenCalledWith({ password: SANDI });
  });

  it('link 403 mfa_diperlukan opens the step-up, verifies once and repeats with the same password', async () => {
    const assign = vi.fn();
    vi.stubGlobal('location', { ...window.location, assign });
    const tautkanSso = vi
      .fn()
      .mockRejectedValueOnce(problem(403, 'mfa_required'))
      .mockResolvedValue({ url: URL_IDP });
    const verifikasiMfaSesi = vi.fn().mockResolvedValue(undefined);
    const client = stub({ tautkanSso, verifikasiMfaSesi });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tautkan akun SSO' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut ke SSO' }));

    const stepUp = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    expect(assign).not.toHaveBeenCalled();
    await user.type(within(stepUp).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(stepUp).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));

    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith(URL_IDP));
    expect(verifikasiMfaSesi).toHaveBeenCalledTimes(1);
    expect(verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '123456' });
    expect(tautkanSso).toHaveBeenCalledTimes(2);
    expect(tautkanSso).toHaveBeenNthCalledWith(2, { password: SANDI });
  });

  it('link 403 mfa_diperlukan: cancelling the step-up navigates nowhere and keeps the dialog', async () => {
    const assign = vi.fn();
    vi.stubGlobal('location', { ...window.location, assign });
    const tautkanSso = vi.fn().mockRejectedValue(problem(403, 'mfa_required'));
    const client = stub({ tautkanSso, verifikasiMfaSesi: vi.fn() });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tautkan akun SSO' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut ke SSO' }));

    const stepUp = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.click(within(stepUp).getByRole('button', { name: 'Batal' }));

    await vi.waitFor(() =>
      expect(screen.queryByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' })).toBeNull(),
    );
    expect(assign).not.toHaveBeenCalled();
    expect(tautkanSso).toHaveBeenCalledTimes(1);
    expect(screen.getByLabelText('Kata sandi')).toBeVisible();
  });

  it('unlink 409 kata_sandi_dimatikan explains the lockout', async () => {
    const client = stub({
      me: vi.fn().mockResolvedValue(makeMe(true)),
      lepasSso: vi
        .fn()
        .mockRejectedValue(problem(409, 'sso_state_conflict', 'kata_sandi_dimatikan')),
    });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Lepas tautan' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getAllByRole('button', { name: 'Lepas tautan' }).at(-1)!);
    expect(await screen.findByText(/Anda akan terkunci/)).toBeVisible();
  });

  it('shows the link result from ?sso= and strips the query', async () => {
    setUrl('/keamanan?sso=tertaut');
    renderWithI18n(<KeamananScreen client={stub()} />);
    expect(await screen.findByText('Akun SSO berhasil ditautkan.')).toBeVisible();
    expect(window.location.search).toBe('');
  });
});
