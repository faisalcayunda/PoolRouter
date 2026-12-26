import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import {
  ApiError,
  type ApiClient,
  type Client,
  type PenggunaAdmin,
  type ValidasiErrorAdmin,
} from '../src/api/client';
import { OPERASI_MFA_SEGAR } from '../src/features/auth/useMfaSegar';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import { PenggunaDetailScreen } from '../src/features/pengguna/PenggunaDetailScreen';
import { PenggunaListScreen } from '../src/features/pengguna/PenggunaListScreen';
import { KEADAAN_PENGGUNA, pesanGalatPengguna } from '../src/features/pengguna/galat';
import { renderWithI18n } from './render';
import { galatItem } from './galat-helper';

/** Semua data sintetis; kata sandi sementara bukan bentuk sungguhan. */
const user = userEvent.setup({ delay: null });

const ID_SAYA = '00000000-0000-4000-8000-0000000000a1';
const ID_SITI = '00000000-0000-4000-8000-0000000000a2';
const ID_BUDI = '00000000-0000-4000-8000-0000000000a3';
const ID_BARU = '00000000-0000-4000-8000-0000000000a9';
const ID_CLIENT = '00000000-0000-4000-8000-0000000000c1';
const SANDI = 'AAAABBBBCCCCDDDD2345';
const ALASAN = 'Penugasan baru, tiket contoh 1.';

function pengguna(
  over: Partial<PenggunaAdmin> & Pick<PenggunaAdmin, 'pengguna_id' | 'username'>,
): PenggunaAdmin {
  return {
    aktif: true,
    client_id: null,
    client_nama: null,
    peran: [],
    mfa: { status: 'tidak_ada' },
    sso: { tertaut: false, ditautkan_at: null },
    ganti_password_wajib: false,
    dibuat_at: '2026-11-01T03:00:00Z',
    ...over,
  };
}

const SAYA = pengguna({
  pengguna_id: ID_SAYA,
  username: 'admin-contoh',
  peran: [{ peran: 'platform_admin', berlaku_sampai: null, diberikan_at: '2026-11-01T03:00:00Z' }],
  mfa: { status: 'aktif' },
});
const SITI = pengguna({
  pengguna_id: ID_SITI,
  username: 'siti-operator',
  peran: [
    { peran: 'operator', berlaku_sampai: null, diberikan_at: '2026-11-02T03:00:00Z' },
    {
      peran: 'auditor',
      berlaku_sampai: '2027-01-05T03:00:00Z',
      diberikan_at: '2026-11-02T03:00:00Z',
    },
  ],
  mfa: { status: 'aktif' },
  sso: { tertaut: true, ditautkan_at: '2026-11-03T03:00:00Z' },
});
const BUDI = pengguna({
  pengguna_id: ID_BUDI,
  username: 'budi-owner',
  aktif: false,
  client_id: ID_CLIENT,
  client_nama: 'Aplikasi Contoh A',
  peran: [{ peran: 'client_owner', berlaku_sampai: null, diberikan_at: '2026-11-02T03:00:00Z' }],
  ganti_password_wajib: true,
});

const CLIENT_A: Client = {
  client_id: ID_CLIENT,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
};

function problem(
  status: number,
  kode: string,
  extra: { detail?: string; errors?: ValidasiErrorAdmin[] } = {},
) {
  const { detail, errors } = extra;
  return new ApiError(status, {
    status,
    code: kode,
    // A 409 state conflict names its sub-case in one `errors[]` item (empty `loc`).
    ...(detail ? { errors: [galatItem('', detail)] } : errors ? { errors } : {}),
  });
}

function stub(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listUsers: vi.fn().mockResolvedValue([SAYA, SITI, BUDI]),
    getUser: vi.fn().mockResolvedValue(SITI),
    me: vi.fn().mockResolvedValue({
      pengguna_id: ID_SAYA,
      username: 'admin-contoh',
      peran: ['platform_admin'],
    }),
    getMetodeAuth: vi.fn().mockResolvedValue({ sso: false, password: 'semua' }),
    listClients: vi.fn().mockResolvedValue([CLIENT_A]),
    createUser: vi.fn().mockResolvedValue({
      pengguna: pengguna({
        pengguna_id: ID_BARU,
        username: 'dewi-baru',
        ganti_password_wajib: true,
      }),
      password_sementara: SANDI,
    }),
    resetUserPassword: vi.fn().mockResolvedValue({ password_sementara: SANDI }),
    grantUserRole: vi.fn().mockResolvedValue(SITI),
    revokeUserRole: vi.fn().mockResolvedValue(SITI),
    nonaktifkanUser: vi.fn().mockResolvedValue({ ...SITI, aktif: false }),
    aktifkanUser: vi.fn().mockResolvedValue(SITI),
    resetUserMfa: vi.fn().mockResolvedValue(undefined),
    unlinkUserSso: vi.fn().mockResolvedValue(undefined),
    verifikasiMfaSesi: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

function asRole(role: AdminRole | null, ui: ReactNode) {
  return renderWithI18n(<RoleProvider current={role}>{ui}</RoleProvider>);
}

async function isiAlasan(dialog: HTMLElement, teks = ALASAN) {
  await user.type(within(dialog).getByRole('textbox', { name: /Alasan/ }), teks);
}

beforeEach(() => window.history.replaceState(null, '', '/pengguna'));
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.history.replaceState(null, '', '/');
});

describe('step-up: operasi tulis pengguna', () => {
  it('semua tulis pengguna ada di OPERASI_MFA_SEGAR', () => {
    for (const nama of [
      'createUser',
      'resetUserPassword',
      'grantUserRole',
      'revokeUserRole',
      'nonaktifkanUser',
      'aktifkanUser',
      'resetUserMfa',
      'unlinkUserSso',
    ]) {
      expect(OPERASI_MFA_SEGAR).toContain(nama);
    }
  });
});

describe('daftar pengguna', () => {
  it('Forbidden untuk selain platform_admin dan tidak memuat data', () => {
    const client = stub();
    asRole('operator', <PenggunaListScreen client={client} />);
    expect(screen.getByText('Akses tidak diizinkan')).toBeInTheDocument();
    expect(client.listUsers).not.toHaveBeenCalled();
  });

  it('menampilkan baris, peran berbatas waktu, MFA, dan chip kata sandi sementara; tanpa kolom SSO saat sso mati', async () => {
    asRole('platform_admin', <PenggunaListScreen client={stub()} />);
    const tabel = within(await screen.findByRole('table'));
    expect(tabel.getAllByRole('columnheader').map((c) => c.textContent?.trim())).toEqual([
      'Pengguna',
      'Peran',
      'MFA',
      'Status',
      'Aksi',
    ]);
    const siti = within(tabel.getByRole('row', { name: /siti-operator/ }));
    expect(siti.getByText('Operator')).toBeInTheDocument();
    expect(siti.getByText(/Auditor sampai/)).toBeInTheDocument();
    const budi = within(tabel.getByRole('row', { name: /budi-owner/ }));
    expect(budi.getByText('Kata sandi sementara')).toBeInTheDocument();
    expect(budi.getByText('Aplikasi Contoh A')).toBeInTheDocument();
    expect(budi.getByText('Nonaktif')).toBeInTheDocument();
    expect(siti.getByRole('link', { name: 'Kelola pengguna siti-operator' })).toHaveAttribute(
      'href',
      `/pengguna/${ID_SITI}`,
    );
  });

  it('menambah kolom SSO hanya bila server menyalakannya', async () => {
    const client = stub({
      getMetodeAuth: vi.fn().mockResolvedValue({ sso: true, password: 'semua' }),
    });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    const tabel = within(await screen.findByRole('table'));
    await waitFor(() =>
      expect(tabel.getByRole('columnheader', { name: 'SSO' })).toBeInTheDocument(),
    );
  });

  it('menyaring menurut pencarian, peran, dan status, lalu mengosongkan filter', async () => {
    asRole('platform_admin', <PenggunaListScreen client={stub()} />);
    await screen.findByRole('table');
    const baris = () => screen.getAllByRole('row').length - 1;
    expect(baris()).toBe(3);

    await user.type(screen.getByRole('searchbox', { name: 'Cari pengguna' }), 'siti');
    expect(baris()).toBe(1);
    await user.clear(screen.getByRole('searchbox', { name: 'Cari pengguna' }));

    const peran = within(screen.getByRole('group', { name: 'Filter peran' }));
    await user.click(peran.getByRole('button', { name: 'Client owner' }));
    expect(baris()).toBe(1);
    expect(screen.getByText('budi-owner')).toBeInTheDocument();
    await user.click(peran.getByRole('button', { name: 'Semua peran' }));

    const status = within(screen.getByRole('group', { name: 'Filter status' }));
    await user.click(status.getByRole('button', { name: 'Nonaktif' }));
    expect(baris()).toBe(1);
    await user.click(peran.getByRole('button', { name: 'Platform admin' }));
    expect(screen.getByText('Tidak ada pengguna yang cocok')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Hapus filter' }));
    expect(baris()).toBe(3);
  });

  it('galat memuat menampilkan Coba lagi', async () => {
    const listUsers = vi
      .fn()
      .mockRejectedValueOnce(problem(503, 'service_unavailable'))
      .mockResolvedValue([SITI]);
    asRole('platform_admin', <PenggunaListScreen client={stub({ listUsers })} />);
    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByRole('table')).toBeInTheDocument();
  });
});

describe('tambah pengguna dimatikan menurut metode login', () => {
  it.each(['platform_admin', 'mati'] as const)(
    'password %s: tombol Tambah pengguna mati dengan penjelasan, dialog tidak terbuka',
    async (password) => {
      const client = stub({
        getMetodeAuth: vi.fn().mockResolvedValue({ sso: false, password }),
      });
      asRole('platform_admin', <PenggunaListScreen client={client} />);
      const tombol = await screen.findByRole('button', { name: 'Tambah pengguna' });
      await waitFor(() => expect(tombol).toBeDisabled());
      const alasan = screen.getByText(/Tambah pengguna dimatikan karena login dengan kata sandi/);
      expect(tombol).toHaveAttribute('aria-describedby', alasan.id);
      await user.click(tombol);
      expect(screen.queryByRole('dialog')).toBeNull();
    },
  );

  it('password semua: tombol hidup dan tanpa penjelasan', async () => {
    asRole('platform_admin', <PenggunaListScreen client={stub()} />);
    const tombol = await screen.findByRole('button', { name: 'Tambah pengguna' });
    await waitFor(() => expect(tombol).toBeEnabled());
    expect(screen.queryByText(/Tambah pengguna dimatikan/)).toBeNull();
  });
});

describe('tambah pengguna', () => {
  async function buka() {
    const client = stub();
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    return { client, dialog };
  }

  it('menampilkan kata sandi sementara sekali, menyalinnya, lalu membuangnya saat ditutup dan membuka detail', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.spyOn(navigator.clipboard ?? (navigator as never), 'writeText').mockImplementation(
      writeText,
    );
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const { client, dialog } = await buka();
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi-baru');
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));

    expect(client.createUser).toHaveBeenCalledWith({ username: 'dewi-baru', alasan: ALASAN });
    const sekali = await screen.findByRole('alertdialog', {
      name: 'Kata sandi sementara untuk dewi-baru',
    });
    expect(within(sekali).getByDisplayValue(SANDI)).toBeInTheDocument();
    expect(within(sekali).getByText('ditampilkan sekali')).toBeInTheDocument();
    expect(within(sekali).getByText(/hanya tampil sekali/)).toBeInTheDocument();

    await user.click(within(sekali).getByRole('button', { name: 'Salin' }));
    expect(writeText).toHaveBeenCalledWith(SANDI);

    await user.click(within(sekali).getByRole('button', { name: 'Sudah saya simpan' }));
    await waitFor(() => expect(screen.queryByDisplayValue(SANDI)).toBeNull());
    expect(document.body.textContent).not.toContain(SANDI);
    expect(window.location.pathname).toBe(`/pengguna/${ID_BARU}`);
  });

  it('mengirim client_id bila dipilih', async () => {
    const { client, dialog } = await buka();
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi-baru');
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Aplikasi Contoh A' }));
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
    await waitFor(() =>
      expect(client.createUser).toHaveBeenCalledWith({
        username: 'dewi-baru',
        client_id: ID_CLIENT,
        alasan: ALASAN,
      }),
    );
  });

  it('menolak kirim tanpa username atau alasan yang sah', async () => {
    const { client, dialog } = await buka();
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
    expect(client.createUser).not.toHaveBeenCalled();
    expect(within(dialog).getByText('Username harus 3 sampai 100 karakter.')).toBeInTheDocument();
    expect(
      within(dialog).getByText('Alasan wajib diisi dengan 10 sampai 500 karakter.'),
    ).toBeInTheDocument();
  });

  it.each(['Siti', 'siti operator', 'siti@x', 'siti/x'])(
    'username %s ditolak di klien tanpa memanggil server',
    async (nama) => {
      const { client, dialog } = await buka();
      await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), nama);
      await isiAlasan(dialog);
      await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
      expect(client.createUser).not.toHaveBeenCalled();
      expect(
        within(dialog).getByText(
          'Username hanya boleh berisi huruf kecil a sampai z, angka, titik, garis bawah, dan strip.',
        ),
      ).toBeInTheDocument();
    },
  );

  it('username a-z 0-9 . _ - diterima dan petunjuknya menyebut formatnya', async () => {
    const { client, dialog } = await buka();
    expect(within(dialog).getByText(/angka, titik, garis bawah, dan strip/)).toBeInTheDocument();
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi.baru_2-x');
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
    await waitFor(() =>
      expect(client.createUser).toHaveBeenCalledWith(
        expect.objectContaining({ username: 'dewi.baru_2-x' }),
      ),
    );
  });

  it('409 kata_sandi_dimatikan tampil sebagai kalimat di dialog', async () => {
    const createUser = vi
      .fn()
      .mockRejectedValue(problem(409, 'user_state_conflict', { detail: 'kata_sandi_dimatikan' }));
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi-baru');
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
    expect(
      await within(dialog).findByText(/Login dengan kata sandi dimatikan untuk akun ini/),
    ).toBeInTheDocument();
  });

  it('422 username sudah dipakai tampil sebagai kalimat, dan tidak ada kata sandi', async () => {
    const createUser = vi.fn().mockRejectedValue(
      problem(422, 'validation_error', {
        errors: [{ loc: ['username'], type: 'already_exists', msg: 'username: already_exists' }],
      }),
    );
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'siti-operator');
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
    expect(
      await within(dialog).findByText('Username sudah dipakai. Pilih username lain.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  async function isiDasar(dialog: HTMLElement) {
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi-baru');
    await isiAlasan(dialog);
  }
  const kirim = (dialog: HTMLElement) =>
    user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));
  const baris = (dialog: HTMLElement, peran: string) =>
    within(dialog).getByRole('group', { name: peran });

  it('menampilkan empat peran, petunjuk tanpa peran, dan intro yang menyebut peran bisa dipilih sekarang', async () => {
    const { dialog } = await buka();
    for (const nama of ['Platform admin', 'Client owner', 'Operator', 'Auditor']) {
      expect(within(dialog).getByRole('checkbox', { name: nama })).toBeInTheDocument();
    }
    expect(
      within(dialog).getByText(/Peran bisa dipilih sekarang atau diberikan nanti/),
    ).toBeInTheDocument();
    const petunjuk = 'Tanpa peran, akun belum bisa memakai konsol sampai diberi peran.';
    expect(within(dialog).getByText(petunjuk)).toBeInTheDocument();
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    expect(within(dialog).queryByText(petunjuk)).toBeNull();
  });

  it('tanpa peran: request tidak memuat peran', async () => {
    const { client, dialog } = await buka();
    await isiDasar(dialog);
    await kirim(dialog);
    await waitFor(() => expect(client.createUser).toHaveBeenCalled());
    expect(vi.mocked(client.createUser).mock.calls[0]?.[0]).not.toHaveProperty('peran');
  });

  it('mengirim peran yang dicentang dengan satu alasan, urut tetap, tanpa tanggal bila kosong', async () => {
    const { client, dialog } = await buka();
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Auditor' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Platform admin' }));
    await kirim(dialog);
    await waitFor(() =>
      expect(client.createUser).toHaveBeenCalledWith({
        username: 'dewi-baru',
        peran: [{ peran: 'platform_admin' }, { peran: 'auditor' }, { peran: 'operator' }],
        alasan: ALASAN,
      }),
    );
    await screen.findByRole('alertdialog', { name: 'Kata sandi sementara untuk dewi-baru' });
  });

  it('platform_admin tanpa tanggal berlaku sampai; operator dan auditor punya, auditor dengan catatan PoC', async () => {
    const { dialog } = await buka();
    await user.click(within(dialog).getByRole('checkbox', { name: 'Platform admin' }));
    expect(
      within(baris(dialog, 'Platform admin')).queryByText('Berlaku sampai (opsional)'),
    ).toBeNull();
    expect(within(dialog).getByText(/tidak bisa dibatasi waktu/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole('checkbox', { name: 'Auditor' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    const auditor = baris(dialog, 'Auditor');
    expect(within(auditor).getByText('Berlaku sampai (opsional)')).toBeInTheDocument();
    expect(within(auditor).getByText('Wajib untuk peran auditor di PoC.')).toBeInTheDocument();
    const operator = baris(dialog, 'Operator');
    expect(within(operator).getByText('Berlaku sampai (opsional)')).toBeInTheDocument();
    expect(within(operator).queryByText(/Wajib untuk peran auditor/)).toBeNull();
  });

  it('client_owner mati tanpa client dengan alasan yang sama seperti Beri peran, hidup setelah client dipilih', async () => {
    const { client, dialog } = await buka();
    const owner = within(dialog).getByRole('checkbox', { name: 'Client owner' });
    expect(owner).toBeDisabled();
    expect(
      within(dialog).getByText('Pilih client di atas untuk memberi peran ini.'),
    ).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Aplikasi Contoh A' }));
    expect(within(dialog).getByRole('checkbox', { name: 'Client owner' })).toBeEnabled();
    await user.click(within(dialog).getByRole('checkbox', { name: 'Client owner' }));
    await isiDasar(dialog);
    await kirim(dialog);
    await waitFor(() =>
      expect(client.createUser).toHaveBeenCalledWith({
        username: 'dewi-baru',
        client_id: ID_CLIENT,
        peran: [{ peran: 'client_owner' }],
        alasan: ALASAN,
      }),
    );
  });

  it('mengosongkan client setelah client_owner dicentang tidak mengirim client_owner', async () => {
    const { client, dialog } = await buka();
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Aplikasi Contoh A' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Client owner' }));
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Tanpa client' }));
    expect(within(dialog).getByRole('checkbox', { name: 'Client owner' })).toBeDisabled();
    await isiDasar(dialog);
    await kirim(dialog);
    await waitFor(() => expect(client.createUser).toHaveBeenCalled());
    expect(vi.mocked(client.createUser).mock.calls[0]?.[0]).not.toHaveProperty('peran');
  });

  it('memilih client lagi setelah mengosongkannya tidak mengembalikan centang client_owner', async () => {
    const { dialog } = await buka();
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Aplikasi Contoh A' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Client owner' }));
    expect(within(dialog).getByRole('checkbox', { name: 'Client owner' })).toBeChecked();
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Tanpa client' }));
    await user.click(within(dialog).getByRole('button', { name: /Client \(opsional\)/ }));
    await user.click(await screen.findByRole('option', { name: 'Aplikasi Contoh A' }));
    const owner = within(dialog).getByRole('checkbox', { name: 'Client owner' });
    expect(owner).toBeEnabled();
    expect(owner).not.toBeChecked();
  });

  it('mengetik tanggal sungguhan di baris operator mengirim berlaku_sampai akhir hari lokal', async () => {
    const { client, dialog } = await buka();
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    const operator = baris(dialog, 'Operator');
    await user.click(within(operator).getByRole('spinbutton', { name: /^hari/i }));
    await user.keyboard('15');
    await user.click(within(operator).getByRole('spinbutton', { name: /^bulan/i }));
    await user.keyboard('12');
    await user.click(within(operator).getByRole('spinbutton', { name: /^tahun/i }));
    await user.keyboard('2099');
    await kirim(dialog);
    await waitFor(() =>
      expect(client.createUser).toHaveBeenCalledWith({
        username: 'dewi-baru',
        peran: [
          { peran: 'operator', berlaku_sampai: new Date(2099, 11, 15, 23, 59, 59).toISOString() },
        ],
        alasan: ALASAN,
      }),
    );
  });

  it.each([
    ['peran/0/peran', 'sudah_dipakai', 'Peran ini sudah dipilih. Tiap peran hanya boleh sekali.'],
    ['peran/0/peran', 'butuh_client', 'Client owner butuh pengguna yang terikat client.'],
    [
      'peran/0/berlaku_sampai',
      'tidak_diizinkan',
      'Peran platform admin tidak bisa diberi tanggal berlaku sampai.',
    ],
  ])('path %s kode %s tampil di baris item', async (field, kode, teks) => {
    const createUser = vi
      .fn()
      .mockRejectedValue(problem(422, 'validation_error', { errors: [galatItem(field, kode)] }));
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Platform admin' }));
    await kirim(dialog);
    expect(await within(baris(dialog, 'Platform admin')).findByText(teks)).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('auditor tanpa tanggal tetap dikirim; server menolak (PoC) dan galat tampil di baris auditor, bukan spanduk', async () => {
    const createUser = vi.fn().mockRejectedValue(
      problem(422, 'validation_error', {
        errors: [
          {
            loc: ['peran', 0, 'berlaku_sampai'],
            type: 'missing',
            msg: 'peran.0.berlaku_sampai: missing',
          },
        ],
      }),
    );
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    await user.click(within(dialog).getByRole('checkbox', { name: 'Auditor' }));
    await kirim(dialog);
    // Urutan kirim: auditor (0), operator (1); indeks 0 menunjuk auditor.
    const pesan = await within(baris(dialog, 'Auditor')).findByText(
      'Peran auditor butuh tanggal berlaku sampai.',
    );
    expect(pesan).toBeInTheDocument();
    expect(within(baris(dialog, 'Operator')).queryByRole('alert')).toBeNull();
    expect(within(dialog).getAllByText('Peran auditor butuh tanggal berlaku sampai.')).toHaveLength(
      1,
    );
    expect(screen.queryByRole('alertdialog')).toBeNull();
    // Mengubah pilihan membersihkan galat.
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    expect(within(dialog).queryByText('Peran auditor butuh tanggal berlaku sampai.')).toBeNull();
  });

  it.each(['peran[0].berlaku_sampai', 'peran.0.berlaku_sampai'])(
    'bentuk path %s dipetakan per item',
    async (field) => {
      const createUser = vi
        .fn()
        .mockRejectedValue(
          problem(422, 'validation_error', { errors: [galatItem(field, 'lewat')] }),
        );
      const client = stub({ createUser });
      asRole('platform_admin', <PenggunaListScreen client={client} />);
      await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
      const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
      await isiDasar(dialog);
      await user.click(within(dialog).getByRole('checkbox', { name: 'Auditor' }));
      await kirim(dialog);
      expect(
        await within(baris(dialog, 'Auditor')).findByText(
          'Tanggal berlaku sampai harus di masa depan.',
        ),
      ).toBeInTheDocument();
    },
  );

  it('path tanpa indeks tampil di grup peran', async () => {
    const createUser = vi.fn().mockRejectedValue(
      problem(422, 'validation_error', {
        errors: [{ loc: ['peran'], type: 'client_required', msg: 'peran: client_required' }],
      }),
    );
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    await kirim(dialog);
    const grup = await within(dialog).findByRole('group', { name: 'Peran' });
    expect(
      within(grup).getByText('Client owner butuh pengguna yang terikat client.'),
    ).toBeInTheDocument();
    expect(within(baris(dialog, 'Operator')).queryByRole('alert')).toBeNull();
  });

  it('422 username tetap tampil di spanduk walau peran dipilih', async () => {
    const createUser = vi.fn().mockRejectedValue(
      problem(422, 'validation_error', {
        errors: [{ loc: ['username'], type: 'already_exists', msg: 'username: already_exists' }],
      }),
    );
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await isiDasar(dialog);
    await user.click(within(dialog).getByRole('checkbox', { name: 'Operator' }));
    await kirim(dialog);
    expect(
      await within(dialog).findByText('Username sudah dipakai. Pilih username lain.'),
    ).toBeInTheDocument();
  });

  it('membuka dialog kode MFA saat 403 mfa_diperlukan, lalu mengulang sekali', async () => {
    const createUser = vi
      .fn()
      .mockRejectedValueOnce(problem(403, 'mfa_required'))
      .mockResolvedValue({
        pengguna: pengguna({ pengguna_id: ID_BARU, username: 'dewi-baru' }),
        password_sementara: SANDI,
      });
    const client = stub({ createUser });
    asRole('platform_admin', <PenggunaListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah pengguna' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah pengguna' });
    await user.type(within(dialog).getByRole('textbox', { name: /Username/ }), 'dewi-baru');
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Buat pengguna' }));

    const stepUp = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.type(within(stepUp).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(stepUp).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));

    await screen.findByRole('alertdialog', { name: 'Kata sandi sementara untuk dewi-baru' });
    expect(client.verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '123456' });
    expect(createUser).toHaveBeenCalledTimes(2);
  });
});

describe('detail pengguna', () => {
  function detail(client: ApiClient, id = ID_SITI) {
    return asRole('platform_admin', <PenggunaDetailScreen penggunaId={id} client={client} />);
  }

  it('menampilkan peran, MFA, SSO, dan status; tombol Reset MFA hanya bila MFA ada', async () => {
    const client = stub();
    detail(client);
    expect(
      await screen.findByRole('heading', { level: 1, name: 'siti-operator' }),
    ).toBeInTheDocument();
    expect(client.getUser).toHaveBeenCalledWith(ID_SITI, expect.anything());
    expect(screen.getByRole('button', { name: 'Reset MFA' })).toBeInTheDocument();
    // SSO tertaut: baris SSO tampil walau metode SSO mati.
    expect(await screen.findByRole('button', { name: 'Lepas tautan SSO' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Nonaktifkan akun' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Cabut peran Operator' })).toBeInTheDocument();
  });

  it('tanpa MFA tidak ada tombol Reset MFA; akun nonaktif menawarkan Aktifkan', async () => {
    const client = stub({ getUser: vi.fn().mockResolvedValue(BUDI) });
    detail(client, ID_BUDI);
    await screen.findByRole('heading', { level: 1, name: 'budi-owner' });
    expect(screen.queryByRole('button', { name: 'Reset MFA' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Aktifkan akun' })).toBeInTheDocument();
    expect(screen.getByText('Kata sandi sementara')).toBeInTheDocument();
  });

  it('404 menampilkan keadaan tidak ditemukan', async () => {
    const client = stub({ getUser: vi.fn().mockRejectedValue(problem(404, 'not_found')) });
    detail(client);
    expect(await screen.findByText('Pengguna tidak ditemukan.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Kembali ke daftar pengguna' })).toHaveAttribute(
      'href',
      '/pengguna',
    );
  });

  it('nonaktifkan: akibat dulu, alasan wajib, lalu memuat ulang', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan akun' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Nonaktifkan siti-operator?' });
    expect(within(dialog).getByText(/semua sesinya berakhir/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan akun' }));
    expect(client.nonaktifkanUser).not.toHaveBeenCalled();
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan akun' }));
    await waitFor(() => expect(client.nonaktifkanUser).toHaveBeenCalledWith(ID_SITI, ALASAN));
    await waitFor(() => expect(client.getUser).toHaveBeenCalledTimes(2));
    expect(await screen.findByText('siti-operator dinonaktifkan')).toBeInTheDocument();
  });

  it('step-up pada tulis: kode MFA lalu pengulangan sekali', async () => {
    const resetUserMfa = vi
      .fn()
      .mockRejectedValueOnce(problem(403, 'mfa_required'))
      .mockResolvedValue(undefined);
    const client = stub({ resetUserMfa });
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Reset MFA' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Reset MFA siti-operator?' });
    expect(
      within(dialog).getByText(/MFA, kode pemulihan, dan semua sesi siti-operator dihapus/),
    ).toBeInTheDocument();
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Reset MFA' }));

    const stepUp = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.type(within(stepUp).getByRole('textbox', { name: 'Kode authenticator' }), '654321');
    await user.click(within(stepUp).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));
    await waitFor(() => expect(resetUserMfa).toHaveBeenCalledTimes(2));
    expect(client.verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '654321' });
    expect(resetUserMfa).toHaveBeenLastCalledWith(ID_SITI, ALASAN);
  });

  it('reset kata sandi menampilkan kata sandi sementara sekali dan membuangnya saat ditutup', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Reset kata sandi' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Reset kata sandi siti-operator?',
    });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Reset kata sandi' }));
    const sekali = await screen.findByRole('alertdialog', {
      name: 'Kata sandi sementara untuk siti-operator',
    });
    expect(within(sekali).getByDisplayValue(SANDI)).toBeInTheDocument();
    await user.click(within(sekali).getByRole('button', { name: 'Sudah saya simpan' }));
    await waitFor(() => expect(screen.queryByDisplayValue(SANDI)).toBeNull());
    expect(document.body.textContent).not.toContain(SANDI);
  });

  it('kata sandi sementara tetap tampil sekali walau muat ulang detail gagal, lalu dibuang saat ditutup', async () => {
    const getUser = vi
      .fn()
      .mockResolvedValueOnce(SITI)
      .mockRejectedValue(problem(503, 'service_unavailable'));
    detail(stub({ getUser }));
    await user.click(await screen.findByRole('button', { name: 'Reset kata sandi' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Reset kata sandi siti-operator?',
    });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Reset kata sandi' }));
    const sekali = await screen.findByRole('alertdialog', {
      name: 'Kata sandi sementara untuk siti-operator',
    });
    await waitFor(() => expect(getUser).toHaveBeenCalledTimes(2));
    expect(within(sekali).getByDisplayValue(SANDI)).toBeInTheDocument();
    await user.click(within(sekali).getByRole('button', { name: 'Sudah saya simpan' }));
    await waitFor(() => expect(screen.queryByDisplayValue(SANDI)).toBeNull());
    expect(document.body.textContent).not.toContain(SANDI);
  });

  it('beri peran: peran yang dipegang disembunyikan, client_owner mati tanpa client, tanggal tidak wajib', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Beri peran' }));
    const dialog = await screen.findByRole('dialog', { name: 'Beri peran ke siti-operator' });
    await user.click(within(dialog).getByRole('button', { name: /Peran/ }));
    const daftar = await screen.findByRole('listbox');
    const nama = within(daftar)
      .getAllByRole('option')
      .map((o) => o.textContent);
    expect(nama).toEqual(['Platform admin', 'Client owner']);
    expect(within(daftar).getByRole('option', { name: 'Client owner' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await user.click(within(daftar).getByRole('option', { name: 'Platform admin' }));
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Beri peran' }));
    await waitFor(() =>
      expect(client.grantUserRole).toHaveBeenCalledWith(ID_SITI, {
        peran: 'platform_admin',
        alasan: ALASAN,
      }),
    );
  });

  it('beri peran platform_admin: input berlaku sampai disembunyikan dan tanggal tidak dikirim', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Beri peran' }));
    const dialog = await screen.findByRole('dialog', { name: 'Beri peran ke siti-operator' });
    // Sebelum memilih peran, input tanggal ada.
    expect(within(dialog).getByText('Berlaku sampai (opsional)')).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: /Peran/ }));
    await user.click(
      within(await screen.findByRole('listbox')).getByRole('option', { name: 'Platform admin' }),
    );
    expect(within(dialog).queryByText('Berlaku sampai (opsional)')).toBeNull();
    expect(within(dialog).queryByRole('button', { name: 'Buka kalender' })).toBeNull();
    expect(within(dialog).getByText(/tidak bisa dibatasi waktu/)).toBeInTheDocument();
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Beri peran' }));
    await waitFor(() =>
      expect(client.grantUserRole).toHaveBeenCalledWith(ID_SITI, {
        peran: 'platform_admin',
        alasan: ALASAN,
      }),
    );
  });

  it('422 berlaku_sampai tidak_diizinkan pada grantUserRole tampil sebagai kalimat', async () => {
    const grantUserRole = vi.fn().mockRejectedValue(
      problem(422, 'validation_error', {
        errors: [
          { loc: ['berlaku_sampai'], type: 'not_allowed', msg: 'berlaku_sampai: not_allowed' },
        ],
      }),
    );
    const client = stub({ grantUserRole });
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Beri peran' }));
    const dialog = await screen.findByRole('dialog', { name: 'Beri peran ke siti-operator' });
    await user.click(within(dialog).getByRole('button', { name: /Peran/ }));
    await user.click(
      within(await screen.findByRole('listbox')).getByRole('option', { name: 'Platform admin' }),
    );
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Beri peran' }));
    expect(
      await within(dialog).findByText(
        'Peran platform admin tidak bisa diberi tanggal berlaku sampai.',
      ),
    ).toBeInTheDocument();
  });

  it('cabut peran memakai alasan dan peran yang dipilih', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Cabut peran Operator' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Cabut peran Operator dari siti-operator?',
    });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Cabut peran' }));
    await waitFor(() =>
      expect(client.revokeUserRole).toHaveBeenCalledWith(ID_SITI, 'operator', ALASAN),
    );
  });

  it('lepas tautan SSO memanggil unlinkUserSso', async () => {
    const client = stub();
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Lepas tautan SSO' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Lepas tautan SSO siti-operator?',
    });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Lepas tautan SSO' }));
    await waitFor(() => expect(client.unlinkUserSso).toHaveBeenCalledWith(ID_SITI, ALASAN));
  });

  it('dialog lepas tautan SSO menyebut semua sesi pengguna berakhir', async () => {
    detail(stub());
    await user.click(await screen.findByRole('button', { name: 'Lepas tautan SSO' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Lepas tautan SSO siti-operator?',
    });
    expect(
      within(dialog).getByText(/Semua sesi siti-operator yang sedang berjalan juga berakhir\./),
    ).toBeInTheDocument();
  });

  it('409 kata_sandi_dimatikan pada reset sandi dan lepas SSO tampil di dialog', async () => {
    const galat = problem(409, 'user_state_conflict', { detail: 'kata_sandi_dimatikan' });
    const client = stub({
      unlinkUserSso: vi.fn().mockRejectedValue(galat),
      resetUserPassword: vi.fn().mockRejectedValue(galat),
    });
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Lepas tautan SSO' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Lepas tautan SSO siti-operator?',
    });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Lepas tautan SSO' }));
    expect(
      await within(dialog).findByText(/Login dengan kata sandi dimatikan untuk akun ini/),
    ).toBeInTheDocument();
  });

  it('409 keadaan tidak cocok menampilkan kalimatnya dan memuat ulang data', async () => {
    const nonaktifkanUser = vi
      .fn()
      .mockRejectedValue(problem(409, 'user_state_conflict', { detail: 'sudah_nonaktif' }));
    const client = stub({ nonaktifkanUser });
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan akun' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Nonaktifkan siti-operator?' });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan akun' }));
    expect(await within(dialog).findByText('Pengguna sudah nonaktif.')).toBeInTheDocument();
    await waitFor(() => expect(client.getUser).toHaveBeenCalledTimes(2));
  });

  it('409 aksi diri sendiri tetap ditangani walau tombolnya terbuka', async () => {
    const nonaktifkanUser = vi.fn().mockRejectedValue(problem(409, 'self_action_forbidden'));
    // `me` gagal dibaca: server tetap penjaga terakhir.
    const client = stub({
      nonaktifkanUser,
      me: vi.fn().mockRejectedValue(problem(503, 'service_unavailable')),
    });
    detail(client);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan akun' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Nonaktifkan siti-operator?' });
    await isiAlasan(dialog);
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan akun' }));
    expect(
      await within(dialog).findByText(/tidak bisa dilakukan pada akun Anda sendiri/),
    ).toBeInTheDocument();
  });

  it('akun sendiri: nonaktifkan dan cabut platform_admin mati, reset sandi, MFA, dan SSO diganti tautan ke Keamanan', async () => {
    const client = stub({
      getUser: vi.fn().mockResolvedValue({
        ...SAYA,
        sso: { tertaut: true, ditautkan_at: '2026-11-03T03:00:00Z' },
      }),
    });
    detail(client, ID_SAYA);
    await screen.findByRole('heading', { level: 1, name: 'admin-contoh' });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Nonaktifkan akun' })).toBeDisabled(),
    );
    expect(screen.getByRole('button', { name: 'Cabut peran Platform admin' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Reset kata sandi' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Reset MFA' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Lepas tautan SSO' })).toBeNull();
    for (const tautan of screen.getAllByRole('link', { name: 'Atur di Keamanan akun' })) {
      expect(tautan).toHaveAttribute('href', '/keamanan');
    }
    // Memberi peran ke diri sendiri tetap boleh.
    expect(screen.getByRole('button', { name: 'Beri peran' })).toBeEnabled();
  });
});

describe('pesan galat pengguna', () => {
  async function pesan(error: unknown) {
    const { i18nInstance } = renderWithI18n(<div />);
    return pesanGalatPengguna(i18nInstance.t.bind(i18nInstance), i18nInstance, error);
  }

  it.each([
    ['peran_sudah_ada', 'Pengguna sudah memegang peran ini.'],
    ['peran_tidak_ada', 'Pengguna tidak memegang peran ini.'],
    ['sudah_aktif', 'Pengguna sudah aktif.'],
    ['sudah_nonaktif', 'Pengguna sudah nonaktif.'],
    ['mfa_tidak_ada', 'Pengguna tidak punya MFA untuk direset.'],
    ['sso_tidak_ada', 'Pengguna tidak punya tautan SSO untuk dilepas.'],
    [
      'kata_sandi_dimatikan',
      'Login dengan kata sandi dimatikan untuk akun ini. Kata sandi sementara atau melepas tautan SSO akan membuat akun tidak bisa masuk.',
    ],
    [
      'password_berubah',
      'Kata sandi akun Anda baru saja direset oleh admin. Masuk lagi dengan kata sandi sementara dari admin.',
    ],
  ])('409 pengguna_keadaan_tidak_cocok %s', async (detail, kalimat) => {
    expect(KEADAAN_PENGGUNA).toContain(detail);
    expect(await pesan(problem(409, 'user_state_conflict', { detail }))).toBe(kalimat);
  });

  it('409 keadaan tanpa detail yang dikenal memakai kalimat umum, bukan kode mentah', async () => {
    expect(await pesan(problem(409, 'user_state_conflict', { detail: 'baru' }))).toBe(
      'Keadaan pengguna sudah berubah. Data dimuat ulang, coba lagi.',
    );
  });

  it('409 aksi_diri_sendiri_dilarang', async () => {
    expect(await pesan(problem(409, 'self_action_forbidden'))).toMatch(/akun Anda sendiri/);
  });

  it.each([
    ['username', 'sudah_dipakai', 'Username sudah dipakai. Pilih username lain.'],
    [
      'username',
      'format',
      'Format username tidak sah. Pakai huruf kecil a sampai z, angka, titik, garis bawah, dan strip, 3 sampai 100 karakter.',
    ],
    ['client_id', 'tidak_ditemukan', 'Client tidak ditemukan.'],
    ['alasan', 'rentang', 'Alasan wajib diisi dengan 10 sampai 500 karakter.'],
    ['peran', 'butuh_client', 'Client owner butuh pengguna yang terikat client.'],
    ['peran', 'tidak_dikenal', 'Peran tidak dikenal.'],
    ['berlaku_sampai', 'wajib', 'Peran auditor butuh tanggal berlaku sampai.'],
    ['berlaku_sampai', 'lewat', 'Tanggal berlaku sampai harus di masa depan.'],
    [
      'berlaku_sampai',
      'tidak_diizinkan',
      'Peran platform admin tidak bisa diberi tanggal berlaku sampai.',
    ],
    ['password_baru', 'terlalu_umum', 'Kata sandi baru terlalu umum. Pilih yang lain.'],
    ['password_baru', 'sama_dengan_lama', 'Kata sandi baru harus berbeda dari yang lama.'],
    ['password_baru', 'wajib', 'Kata sandi baru wajib diisi.'],
    ['password_baru', 'rentang', 'Panjang kata sandi baru tidak sesuai.'],
    ['/password_baru', 'terlalu_umum', 'Kata sandi baru terlalu umum. Pilih yang lain.'],
  ])('422 validasi_gagal %s/%s', async (field, kode, kalimat) => {
    expect(
      await pesan(problem(422, 'validation_error', { errors: [galatItem(field, kode)] })),
    ).toBe(kalimat);
  });

  it('422 password_baru rentang membawa batas', async () => {
    expect(
      await pesan(
        problem(422, 'validation_error', {
          errors: [
            {
              loc: ['password_baru'],
              type: 'out_of_range',
              msg: 'password_baru: out_of_range',
              ctx: { limit: 15 },
            },
          ],
        }),
      ),
    ).toBe('Panjang kata sandi baru tidak sesuai. Batasnya 15 karakter.');
  });

  it.each([
    [403, 'reauthentication_failed', 'Kata sandi lama salah.'],
    [404, 'tidak_ditemukan', 'Pengguna tidak ditemukan.'],
    [403, 'forbidden', 'Akses tidak diizinkan'],
    [429, 'login_rate_limited', 'Terlalu banyak percobaan. Coba lagi nanti.'],
  ])('%s %s', async (status, kode, kalimat) => {
    expect(await pesan(problem(status, kode))).toBe(kalimat);
  });

  it('429 dengan Retry-After panjang menyebut menit', async () => {
    expect(await pesan(new ApiError(429, { status: 429, code: 'login_rate_limited' }, 120))).toBe(
      'Terlalu banyak percobaan. Coba lagi dalam 2 menit.',
    );
  });

  it('503 jatuh ke kalimat server bersama', async () => {
    expect(await pesan(problem(503, 'service_unavailable'))).toMatch(/Permintaan belum berhasil/);
  });
});
