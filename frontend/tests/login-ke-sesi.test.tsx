import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, screen, waitFor } from '@testing-library/react';
import { api, ApiError, type ApiClient } from '../src/api/client';
import { AppRoot } from '../src/app/AppRoot';
import { LoginScreen } from '../src/features/auth/LoginScreen';
import { renderWithI18n } from './render';

vi.mock('../src/app/routes', () => ({
  RoutedScreens: ({ pathname }: { pathname: string }) => <p data-testid="layar">{pathname}</p>,
}));

const SESI = {
  idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
  absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
  waktu_server: new Date().toISOString(),
};

describe('/login memeriksa sesi dulu', () => {
  beforeEach(() => {
    window.history.replaceState(null, '', '/login');
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (q) =>
        ({
          matches: true,
          media: q,
          addEventListener() {},
          removeEventListener() {},
        }) as unknown as MediaQueryList,
    );
  });
  afterEach(() => vi.restoreAllMocks());

  it('replaces the URL with / and never renders the form when a session is alive', async () => {
    const replace = vi.spyOn(window.history, 'replaceState');
    vi.spyOn(api, 'getSesi').mockResolvedValue(SESI as never);
    vi.spyOn(api, 'me').mockResolvedValue({
      pengguna_id: '00000000-0000-4000-8000-000000000001',
      username: 'a',
      peran: ['operator'],
      mfa: { aktif: false, sisa_kode_pemulihan: 0 },
    } as never);
    renderWithI18n(<AppRoot pathname="/login" search="" />);
    // The loading line stands in for the form from the first paint.
    expect(screen.getByText('Memuat…')).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
    await waitFor(() => expect(window.location.pathname).toBe('/'));
    expect(replace).toHaveBeenCalledWith(null, '', '/');
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
  });

  it.each([
    ['empty body (SPA fallback answers 200 with HTML)', undefined],
    ['body without session fields', {}],
    ['null body', null],
  ])('shows the form when the session check answers 200 with %s', async (_nama, badan) => {
    vi.spyOn(api, 'getSesi').mockResolvedValue(badan as never);
    vi.spyOn(api, 'getMetodeAuth').mockResolvedValue({ sso: false, password: 'semua' });
    renderWithI18n(<AppRoot pathname="/login" search="" />);
    expect(await screen.findByLabelText('Kata sandi')).toBeVisible();
    expect(window.location.pathname).toBe('/login');
  });

  it.each([
    ['401', new ApiError(401, { status: 401, code: 'unauthenticated' })],
    ['503', new ApiError(503, { status: 503, code: 'service_unavailable' })],
    ['network failure', new TypeError('failed to fetch')],
  ])('shows the form when the session check answers %s', async (_nama, galat) => {
    vi.spyOn(api, 'getSesi').mockRejectedValue(galat);
    vi.spyOn(api, 'getMetodeAuth').mockResolvedValue({ sso: false, password: 'semua' });
    renderWithI18n(<AppRoot pathname="/login" search="" />);
    expect(await screen.findByLabelText('Kata sandi')).toBeVisible();
    expect(window.location.pathname).toBe('/login');
  });
});

describe('/login: satu cara masuk sejak tampilan pertama', () => {
  beforeEach(() => window.history.replaceState(null, '', '/login'));
  afterEach(() => vi.restoreAllMocks());

  it('sso true: the password form never appears, not even before the methods answer', async () => {
    vi.spyOn(api, 'getSesi').mockRejectedValue(new ApiError(401, { status: 401 }));
    let jawab: (m: { sso: boolean; password: 'semua' }) => void = () => {};
    vi.spyOn(api, 'getMetodeAuth').mockReturnValue(
      new Promise((r) => {
        jawab = r;
      }),
    );
    renderWithI18n(<AppRoot pathname="/login" search="" />);
    await act(async () => {});
    expect(screen.getByText('Memuat…')).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
    await act(async () => jawab({ sso: true, password: 'semua' }));
    expect(await screen.findByRole('link', { name: 'Masuk' })).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
  });

  it('?metode=password reaches the screen from the URL and opens the break-glass form', async () => {
    vi.spyOn(api, 'getSesi').mockRejectedValue(new ApiError(401, { status: 401 }));
    vi.spyOn(api, 'getMetodeAuth').mockResolvedValue({ sso: true, password: 'platform_admin' });
    renderWithI18n(<AppRoot pathname="/login" search="?metode=password" />);
    expect(await screen.findByLabelText('Kata sandi')).toBeVisible();
    expect(screen.getByText(/hanya untuk platform admin/)).toBeVisible();
    expect(screen.queryByRole('link', { name: 'Masuk' })).toBeNull();
  });
});

describe('LoginScreen dan metode login', () => {
  function stub(metode: () => Promise<unknown>): ApiClient {
    return { login: vi.fn(), getMetodeAuth: vi.fn(metode) } as unknown as ApiClient;
  }

  it('keeps the password form when the mode is semua or platform_admin', async () => {
    for (const password of ['semua', 'platform_admin'] as const) {
      const metode = Promise.resolve({ sso: false, password });
      const client = stub(() => metode);
      const { unmount } = renderWithI18n(<LoginScreen client={client} />);
      // Await the methods answer itself, so a form that disappears after it would fail here.
      await act(async () => {
        await metode;
      });
      expect(screen.getByLabelText('Kata sandi')).toBeVisible();
      unmount();
    }
  });

  it('hides the form and says why when the password mode is mati', async () => {
    renderWithI18n(
      <LoginScreen client={stub(() => Promise.resolve({ sso: false, password: 'mati' }))} />,
    );
    expect(await screen.findByText('Masuk dengan kata sandi dimatikan')).toBeVisible();
    // The mode is a deploy setting: the copy must not blame an actor.
    expect(
      screen.getByText('Login dengan kata sandi tidak tersedia di layanan ini.'),
    ).toBeVisible();
    expect(screen.queryByText(/Platform admin menonaktifkan/)).toBeNull();
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Masuk' })).toBeNull();
    // The SSO button is a later task: nothing SSO-shaped appears while sso is false.
    expect(screen.queryByText(/SSO/)).toBeNull();
  });

  it('keeps the form when the methods call fails: the server stays the judge', async () => {
    const gagal = Promise.reject(new TypeError('failed to fetch'));
    gagal.catch(() => undefined);
    const client = stub(() => gagal);
    renderWithI18n(<LoginScreen client={client} />);
    await act(async () => {
      await gagal.catch(() => undefined);
    });
    expect(screen.getByLabelText('Kata sandi')).toBeVisible();
  });

  it('has exactly one h1 and a labelled field for each input', () => {
    renderWithI18n(
      <LoginScreen client={stub(() => Promise.resolve({ sso: false, password: 'semua' }))} />,
    );
    expect(screen.getAllByRole('heading', { level: 1 })).toHaveLength(1);
    expect(screen.getByLabelText('Nama pengguna')).toBeVisible();
  });
});
