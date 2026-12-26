import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { api, ApiError, type ApiClient, type Me } from '../src/api/client';
import { AppRoot } from '../src/app/AppRoot';
import { GantiPasswordWajibScreen } from '../src/features/auth/GantiPasswordWajibScreen';
import { LoginScreen } from '../src/features/auth/LoginScreen';
import { useSesi } from '../src/features/auth/useSesi';
import { KeamananScreen } from '../src/features/keamanan/KeamananScreen';
import { unduhTeks } from '../src/features/keamanan/RecoveryCodesPanel';
import { PayloadDialog } from '../src/features/log/PayloadDialog';
import { renderWithI18n } from './render';

vi.mock('../src/app/routes', () => ({
  RoutedScreens: ({ pathname }: { pathname: string }) => <p data-testid="layar">{pathname}</p>,
}));

const user = userEvent.setup({ delay: null });

function layar(lebar: boolean) {
  vi.spyOn(window, 'matchMedia').mockImplementation(
    (query) =>
      ({
        matches: lebar,
        media: query,
        addEventListener() {},
        removeEventListener() {},
      }) as unknown as MediaQueryList,
  );
}

function metode(sso: boolean, password: 'semua' | 'mati' | 'platform_admin' = 'semua') {
  return { getMetodeAuth: vi.fn().mockResolvedValue({ sso, password }) } as unknown as ApiClient;
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  window.history.replaceState(null, '', '/');
});

describe('1. login: satu cara masuk', () => {
  it('SSO aktif: satu aksi utama "Masuk" (tautan biru), tanpa form, tanpa pemisah "atau"', async () => {
    renderWithI18n(<LoginScreen client={metode(true)} />);
    const sso = await screen.findByRole('link', { name: 'Masuk' });
    expect(sso.tagName).toBe('A');
    expect(sso).toHaveClass('bg-primary', 'text-on-primary', 'auth-tekan');
    expect(screen.getByText(/penyedia identitas organisasi Anda/)).toBeVisible();
    expect(screen.queryByLabelText('Kata sandi')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Masuk' })).toBeNull();
    expect(screen.queryByText('atau')).toBeNull();
  });

  it('SSO mati: hanya form kata sandi, tanpa tautan SSO', async () => {
    const client = metode(false);
    renderWithI18n(<LoginScreen client={client} />);
    await waitFor(() => expect(client.getMetodeAuth).toHaveBeenCalled());
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.getByRole('button', { name: 'Masuk' })).toHaveClass('auth-tekan');
  });
});

describe('9. login: motif jalur dekoratif, tanpa gambar yang dimuat', () => {
  it.each([false, true])('lebar %s: dua SVG inline aria-hidden, tidak ada <img>', (lebar) => {
    layar(lebar);
    renderWithI18n(<LoginScreen client={metode(false)} />);
    expect(document.querySelectorAll('img')).toHaveLength(0);
    const motif = document.querySelectorAll('div[aria-hidden="true"].hidden > svg');
    expect(motif).toHaveLength(2);
    for (const svg of motif) expect(svg.parentElement).toHaveClass('hidden', 'expanded:grid');
  });
});

describe('3. layar ganti kata sandi wajib: fokus judul', () => {
  it('fokus mendarat di h1 tanpa bingkai m3-focus (sama dengan PageHeader)', () => {
    renderWithI18n(<GantiPasswordWajibScreen client={{} as ApiClient} onKeluar={() => {}} />);
    const judul = screen.getByRole('heading', { level: 1, name: 'Ganti kata sandi sementara' });
    expect(judul).toHaveFocus();
    expect(judul).toHaveAttribute('tabindex', '-1');
    expect(judul).not.toHaveClass('m3-focus');
  });
});

describe('4. MFA: pendaftaran kedaluwarsa menyembunyikan rahasia', () => {
  const KUNCI = 'CONTOHSECRETSINTETISBUKANASLI234';
  const me = {
    pengguna_id: '00000000-0000-4000-8000-000000000001',
    username: 'pengguna.contoh',
    peran: ['operator'],
    mfa: { aktif: false, sisa_kode_pemulihan: 0 },
    metode_login: 'password',
    sso: { tertaut: false },
  } as unknown as Me;

  it('setelah kedaluwarsa_at lewat: QR dan kunci hilang, kembali ke langkah kata sandi dengan ajakan mulai lagi', async () => {
    const klien = {
      me: vi.fn().mockResolvedValue(me),
      getMetodeAuth: vi.fn().mockResolvedValue({ sso: false, password: 'semua' }),
      mulaiDaftarMfaMandiri: vi.fn().mockImplementation(async () => ({
        otpauth_uri: `otpauth://totp/PoolRouter:x?secret=${KUNCI}`,
        rahasia_base32: KUNCI,
        kedaluwarsa_at: new Date(Date.now() + 1500).toISOString(),
      })),
    } as unknown as ApiClient;
    renderWithI18n(<KeamananScreen client={klien} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    await user.type(screen.getByLabelText('Kata sandi'), 'sandi-contoh-palsu');
    await user.click(screen.getByRole('button', { name: 'Lanjut' }));
    await screen.findByRole('heading', { name: 'Pindai kode QR' });
    expect(screen.getByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeVisible();

    // TTL pendaftaran dipendekkan ke 1,5 detik di stub; layar menyerah sendiri saat batas lewat.
    await waitFor(
      () => expect(screen.queryByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeNull(),
      {
        timeout: 4000,
      },
    );
    expect(screen.queryByRole('img', { name: /QR/ })).toBeNull();
    expect(screen.getByRole('heading', { name: 'Konfirmasi kata sandi' })).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent('Pendaftaran kedaluwarsa. Mulai lagi.');
    expect(screen.getByRole('button', { name: 'Lanjut' })).toBeInTheDocument();
  });
});

describe('5. banner kode pemulihan sekali di /keamanan', () => {
  it('shell tidak menampilkan RecoveryBanner di /keamanan (halamannya punya kartu status sendiri)', async () => {
    layar(true);
    const sedikit = {
      pengguna_id: '00000000-0000-4000-8000-000000000001',
      username: 'a',
      peran: ['operator'],
      mfa: { aktif: true, sisa_kode_pemulihan: 2 },
    };
    vi.spyOn(api, 'me').mockResolvedValue(sedikit as never);
    vi.spyOn(api, 'getSesi').mockResolvedValue({
      idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
      absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
      waktu_server: new Date().toISOString(),
    });
    const { unmount } = renderWithI18n(<AppRoot pathname="/keamanan" search="" />);
    await screen.findByTestId('layar');
    expect(screen.queryByText(/Sisa kode pemulihan/)).toBeNull();
    unmount();

    renderWithI18n(<AppRoot pathname="/kuota" search="" />);
    expect(await screen.findByText(/Sisa kode pemulihan/)).toBeVisible();
  });
});

describe('6. PayloadDialog: pesan menurut galat', () => {
  async function buka(galat: unknown) {
    const klien = { bukaPayload: vi.fn().mockRejectedValue(galat) } as unknown as ApiClient;
    renderWithI18n(
      <PayloadDialog
        isOpen
        kodeTransaksi="TRX-2026-0042"
        initialReason="Cek aduan W-2026-07"
        client={klien}
        onClose={() => {}}
      />,
    );
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Lihat payload' }));
    // 403 mfa_diperlukan membuka dialog step-up; membatalkannya melempar 403 aslinya ke dialog payload.
    if (galat instanceof ApiError && galat.code === 'mfa_required') {
      await user.click(await screen.findByRole('button', { name: 'Batal' }));
    }
  }
  const problem = (status: number, kode: string, retry: number | null = null) =>
    new ApiError(status, { status, code: kode }, retry);

  it.each([
    ['403 mfa_diperlukan', problem(403, 'mfa_required'), /butuh verifikasi MFA/],
    ['403 lain', problem(403, 'forbidden'), /Akses tidak diizinkan/],
    ['404', problem(404, 'not_found'), /Transaksi ini tidak ditemukan/],
    [
      '429 tanpa Retry-After',
      problem(429, 'dibatasi'),
      /Terlalu banyak percobaan\. Coba lagi beberapa/,
    ],
    ['429 dengan Retry-After', problem(429, 'dibatasi', 30), /Coba lagi dalam 30 detik/],
    ['503', problem(503, 'tidak_tersedia'), /Layanan sedang tidak tersedia/],
    ['jaringan putus', new TypeError('fetch gagal'), /Periksa koneksi/],
  ])('%s', async (_nama, galat, teks) => {
    await buka(galat);
    // Teks bisa terpecah oleh <b> (Retry-After), jadi cocokkan isi alert, bukan satu node.
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(teks);
    expect(screen.queryByText('Aksi belum berhasil. Coba lagi.')).toBeNull();
  });

  it('410 tanpa kode payload_dihapus tetap dibaca sebagai payload sudah dihapus', async () => {
    await buka(problem(410, 'gone'));
    expect(await screen.findByText('Payload sudah dihapus.')).toBeVisible();
  });
});

describe('7. unduhan Blob: URL dicabut setelah klik', () => {
  it('tidak dicabut sinkron saat klik, dicabut sesudah penundaan', () => {
    vi.useFakeTimers();
    const createObjectURL = vi.fn().mockReturnValue('blob:contoh');
    const revokeObjectURL = vi.fn();
    Object.assign(URL, { createObjectURL, revokeObjectURL });
    const urutan: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {
      urutan.push('klik');
    });
    revokeObjectURL.mockImplementation(() => urutan.push('cabut'));

    unduhTeks('isi', 'berkas.txt');
    expect(revokeObjectURL).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1000);
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:contoh');
    expect(urutan).toEqual(['klik', 'cabut']);
  });
});

describe('8. keluar gagal', () => {
  it('useSesi: logout ditolak tetap memanggil onKeluar(true); berhasil onKeluar(false)', async () => {
    const dasar = {
      me: vi.fn().mockResolvedValue({ username: 'a', peran: ['auditor'] }),
      getSesi: vi.fn().mockResolvedValue({
        idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
        absolut_berakhir_pada: new Date(Date.now() + 7_200_000).toISOString(),
        waktu_server: new Date().toISOString(),
      }),
    };
    const gagal = vi.fn();
    const a = renderHook(() =>
      useSesi({
        client: { ...dasar, logout: vi.fn().mockRejectedValue(new TypeError('putus')) } as never,
        onBerakhir: vi.fn(),
        onKeluar: gagal,
      }),
    );
    await act(async () => a.result.current.keluar());
    expect(gagal).toHaveBeenCalledWith(true);

    const ok = vi.fn();
    const b = renderHook(() =>
      useSesi({
        client: { ...dasar, logout: vi.fn().mockResolvedValue(undefined) } as never,
        onBerakhir: vi.fn(),
        onKeluar: ok,
      }),
    );
    await act(async () => b.result.current.keluar());
    expect(ok).toHaveBeenCalledWith(false);
  });

  it('layar masuk memperingatkan bahwa sesi mungkin masih aktif', () => {
    renderWithI18n(<LoginScreen client={metode(false)} search="?alasan=keluar_gagal" />);
    expect(screen.getByText('Keluar belum terkonfirmasi')).toBeVisible();
    expect(screen.getByText(/sesi Anda mungkin masih aktif di server/)).toBeVisible();
  });

  describe('LoginRoute', () => {
    beforeEach(() => layar(true));

    it('alasan=keluar_gagal: tidak memantul ke / walau server masih memegang sesi', async () => {
      const getSesi = vi.spyOn(api, 'getSesi').mockResolvedValue({
        idle_berakhir_pada: new Date(Date.now() + 3_600_000).toISOString(),
      } as never);
      vi.spyOn(api, 'getMetodeAuth').mockResolvedValue({ sso: false, password: 'semua' });
      window.history.replaceState(null, '', '/login?alasan=keluar_gagal');
      renderWithI18n(<AppRoot pathname="/login" search="?alasan=keluar_gagal" />);
      expect(await screen.findByText('Keluar belum terkonfirmasi')).toBeVisible();
      await waitFor(() => expect(screen.getByLabelText('Kata sandi')).toBeVisible());
      expect(getSesi).not.toHaveBeenCalled();
      expect(window.location.pathname).toBe('/login');
    });
  });
});
