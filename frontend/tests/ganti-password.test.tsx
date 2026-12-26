import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {
  ApiError,
  GANTI_PASSWORD_EVENT,
  api,
  createApiClient,
  type ApiClient,
  type Me,
  type ValidasiErrorAdmin,
} from '../src/api/client';
import { AppRoot } from '../src/app/AppRoot';
import { useSesi } from '../src/features/auth/useSesi';
import { GantiPasswordForm } from '../src/features/keamanan/GantiPasswordForm';
import { KeamananScreen } from '../src/features/keamanan/KeamananScreen';
import { renderWithI18n } from './render';
import { galatItem } from './galat-helper';

vi.mock('../src/app/routes', () => ({
  RoutedScreens: ({ pathname }: { pathname: string }) => <p data-testid="layar">{pathname}</p>,
}));

const user = userEvent.setup({ delay: null });
const LAMA = 'sandi-lama-palsu-001';
const BARU = 'sandi-baru-palsu-002-xyz';

function makeMe(wajib: boolean): Me {
  return {
    pengguna_id: '00000000-0000-4000-8000-000000000001',
    username: 'dewi-baru',
    peran: ['operator'],
    ganti_password_wajib: wajib,
    mfa: { aktif: false, sisa_kode_pemulihan: 0 },
    metode_login: 'password',
    sso: { tertaut: false },
  } as unknown as Me;
}

function problem(status: number, kode: string, errors?: ValidasiErrorAdmin[]) {
  return new ApiError(status, { status, code: kode, ...(errors ? { errors } : {}) });
}

async function isi(lama: string, baru: string, ulang: string) {
  await user.type(screen.getByLabelText('Kata sandi lama'), lama);
  await user.type(screen.getByLabelText('Kata sandi baru'), baru);
  await user.type(screen.getByLabelText('Ulangi kata sandi baru'), ulang);
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('GantiPasswordForm', () => {
  it('mengirim kata sandi lama dan baru, mengosongkan isian, lalu memanggil onSelesai', async () => {
    const gantiPasswordMandiri = vi.fn().mockResolvedValue(undefined);
    const onSelesai = vi.fn();
    renderWithI18n(
      <GantiPasswordForm
        client={{ gantiPasswordMandiri } as unknown as ApiClient}
        onSelesai={onSelesai}
      />,
    );
    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    await waitFor(() => expect(onSelesai).toHaveBeenCalled());
    expect(gantiPasswordMandiri).toHaveBeenCalledWith({ password_lama: LAMA, password_baru: BARU });
    expect(screen.getByLabelText('Kata sandi lama')).toHaveValue('');
    expect(screen.getByLabelText('Kata sandi baru')).toHaveValue('');
  });

  it('tidak mengirim bila ulangan tidak sama', async () => {
    const gantiPasswordMandiri = vi.fn();
    renderWithI18n(
      <GantiPasswordForm
        client={{ gantiPasswordMandiri } as unknown as ApiClient}
        onSelesai={vi.fn()}
      />,
    );
    await isi(LAMA, BARU, `${BARU}x`);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    expect(gantiPasswordMandiri).not.toHaveBeenCalled();
    expect(screen.getByText('Kata sandi baru dan ulangannya belum sama.')).toBeInTheDocument();
  });

  it('403 reautentikasi_gagal: kata sandi lama salah, isian dikosongkan', async () => {
    const gantiPasswordMandiri = vi.fn().mockRejectedValue(problem(403, 'reauthentication_failed'));
    renderWithI18n(
      <GantiPasswordForm
        client={{ gantiPasswordMandiri } as unknown as ApiClient}
        onSelesai={vi.fn()}
      />,
    );
    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    expect(await screen.findByText('Kata sandi lama salah.')).toBeInTheDocument();
    expect(screen.getByLabelText('Kata sandi lama')).toHaveValue('');
  });

  it('409 password_berubah: kalimat masuk lagi dengan kata sandi sementara, isian dikosongkan', async () => {
    const gantiPasswordMandiri = vi.fn().mockRejectedValue(
      new ApiError(409, {
        status: 409,
        code: 'user_state_conflict',
        errors: [galatItem('', 'password_berubah')],
      }),
    );
    renderWithI18n(
      <GantiPasswordForm
        client={{ gantiPasswordMandiri } as unknown as ApiClient}
        onSelesai={vi.fn()}
      />,
    );
    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    expect(
      await screen.findByText(
        'Kata sandi akun Anda baru saja direset oleh admin. Masuk lagi dengan kata sandi sementara dari admin.',
      ),
    ).toBeInTheDocument();
    expect(screen.getByLabelText('Kata sandi lama')).toHaveValue('');
    expect(screen.getByLabelText('Kata sandi baru')).toHaveValue('');
  });

  it.each([
    ['terlalu_umum', undefined, 'Kata sandi baru terlalu umum. Pilih yang lain.'],
    ['sama_dengan_lama', undefined, 'Kata sandi baru harus berbeda dari yang lama.'],
    ['wajib', undefined, 'Kata sandi baru wajib diisi.'],
    ['rentang', 15, 'Panjang kata sandi baru tidak sesuai. Batasnya 15 karakter.'],
  ])('422 password_baru %s tampil di field kata sandi baru', async (kode, batas, kalimat) => {
    const gantiPasswordMandiri = vi
      .fn()
      .mockRejectedValue(
        problem(422, 'validation_error', [galatItem('password_baru', kode, batas)]),
      );
    renderWithI18n(
      <GantiPasswordForm
        client={{ gantiPasswordMandiri } as unknown as ApiClient}
        onSelesai={vi.fn()}
      />,
    );
    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    expect(await screen.findByText(kalimat)).toBeInTheDocument();
    // Aturan kata sandi baru yang menolak: yang lama tidak perlu diketik ulang.
    expect(screen.getByLabelText('Kata sandi lama')).toHaveValue(LAMA);
  });
});

describe('kartu Ganti kata sandi di Keamanan', () => {
  it('tampil di halaman Keamanan dan memberi tahu saat berhasil', async () => {
    const gantiPasswordMandiri = vi.fn().mockResolvedValue(undefined);
    const client = {
      me: vi.fn().mockResolvedValue(makeMe(false)),
      getMetodeAuth: vi.fn().mockResolvedValue({ sso: false, password: 'semua' }),
      gantiPasswordMandiri,
    } as unknown as ApiClient;
    renderWithI18n(<KeamananScreen client={client} />);
    expect(await screen.findByRole('heading', { name: 'Ganti kata sandi' })).toBeInTheDocument();
    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));
    expect(
      await screen.findByText('Kata sandi diganti. Sesi lain sudah keluar.'),
    ).toBeInTheDocument();
  });
});

describe('ganti kata sandi wajib', () => {
  const asli = window.location;
  beforeEach(() => {
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query) =>
        ({
          matches: true,
          media: query,
          addEventListener() {},
          removeEventListener() {},
        }) as unknown as MediaQueryList,
    );
    vi.spyOn(api, 'getSesi').mockResolvedValue({
      idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
      absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
      waktu_server: new Date().toISOString(),
    });
    window.history.replaceState(null, '', '/kuota');
  });
  afterEach(() => {
    Object.defineProperty(window, 'location', { configurable: true, value: asli });
    window.history.replaceState(null, '', '/');
  });

  it('flag true: hanya layar ganti kata sandi dan Keluar, tanpa shell; berhasil membuka layar tujuan', async () => {
    const me = vi
      .spyOn(api, 'me')
      .mockResolvedValueOnce(makeMe(true))
      .mockResolvedValue(makeMe(false));
    const ganti = vi.spyOn(api, 'gantiPasswordMandiri').mockResolvedValue(undefined);
    renderWithI18n(<AppRoot pathname="/kuota" search="" />);

    expect(
      await screen.findByRole('heading', { name: 'Ganti kata sandi sementara' }),
    ).toBeInTheDocument();
    expect(screen.queryByTestId('layar')).toBeNull();
    expect(screen.queryByRole('navigation')).toBeNull();
    expect(screen.getByRole('button', { name: 'Keluar' })).toBeInTheDocument();

    await isi(LAMA, BARU, BARU);
    await user.click(screen.getByRole('button', { name: 'Ganti kata sandi' }));

    await waitFor(() => expect(screen.getByTestId('layar')).toHaveTextContent('/kuota'));
    expect(ganti).toHaveBeenCalledWith({ password_lama: LAMA, password_baru: BARU });
    expect(me).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('heading', { name: 'Ganti kata sandi sementara' })).toBeNull();
  });

  it('flag false atau tidak ada: shell biasa', async () => {
    vi.spyOn(api, 'me').mockResolvedValue({
      ...makeMe(false),
      ganti_password_wajib: undefined,
    } as unknown as Me);
    renderWithI18n(<AppRoot pathname="/kuota" search="" />);
    expect(await screen.findByTestId('layar')).toHaveTextContent('/kuota');
  });

  it('403 ganti_password_diperlukan dari panggilan mana pun mengalihkan ke layar itu', async () => {
    vi.spyOn(api, 'me').mockResolvedValue(makeMe(false));
    renderWithI18n(<AppRoot pathname="/kuota" search="" />);
    await screen.findByTestId('layar');
    act(() => {
      window.dispatchEvent(new Event(GANTI_PASSWORD_EVENT));
    });
    expect(
      await screen.findByRole('heading', { name: 'Ganti kata sandi sementara' }),
    ).toBeInTheDocument();
  });

  it('klien: 403 ganti_password_diperlukan mengumumkan event, 403 lain tidak', async () => {
    const dengan = (kode: string) =>
      createApiClient({
        origin: 'http://localhost',
        fetch: async () =>
          new Response(JSON.stringify({ code: kode, status: 403, title: 'Forbidden' }), {
            status: 403,
            headers: { 'Content-Type': 'application/problem+json' },
          }),
      });
    const dengar = vi.fn();
    window.addEventListener(GANTI_PASSWORD_EVENT, dengar);
    await expect(dengan('forbidden').listUsers()).rejects.toBeInstanceOf(ApiError);
    expect(dengar).not.toHaveBeenCalled();
    await expect(dengan('password_change_required').listUsers()).rejects.toBeInstanceOf(ApiError);
    expect(dengar).toHaveBeenCalledTimes(1);
    window.removeEventListener(GANTI_PASSWORD_EVENT, dengar);
  });

  it('useSesi menandai me sebagai wajib ganti saat event datang', async () => {
    const client = {
      me: vi.fn().mockResolvedValue(makeMe(false)),
      getSesi: vi.fn().mockResolvedValue({
        idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
        absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
        waktu_server: new Date().toISOString(),
      }),
    } as unknown as ApiClient;
    const { result } = renderHook(() =>
      useSesi({ client, onBerakhir: vi.fn(), onKeluar: vi.fn() }),
    );
    await waitFor(() => expect(result.current.me?.ganti_password_wajib).toBe(false));
    act(() => {
      window.dispatchEvent(new Event(GANTI_PASSWORD_EVENT));
    });
    expect(result.current.me?.ganti_password_wajib).toBe(true);
  });
});
