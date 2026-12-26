import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { api, ApiError } from '../src/api/client';
import { AppRoot } from '../src/app/AppRoot';
import { renderWithI18n } from './render';

/** Layar diganti stub supaya tes ini hanya menguji router (ARC-259), bukan isi layar. */
vi.mock('../src/app/routes', () => ({
  preloadRoute: () => {},
  RoutedScreens: ({ pathname, search }: { pathname: string; search: string }) => (
    <p data-testid="layar">{`${pathname}${search}`}</p>
  ),
}));

const user = userEvent.setup({ delay: null });

describe('navigasi sisi klien AppRoot', () => {
  let me: ReturnType<typeof vi.spyOn>;
  let assign: ReturnType<typeof vi.fn>;
  const asli = window.location;

  beforeEach(() => {
    window.history.replaceState(null, '', '/nik');
    // Drawer standar (>= 1200 px) supaya link nav selalu ter-render; yang modal tertutup di jsdom.
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query) =>
        ({
          matches: true,
          media: query,
          addEventListener() {},
          removeEventListener() {},
        }) as unknown as MediaQueryList,
    );
    me = vi.spyOn(api, 'me').mockResolvedValue({
      pengguna_id: '00000000-0000-4000-8000-000000000001',
      username: 'a',
      peran: ['platform_admin'],
      ganti_password_wajib: false,
      mfa: { aktif: true, sisa_kode_pemulihan: 8 },
      metode_login: 'password',
      sso: { tertaut: false },
    });
    vi.spyOn(api, 'getSesi').mockResolvedValue({
      idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
      absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
      waktu_server: new Date().toISOString(),
    });
    assign = vi.fn();
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: {
        ...asli,
        assign,
        get pathname() {
          return asli.pathname;
        },
        get search() {
          return asli.search;
        },
      },
    });
  });
  afterEach(() => {
    Object.defineProperty(window, 'location', { configurable: true, value: asli });
    vi.restoreAllMocks();
  });

  it('klik nav mengganti layar tanpa reload dan tanpa memuat ulang sesi', async () => {
    renderWithI18n(<AppRoot pathname="/nik" search="" />);
    expect(await screen.findByTestId('layar')).toHaveTextContent('/nik');

    await user.click(screen.getAllByRole('link', { name: /kuota/i })[0]!);

    await waitFor(() => expect(screen.getByTestId('layar')).toHaveTextContent('/kuota'));
    expect(window.location.pathname).toBe('/kuota');
    expect(assign).not.toHaveBeenCalled();
    expect(me).toHaveBeenCalledTimes(1);
    expect(screen.queryByText(/memuat/i)).not.toBeInTheDocument();
  });

  it('popstate (Back) mengganti layar', async () => {
    renderWithI18n(<AppRoot pathname="/nik" search="" />);
    await screen.findByTestId('layar');
    await user.click(screen.getAllByRole('link', { name: /kuota/i })[0]!);
    await waitFor(() => expect(screen.getByTestId('layar')).toHaveTextContent('/kuota'));

    await act(async () => {
      window.history.replaceState(null, '', '/audit');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });

    await waitFor(() => expect(screen.getByTestId('layar')).toHaveTextContent('/audit'));
    expect(me).toHaveBeenCalledTimes(1);
  });
});

describe('layar pertama per peran dan bahasa tersimpan', () => {
  const asli = window.location;
  let assign: ReturnType<typeof vi.fn>;

  const sesiBaru = () => ({
    idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
    absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
    waktu_server: new Date().toISOString(),
  });
  const identitas = (peran: string, bahasa?: 'id' | 'en' | null) => ({
    pengguna_id: '00000000-0000-4000-8000-000000000001',
    username: 'a',
    peran: [peran],
    mfa: { aktif: true, sisa_kode_pemulihan: 8 },
    metode_login: 'password',
    sso: { tertaut: false },
    ...(bahasa === undefined ? {} : { bahasa_ui: bahasa }),
  });

  beforeEach(() => {
    window.history.replaceState(null, '', '/');
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query) =>
        ({
          matches: true,
          media: query,
          addEventListener() {},
          removeEventListener() {},
        }) as unknown as MediaQueryList,
    );
    vi.spyOn(api, 'getSesi').mockResolvedValue(sesiBaru());
    assign = vi.fn();
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: {
        ...asli,
        assign,
        get pathname() {
          return asli.pathname;
        },
        get search() {
          return asli.search;
        },
      },
    });
  });
  afterEach(() => {
    Object.defineProperty(window, 'location', { configurable: true, value: asli });
    vi.restoreAllMocks();
  });

  it.each([
    ['platform_admin', '/kuota'],
    ['client_owner', '/client'],
  ])('%s yang membuka / dialihkan ke %s tanpa riwayat tambahan', async (peran, tujuan) => {
    vi.spyOn(api, 'me').mockResolvedValue(identitas(peran) as never);
    renderWithI18n(<AppRoot pathname="/" search="" />);

    await waitFor(() => expect(screen.getByTestId('layar')).toHaveTextContent(tujuan));
    expect(window.location.pathname).toBe(tujuan);
    expect(screen.queryByText(/akses tidak diizinkan/i)).not.toBeInTheDocument();
    expect(assign).not.toHaveBeenCalled();
  });

  it.each(['operator', 'auditor'])('%s tetap di / (log transaksi)', async (peran) => {
    vi.spyOn(api, 'me').mockResolvedValue(identitas(peran) as never);
    renderWithI18n(<AppRoot pathname="/" search="" />);

    expect(await screen.findByTestId('layar')).toHaveTextContent(/^\/$/);
    expect(window.location.pathname).toBe('/');
  });

  it('menerapkan bahasa tersimpan pengguna bila tidak ada ?bahasa=', async () => {
    vi.spyOn(api, 'me').mockResolvedValue(identitas('operator', 'en') as never);
    const { i18nInstance } = renderWithI18n(<AppRoot pathname="/" search="" />);

    await waitFor(() => expect(i18nInstance.language).toBe('en'));
    expect(document.documentElement.lang).toBe('en');
  });

  it('?bahasa= menang atas preferensi tersimpan', async () => {
    vi.spyOn(api, 'me').mockResolvedValue(identitas('operator', 'en') as never);
    const { i18nInstance } = renderWithI18n(<AppRoot pathname="/" search="?bahasa=id" />);

    await screen.findByTestId('layar');
    expect(i18nInstance.language).toBe('id');
  });

  it('tanpa preferensi tersimpan, bahasa tetap id', async () => {
    vi.spyOn(api, 'me').mockResolvedValue(identitas('operator', null) as never);
    const { i18nInstance } = renderWithI18n(<AppRoot pathname="/" search="" />);
    await screen.findByTestId('layar');
    expect(i18nInstance.language).toBe('id');
  });

  it('kunjungan pertama tanpa sesi (401 dari /auth/me) ke /login polos, bukan sesi_berakhir', async () => {
    vi.spyOn(api, 'me').mockRejectedValue(new ApiError(401, { status: 401 }));
    renderWithI18n(<AppRoot pathname="/kuota" search="" />);

    await waitFor(() => expect(assign).toHaveBeenCalledTimes(1));
    expect(assign).toHaveBeenCalledWith('/login');
  });
});
