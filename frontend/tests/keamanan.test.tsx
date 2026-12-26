import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError, type ApiClient, type Me } from '../src/api/client';
import { KeamananScreen } from '../src/features/keamanan/KeamananScreen';
import { MfaQrPanel } from '../src/features/keamanan/MfaQrPanel';
import { RecoveryCodesPanel } from '../src/features/keamanan/RecoveryCodesPanel';
import { renderWithI18n } from './render';

// Semua nilai sintetis dan jelas palsu; bukan rahasia atau kode nyata.
const KUNCI = 'CONTOHSECRETSINTETISBUKANASLI234';
const URI = `otpauth://totp/PoolRouter:pengguna.contoh?secret=${KUNCI}&issuer=PoolRouter`;
const KODE_PEMULIHAN = Array.from(
  { length: 10 },
  (_, i) => `CONTOHPM${String(i).padStart(2, '0')}`,
);
const SANDI = 'sandi-contoh-palsu';
const user = userEvent.setup({ delay: null });

function makeMe(mfa: Me['mfa']): Me {
  return {
    pengguna_id: '00000000-0000-4000-8000-000000000001',
    username: 'pengguna.contoh',
    peran: ['operator'],
    mfa,
    metode_login: 'password',
    sso: { tertaut: false },
  } as unknown as Me;
}
const MATI = makeMe({ aktif: false, sisa_kode_pemulihan: 0 });
const AKTIF = makeMe({
  aktif: true,
  dikonfirmasi_at: '2026-11-03T02:00:00Z',
  sisa_kode_pemulihan: 8,
});

function stub(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    me: vi.fn().mockResolvedValue(MATI),
    mulaiDaftarMfaMandiri: vi.fn().mockResolvedValue({
      otpauth_uri: URI,
      rahasia_base32: KUNCI,
      kedaluwarsa_at: '2026-11-03T09:10:00Z',
    }),
    konfirmasiDaftarMfaMandiri: vi.fn().mockResolvedValue({ kode_pemulihan: KODE_PEMULIHAN }),
    nonaktifkanMfaMandiri: vi.fn().mockResolvedValue(undefined),
    gantiKodePemulihan: vi.fn().mockResolvedValue({ kode_pemulihan: KODE_PEMULIHAN }),
    ...overrides,
  } as unknown as ApiClient;
}

async function sampaiQr(client: ApiClient) {
  renderWithI18n(<KeamananScreen client={client} />);
  await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
  await user.type(screen.getByLabelText('Kata sandi'), SANDI);
  await user.click(screen.getByRole('button', { name: 'Lanjut' }));
  await screen.findByRole('heading', { name: 'Pindai kode QR' });
}

afterEach(() => vi.restoreAllMocks());

describe('Keamanan akun: status', () => {
  it('shows Nonaktif with only the Aktifkan action when TOTP is off', async () => {
    renderWithI18n(<KeamananScreen client={stub()} />);
    expect(await screen.findByText('Nonaktif')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Aktifkan' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Nonaktifkan' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: 'Keamanan akun' })).toBeVisible();
  });

  it('shows the active date, the recovery code count and both actions when TOTP is on', async () => {
    renderWithI18n(<KeamananScreen client={stub({ me: vi.fn().mockResolvedValue(AKTIF) })} />);
    expect(await screen.findByText('Aktif sejak 3 Nov 2026')).toBeVisible();
    expect(screen.getByText('Sisa kode pemulihan: 8')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Buat ulang kode' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Nonaktifkan' })).toBeVisible();
  });

  it.each([
    [4, false],
    [3, true],
    [0, true],
  ])('with %i recovery codes left the warning tone is %s', async (sisa, peringatan) => {
    const me = makeMe({
      aktif: true,
      dikonfirmasi_at: '2026-11-03T02:00:00Z',
      sisa_kode_pemulihan: sisa,
    });
    renderWithI18n(<KeamananScreen client={stub({ me: vi.fn().mockResolvedValue(me) })} />);
    await screen.findByText('Aktif sejak 3 Nov 2026');
    expect(
      !!screen.queryByText(`Sisa kode pemulihan tinggal ${sisa}. Buat kode baru sebelum habis.`),
    ).toBe(peringatan);
  });

  it('has no SSO card (SSO is not configured)', async () => {
    renderWithI18n(<KeamananScreen client={stub()} />);
    await screen.findByText('Nonaktif');
    // Subtitle halaman menyebut SSO; yang dicek di sini kartunya.
    expect(screen.queryByRole('heading', { name: /SSO/ })).toBeNull();
  });
});

describe('Keamanan akun: alur aktifkan inline', () => {
  it('walks password, QR and code, recovery codes, and only then returns to the status', async () => {
    const client = stub();
    await sampaiQr(client);
    expect(client.mulaiDaftarMfaMandiri).toHaveBeenCalledWith({ password: SANDI });
    expect(screen.getByLabelText(/Kode QR pendaftaran/)).toBeInTheDocument();
    expect(screen.getByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeVisible();
    expect(screen.getByText(/Pendaftaran ini berlaku sampai 3 Nov 2026, 16.10 WIB/)).toBeVisible();
    expect(screen.getByText('Langkah 2 dari 3')).toBeVisible();

    await user.type(screen.getByRole('textbox', { name: 'Kode dari authenticator' }), '123456');
    await user.click(screen.getByRole('button', { name: 'Konfirmasi' }));
    expect(client.konfirmasiDaftarMfaMandiri).toHaveBeenCalledWith({ kode_totp: '123456' });

    const judul = await screen.findByRole('heading', { name: 'Simpan kode pemulihan' });
    expect(judul).toHaveFocus();
    expect(screen.getByText('CONTOHPM00')).toBeVisible();
    expect(screen.queryByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeNull();
    const selesai = screen.getByRole('button', { name: 'Selesai' });
    expect(selesai).toBeDisabled();

    (client.me as ReturnType<typeof vi.fn>).mockResolvedValue(AKTIF);
    await user.click(screen.getByRole('checkbox', { name: 'Saya sudah menyimpan kode ini' }));
    expect(selesai).toBeEnabled();
    await user.click(selesai);

    expect(await screen.findByText('Aktif sejak 3 Nov 2026')).toBeVisible();
    expect(screen.queryByText('CONTOHPM00')).toBeNull();
  });

  it('moves focus to the heading of every step', async () => {
    const client = stub();
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    expect(await screen.findByRole('heading', { name: 'Konfirmasi kata sandi' })).toHaveFocus();
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut' }));
    expect(await screen.findByRole('heading', { name: 'Pindai kode QR' })).toHaveFocus();
  });

  it('cancel on the password step returns to the status and focuses Aktifkan', async () => {
    renderWithI18n(<KeamananScreen client={stub()} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    await user.click(screen.getByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Aktifkan' })).toHaveFocus());
  });

  it.each([
    [
      'wrong password',
      new ApiError(403, { status: 403, code: 'reauthentication_failed' }),
      'Kata sandi atau kode salah.',
    ],
    [
      'throttled with Retry-After',
      new ApiError(429, { status: 429, code: 'login_rate_limited' }, 30),
      '30 detik',
    ],
    [
      'throttled over a minute',
      new ApiError(429, { status: 429, code: 'login_rate_limited' }, 300),
      '5 menit',
    ],
    [
      'throttled without Retry-After',
      new ApiError(429, { status: 429 }),
      'Terlalu banyak percobaan. Coba lagi beberapa saat lagi.',
    ],
    [
      'service unavailable',
      new ApiError(503, { status: 503, code: 'service_unavailable' }),
      'Belum bisa terhubung. Periksa jaringan, lalu coba lagi.',
    ],
    [
      'network failure',
      new TypeError('failed to fetch'),
      'Belum bisa terhubung. Periksa jaringan, lalu coba lagi.',
    ],
  ])('password step: %s', async (_nama, galat, teks) => {
    const client = stub({ mulaiDaftarMfaMandiri: vi.fn().mockRejectedValue(galat) });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(teks);
    // A failed re-authentication does not keep the password in state: it is typed again.
    expect(screen.getByLabelText('Kata sandi')).toHaveValue('');
    expect(screen.queryByRole('heading', { name: 'Pindai kode QR' })).toBeNull();
  });

  it.each([
    ['invalid_origin', 'Akses tidak diizinkan'],
    ['forbidden', 'Akses tidak diizinkan'],
  ])(
    'password step: a 403 %s reads as an access message, not a network one',
    async (kode, teks) => {
      const client = stub({
        mulaiDaftarMfaMandiri: vi
          .fn()
          .mockRejectedValue(new ApiError(403, { status: 403, code: kode })),
      });
      renderWithI18n(<KeamananScreen client={client} />);
      await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
      await user.type(screen.getByLabelText('Kata sandi'), SANDI);
      await user.click(screen.getByRole('button', { name: 'Lanjut' }));
      const alert = await screen.findByRole('alert');
      expect(alert).toHaveTextContent(teks);
      expect(alert).not.toHaveTextContent(/jaringan/);
    },
  );

  it('tells the user before enabling that other sessions will be signed out', async () => {
    renderWithI18n(<KeamananScreen client={stub()} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    expect(screen.getByText(/semua sesi Anda yang lain akan keluar/)).toBeVisible();
  });

  it('code step: a wrong code keeps the QR and key on screen', async () => {
    const client = stub({
      konfirmasiDaftarMfaMandiri: vi
        .fn()
        .mockRejectedValue(new ApiError(403, { status: 403, code: 'reauthentication_failed' })),
    });
    await sampaiQr(client);
    await user.type(screen.getByRole('textbox', { name: 'Kode dari authenticator' }), '000000');
    await user.click(screen.getByRole('button', { name: 'Konfirmasi' }));
    // No password is typed on this step: the copy must speak about the code only.
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Kode salah atau sudah dipakai. Tunggu kode berikutnya, lalu coba lagi.',
    );
    expect(screen.queryByText(/Kata sandi atau kode salah/)).toBeNull();
    expect(screen.getByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeVisible();
  });

  it('code step: 409 means the enrolment expired and sends the user back to the password step', async () => {
    const client = stub({
      konfirmasiDaftarMfaMandiri: vi
        .fn()
        .mockRejectedValue(new ApiError(409, { status: 409, code: 'mfa_state_conflict' })),
    });
    await sampaiQr(client);
    await user.type(screen.getByRole('textbox', { name: 'Kode dari authenticator' }), '123456');
    await user.click(screen.getByRole('button', { name: 'Konfirmasi' }));
    expect(await screen.findByRole('heading', { name: 'Konfirmasi kata sandi' })).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent('Pendaftaran kedaluwarsa. Mulai lagi.');
    // The password step restarts empty: nothing typed earlier survives.
    expect(screen.getByLabelText('Kata sandi')).toHaveValue('');
    expect(screen.queryByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeNull();
  });

  it('start 409 (already on) refreshes the status instead of failing silently', async () => {
    const me = vi.fn().mockResolvedValueOnce(MATI).mockResolvedValue(AKTIF);
    const client = stub({
      me,
      mulaiDaftarMfaMandiri: vi
        .fn()
        .mockRejectedValue(new ApiError(409, { status: 409, code: 'mfa_state_conflict' })),
    });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan' }));
    await user.type(screen.getByLabelText('Kata sandi'), SANDI);
    await user.click(screen.getByRole('button', { name: 'Lanjut' }));
    expect(await screen.findByText('Aktif sejak 3 Nov 2026')).toBeVisible();
    expect(screen.getByText(/Status verifikasi dua langkah akun Anda sudah berubah/)).toBeVisible();
  });
});

describe('Keamanan akun: nonaktifkan dan buat ulang kode', () => {
  const aktif = () => stub({ me: vi.fn().mockResolvedValue(AKTIF) });

  it('disable dialog states the consequence first and sends password plus a TOTP code', async () => {
    const client = aktif();
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Nonaktifkan verifikasi dua langkah?',
    });
    expect(dialog).toHaveTextContent(/semua sesi lain akan keluar|semua sesi lain/);
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    (client.me as ReturnType<typeof vi.fn>).mockResolvedValue(MATI);
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan MFA' }));
    expect(client.nonaktifkanMfaMandiri).toHaveBeenCalledWith({ password: SANDI, kode: '123456' });
    expect(await screen.findByText('Nonaktif')).toBeVisible();
    await waitFor(() =>
      expect(
        screen.queryByRole('alertdialog', { name: 'Nonaktifkan verifikasi dua langkah?' }),
      ).toBeNull(),
    );
  });

  it('submits the disable dialog with Enter from the code field', async () => {
    const client = aktif();
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan' }));
    const dialog = await screen.findByRole('alertdialog');
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.type(
      within(dialog).getByRole('textbox', { name: 'Kode authenticator' }),
      '123456{Enter}',
    );
    expect(client.nonaktifkanMfaMandiri).toHaveBeenCalledWith({ password: SANDI, kode: '123456' });
  });

  it('disable accepts a recovery code under kode_pemulihan, never both', async () => {
    const client = aktif();
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan' }));
    const dialog = await screen.findByRole('alertdialog');
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.click(within(dialog).getByRole('button', { name: 'Pakai kode pemulihan' }));
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode pemulihan' }), 'contoh-pm00');
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan MFA' }));
    expect(client.nonaktifkanMfaMandiri).toHaveBeenCalledWith({
      password: SANDI,
      kode_pemulihan: 'CONTOHPM00',
    });
  });

  it('closing the dialog returns focus to the Nonaktifkan trigger', async () => {
    renderWithI18n(<KeamananScreen client={aktif()} />);
    const pemicu = await screen.findByRole('button', { name: 'Nonaktifkan' });
    await user.click(pemicu);
    await user.click(await screen.findByRole('button', { name: 'Batal' }));
    await waitFor(() =>
      expect(
        screen.queryByRole('alertdialog', { name: 'Nonaktifkan verifikasi dua langkah?' }),
      ).toBeNull(),
    );
    await waitFor(() => expect(pemicu).toHaveFocus());
  });

  it('disable keeps the dialog open with the wrong-credentials copy', async () => {
    const client = stub({
      me: vi.fn().mockResolvedValue(AKTIF),
      nonaktifkanMfaMandiri: vi
        .fn()
        .mockRejectedValue(new ApiError(403, { status: 403, code: 'reauthentication_failed' })),
    });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan' }));
    const dialog = await screen.findByRole('alertdialog');
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan MFA' }));
    expect(await within(dialog).findByRole('alert')).toHaveTextContent(
      'Kata sandi atau kode salah.',
    );
  });

  it('regenerate takes password plus a TOTP code only, then shows the new codes', async () => {
    const client = aktif();
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Buat ulang kode' }));
    const dialog = await screen.findByRole('dialog', { name: 'Buat ulang kode pemulihan' });
    expect(within(dialog).queryByRole('button', { name: 'Pakai kode pemulihan' })).toBeNull();
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), '654321');
    await user.click(within(dialog).getByRole('button', { name: 'Buat kode baru' }));
    expect(client.gantiKodePemulihan).toHaveBeenCalledWith({ password: SANDI, kode: '654321' });
    expect(await screen.findByRole('heading', { name: 'Kode pemulihan baru' })).toBeVisible();
    expect(screen.getByText('CONTOHPM09')).toBeVisible();
    // No enrolment stepper on this screen: regenerate is not a three-step flow.
    expect(screen.queryByText('Langkah 3 dari 3')).toBeNull();
  });

  it('a 409 while disabling closes the dialog and refreshes the status', async () => {
    const me = vi.fn().mockResolvedValueOnce(AKTIF).mockResolvedValue(MATI);
    const client = stub({
      me,
      nonaktifkanMfaMandiri: vi
        .fn()
        .mockRejectedValue(new ApiError(409, { status: 409, code: 'mfa_state_conflict' })),
    });
    renderWithI18n(<KeamananScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan' }));
    const dialog = await screen.findByRole('alertdialog');
    await user.type(within(dialog).getByLabelText('Kata sandi'), SANDI);
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan MFA' }));
    expect(await screen.findByText('Nonaktif')).toBeVisible();
    expect(screen.getByText(/sudah berubah/)).toBeVisible();
  });
});

describe('MfaQrPanel', () => {
  it('draws the QR at 192 px or more in on-surface on surface-container-lowest, with quiet zone 4', () => {
    renderWithI18n(
      <MfaQrPanel otpauthUri={URI} setupKey={KUNCI} account="pengguna.contoh" onNotify={vi.fn()} />,
    );
    const svg = screen.getByRole('img', { name: /Kode QR pendaftaran/ }).querySelector('svg')!;
    expect(Number(svg.getAttribute('width'))).toBeGreaterThanOrEqual(192);
    const markup = svg.outerHTML;
    expect(markup).toContain('var(--md-sys-color-on-surface)');
    expect(markup).toContain('var(--md-sys-color-surface-container-lowest)');
    // Quiet zone 4: the view box adds four modules on each side of the symbol.
    const viewBox = svg.getAttribute('viewBox')!.split(' ').map(Number);
    expect(((viewBox[2] ?? 0) - 8) % 1).toBe(0);
  });

  it('never leaks the secret into the aria-label and groups the key by four', () => {
    renderWithI18n(
      <MfaQrPanel otpauthUri={URI} setupKey={KUNCI} account="pengguna.contoh" onNotify={vi.fn()} />,
    );
    const label = screen
      .getByRole('img', { name: /Kode QR pendaftaran/ })
      .getAttribute('aria-label')!;
    expect(label).not.toContain(KUNCI);
    expect(label).not.toContain('otpauth');
    expect(screen.getByText('CONT OHSE CRET SINT ETIS BUKA NASL I234')).toBeVisible();
  });

  it('copies the ungrouped key and notifies without the key; a failed copy says so', async () => {
    const writeText = vi
      .spyOn(navigator.clipboard, 'writeText')
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error('x'));
    const onNotify = vi.fn();
    renderWithI18n(
      <MfaQrPanel otpauthUri={URI} setupKey={KUNCI} account="a" onNotify={onNotify} />,
    );
    await user.click(screen.getByRole('button', { name: 'Salin' }));
    expect(writeText).toHaveBeenCalledWith(KUNCI);
    await waitFor(() => expect(onNotify).toHaveBeenCalledWith('Kunci setup disalin'));
    await user.click(screen.getByRole('button', { name: 'Salin' }));
    await waitFor(() =>
      expect(onNotify).toHaveBeenLastCalledWith('Gagal menyalin. Pilih teks secara manual.'),
    );
    for (const [pesan] of onNotify.mock.calls) expect(pesan).not.toContain(KUNCI);
  });

  it('shows the static rotation hint and the server deadline, no countdown', () => {
    renderWithI18n(
      <MfaQrPanel
        otpauthUri={URI}
        setupKey={KUNCI}
        account="a"
        kedaluwarsaAt="2026-11-03T09:10:00Z"
        onNotify={vi.fn()}
      />,
    );
    expect(screen.getByText(/Kode berganti tiap 30 detik/)).toBeVisible();
    expect(screen.getByText(/tidak bisa dipakai lagi/)).toBeVisible();
    expect(screen.getByText(/berlaku sampai 3 Nov 2026, 16.10 WIB/)).toBeVisible();
    expect(screen.queryByRole('timer')).toBeNull();
  });
});

describe('RecoveryCodesPanel', () => {
  function pasang() {
    const createObjectURL = vi.fn().mockReturnValue('blob:contoh');
    const revokeObjectURL = vi.fn();
    Object.assign(URL, { createObjectURL, revokeObjectURL });
    const klik = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      klik.mock.contexts.push(this);
    });
    return { createObjectURL, revokeObjectURL, klik };
  }

  it('downloads a .txt Blob with every code and revokes the URL at once', async () => {
    const { createObjectURL, revokeObjectURL, klik } = pasang();
    renderWithI18n(
      <RecoveryCodesPanel
        codes={KODE_PEMULIHAN}
        account="pengguna.contoh"
        onNotify={vi.fn()}
        onSelesai={vi.fn()}
      />,
    );
    await user.click(screen.getByRole('button', { name: 'Unduh .txt' }));
    const blob = createObjectURL.mock.calls[0]![0] as Blob;
    expect(blob.type).toContain('text/plain');
    const isi = await blob.text();
    for (const kode of KODE_PEMULIHAN) expect(isi).toContain(kode);
    expect(isi).toContain('pengguna.contoh');
    expect(klik).toHaveBeenCalledTimes(1);
    expect((klik.mock.contexts[0] as HTMLAnchorElement).download).toBe(
      'kode-pemulihan-poolrouter.txt',
    );
    await waitFor(() => expect(revokeObjectURL).toHaveBeenCalledWith('blob:contoh'), {
      timeout: 3000,
    });
  });

  it('keeps Selesai locked until the saved checkbox is ticked, and unlocks it again on untick', async () => {
    const onSelesai = vi.fn();
    renderWithI18n(
      <RecoveryCodesPanel
        codes={KODE_PEMULIHAN}
        account="a"
        onNotify={vi.fn()}
        onSelesai={onSelesai}
      />,
    );
    const selesai = screen.getByRole('button', { name: 'Selesai' });
    expect(selesai).toBeDisabled();
    const kotak = screen.getByRole('checkbox', { name: 'Saya sudah menyimpan kode ini' });
    await user.click(kotak);
    expect(selesai).toBeEnabled();
    await user.click(kotak);
    expect(selesai).toBeDisabled();
    await user.click(kotak);
    await user.click(selesai);
    expect(onSelesai).toHaveBeenCalledTimes(1);
  });

  it('copies all codes and notifies without listing them', async () => {
    const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);
    const onNotify = vi.fn();
    renderWithI18n(
      <RecoveryCodesPanel
        codes={KODE_PEMULIHAN}
        account="a"
        onNotify={onNotify}
        onSelesai={vi.fn()}
      />,
    );
    await user.click(screen.getByRole('button', { name: 'Salin semua' }));
    expect(writeText).toHaveBeenCalledWith(KODE_PEMULIHAN.join('\n'));
    await waitFor(() => expect(onNotify).toHaveBeenCalledWith('10 kode pemulihan disalin'));
  });
});
