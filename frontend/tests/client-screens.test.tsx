import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { act, cleanup, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { i18n } from 'i18next';
import type { ReactNode } from 'react';
import {
  ApiError,
  type ApiClient,
  type Client,
  type Credential,
  type WebhookConfig,
  type WebhookLog,
} from '../src/api/client';
import { AppShell } from '../src/app/AppShell';
import { peranShell } from '../src/app/AppRoot';
import { ClientDetailScreen } from '../src/features/client/ClientDetailScreen';
import { ClientListScreen } from '../src/features/client/ClientListScreen';
import { CredentialsScreen } from '../src/features/client/CredentialsScreen';
import { WebhookScreen } from '../src/features/client/WebhookScreen';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { renderWithI18n } from './render';
import { galatItem } from './galat-helper';

/** S08, S08b, S09, S09a (ARC-104). Semua data sintetis; nilai yang tampil sekali berisi teks contoh. */
const user = userEvent.setup({ delay: null });

const CLIENT_ID = '00000000-0000-4000-8000-0000000000c1';
const LAIN_ID = '00000000-0000-4000-8000-0000000000c2';
const CRED_A = '00000000-0000-4000-8000-0000000000d1';
const CRED_B = '00000000-0000-4000-8000-0000000000d2';
const CRED_C = '00000000-0000-4000-8000-0000000000d3';
/** Dipakai di dua dialog "tampil sekali"; sengaja bukan bentuk kunci sungguhan. */
const TAMPIL_SEKALI = 'contoh-tampil-sekali-q7x';

const CLIENT_A: Client = {
  client_id: CLIENT_ID,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
};
const CLIENT_B: Client = {
  ...CLIENT_A,
  client_id: LAIN_ID,
  nama: 'Aplikasi Contoh B',
  aktif: false,
};

const CREDS: Credential[] = [
  {
    credential_id: CRED_A,
    jenis: 'oauth2',
    status: 'aktif',
    kedaluwarsa_at: '2027-01-05T03:00:00Z',
  },
  {
    credential_id: CRED_B,
    jenis: 'api_key',
    status: 'dicabut',
    dicabut_at: '2026-10-01T03:00:00Z',
  },
];

const PRATINJAU = {
  akan_cancelled: 3,
  akan_failed: 1,
  dihitung_pada: '2026-11-10T03:00:00Z',
};

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listClients: vi.fn().mockResolvedValue([CLIENT_A, CLIENT_B]),
    getClient: vi.fn().mockResolvedValue(CLIENT_A),
    addClient: vi.fn().mockResolvedValue(CLIENT_A),
    updateClient: vi.fn().mockResolvedValue(CLIENT_A),
    aktifkanClient: vi.fn().mockResolvedValue({ ...CLIENT_A, aktif: true }),
    pratinjauNonaktifClient: vi.fn().mockResolvedValue(PRATINJAU),
    nonaktifkanClient: vi.fn().mockResolvedValue({
      jumlah_cancelled: 3,
      jumlah_failed: 1,
      dilakukan_pada: '2026-11-10T03:01:00Z',
    }),
    listCredentials: vi.fn().mockResolvedValue(CREDS),
    createCredential: vi.fn().mockResolvedValue({
      credential_id: CRED_C,
      client_id: CLIENT_ID,
      secret: TAMPIL_SEKALI,
    }),
    pratinjauCabutCredential: vi.fn().mockResolvedValue(PRATINJAU),
    cabutCredential: vi.fn().mockResolvedValue({ ...CREDS[0], status: 'dicabut' }),
    getWebhookConfig: vi.fn().mockResolvedValue({
      aktif: true,
      webhook_url: 'https://client.example.test/hook',
      secret_versi: 2,
    }),
    putWebhookConfig: vi.fn().mockResolvedValue({ aktif: true }),
    listWebhookLog: vi.fn().mockResolvedValue([]),
    getClientEndpoints: vi.fn().mockResolvedValue({ endpoint_ids: [] }),
    listEndpoints: vi.fn().mockResolvedValue([]),
    listProviders: vi.fn().mockResolvedValue([]),
    listDownstreamPools: vi.fn().mockResolvedValue([]),
    rotateWebhookSecret: vi.fn().mockResolvedValue({ secret_versi: 3, secret: TAMPIL_SEKALI }),
    ...overrides,
  } as unknown as ApiClient;
}

let en: i18n;

beforeAll(async () => {
  en = createI18n({ throwOnMissingKey: true });
  await loadLanguage(en, 'en');
});

function asRole(role: AdminRole | null, ui: ReactNode, lng: 'id' | 'en' = 'id') {
  return renderWithI18n(<RoleProvider current={role}>{ui}</RoleProvider>, {
    ...(lng === 'en' ? { instance: en } : {}),
  });
}

async function paste(
  label: string,
  text: string,
  scope: Pick<typeof screen, 'getByLabelText'> = screen,
) {
  const field = scope.getByLabelText(label);
  await user.click(field);
  await user.paste(text);
}

async function clear(label: string) {
  await user.clear(screen.getByLabelText(label));
}

afterEach(cleanup);

/** Benar bila `y` muncul setelah `x` dalam urutan dokumen. */
function sesudah(x: Element, y: Element): boolean {
  return (x.compareDocumentPosition(y) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
}

describe('peran client_owner di shell', () => {
  it('dikenali sebagai peran admin, bukan dibuang menjadi null', () => {
    expect(peranShell(['client_owner'])).toBe('client_owner');
    expect(peranShell(['tidak_dikenal'])).toBeNull();
  });

  it('platform_admin menang atas peran lain, urutan kontrak dipakai', () => {
    // Urutan kontrak `Me.peran`: platform_admin, auditor, operator, client_owner.
    expect(peranShell(['platform_admin', 'auditor'])).toBe('platform_admin');
    expect(peranShell(['auditor', 'platform_admin'])).toBe('platform_admin');
    expect(peranShell(['auditor', 'operator'])).toBe('auditor');
    expect(peranShell(['operator', 'client_owner'])).toBe('operator');
    expect(peranShell(['tidak_dikenal', 'client_owner'])).toBe('client_owner');
    expect(peranShell([])).toBeNull();
    expect(peranShell(undefined)).toBeNull();
  });
});

describe('S08 daftar client', () => {
  it('lists clients with the columns of the Penpot frame and per-row actions', async () => {
    asRole('platform_admin', <ClientListScreen client={stubClient()} />);

    const table = within(await screen.findByRole('table'));
    expect(table.getAllByRole('columnheader').map((kolom) => kolom.textContent?.trim())).toEqual([
      'Client',
      'Client ID',
      'Status',
      'Aksi',
    ]);
    // Jenis kredensial dan waktu pembuatan tidak ada di GET /clients, jadi kolomnya tidak ada.
    expect(table.queryByRole('columnheader', { name: 'Jenis kredensial' })).toBeNull();
    expect(table.queryByRole('columnheader', { name: 'Dibuat' })).toBeNull();
    const baris = within(table.getByRole('row', { name: /Aplikasi Contoh A/ }));
    expect(baris.getByText('Aktif')).toBeInTheDocument();
    // The long id stays on one line: truncated with the full value in the title.
    const id = baris.getByText(CLIENT_ID);
    expect(id).toHaveAttribute('title', CLIENT_ID);
    expect(id).toHaveClass('truncate');
    expect(id).not.toHaveClass('break-all');
    // Tidak ada placeholder "—": kolom tanpa sumber data sudah dihapus.
    expect(baris.queryByText('\u2014')).toBeNull();
    expect(baris.queryByText(/burst, isi ulang/)).toBeNull();
    expect(table.getByRole('row', { name: /Aplikasi Contoh B/ })).toHaveTextContent('Nonaktif');
    expect(
      baris.getByRole('link', { name: 'Buat kredensial untuk client Aplikasi Contoh A' }),
    ).toHaveAttribute('href', `/client/${CLIENT_ID}/kredensial`);
    expect(baris.getByRole('link', { name: 'Kelola client Aplikasi Contoh A' })).toHaveAttribute(
      'href',
      `/client/${CLIENT_ID}`,
    );
    expect(screen.getByRole('button', { name: 'Tambah client' })).toBeInTheDocument();
    expect(
      screen.getByText(
        'Aplikasi yang memanggil PoolRouter. Secret hanya tampil sekali saat dibuat.',
      ),
    ).toBeInTheDocument();
  });

  it('lets the row actions wrap with a gap instead of running together on a narrow screen', async () => {
    asRole('platform_admin', <ClientListScreen client={stubClient()} />);

    const table = within(await screen.findByRole('table'));
    const baris = within(table.getByRole('row', { name: /Aplikasi Contoh A/ }));
    const aksi = baris.getByRole('link', { name: /Kelola client/ }).parentElement;
    expect(aksi).toBe(
      baris.getByRole('link', { name: /Buat kredensial untuk client/ }).parentElement,
    );
    // `col-span-full`: in the 390 px card layout the cell is a two-column grid, and without it the
    // actions were squeezed into the 40% label column and ran together.
    expect(aksi).toHaveClass('col-span-full', 'flex-wrap', 'gap-x-2', 'gap-y-1');
    expect(aksi).not.toHaveClass('flex-nowrap');
  });

  it('shows the empty state to a platform admin with the add action', async () => {
    const client = stubClient({ listClients: vi.fn().mockResolvedValue([]) });
    asRole('platform_admin', <ClientListScreen client={client} />);

    expect(await screen.findByRole('heading', { name: 'Belum ada client' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Tambah client' })).toBeInTheDocument();
  });

  it('gives client_owner the list without any write action', async () => {
    const client = stubClient({ listClients: vi.fn().mockResolvedValue([CLIENT_A]) });
    asRole('client_owner', <ClientListScreen client={client} />);

    expect(await screen.findByRole('table')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Tambah client' })).toBeNull();
    expect(screen.getByRole('link', { name: 'Kelola client Aplikasi Contoh A' })).toBeVisible();
  });

  it.each(['operator', 'auditor'] as const)('shows 403 to %s without calling the API', (role) => {
    const client = stubClient();
    asRole(role, <ClientListScreen client={client} />);

    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(client.listClients).not.toHaveBeenCalled();
  });

  it('shows an error with a retry that loads again', async () => {
    const listClients = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce([CLIENT_A]);
    asRole('platform_admin', <ClientListScreen client={stubClient({ listClients })} />);

    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByText('Aplikasi Contoh A')).toBeInTheDocument();
    expect(listClients).toHaveBeenCalledTimes(2);
  });

  it('shows the S08b fields in design order and validates the name locally', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Tambah client' }));

    expect(
      dialog.getByText('Client adalah aplikasi yang memanggil PoolRouter.'),
    ).toBeInTheDocument();
    expect(dialog.getByText('Nama unik, misalnya nama aplikasi.')).toBeInTheDocument();
    expect(
      dialog.getByText(
        'Penugasan pool dan endpoint diatur di halaman detail client setelah dibuat.',
      ),
    ).toBeInTheDocument();
    expect(dialog.getByText('Harus diawali http:// atau https://')).toBeInTheDocument();
    const urutan = ['Nama client', 'Jenis kredensial', 'Alamat webhook (opsional)'].map(
      (l) => dialog.getAllByText(l)[0]!,
    );
    urutan.slice(1).forEach((el, i) => {
      expect(sesudah(urutan[i]!, el)).toBe(true);
    });
    // Jenis kredensial kini bisa dipilih; pool tidak lagi ada di dialog (penugasan di detail client).
    expect(dialog.getByRole('button', { name: /Jenis kredensial/ })).toBeEnabled();
    expect(dialog.queryByRole('button', { name: /Downstream pool/ })).toBeNull();
    expect(dialog.getByRole('button', { name: 'Batal' })).toBeInTheDocument();

    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));
    expect(await dialog.findByText('Nama client wajib diisi.')).toBeInTheDocument();
    expect(client.addClient).not.toHaveBeenCalled();
  });

  it('creates the client with server limiter defaults, then creates the oauth credential and shows its secret', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));

    await waitFor(() => expect(client.addClient).toHaveBeenCalledTimes(1));
    expect(client.addClient).toHaveBeenCalledWith({
      nama: 'Aplikasi Baru',
      limiter_penolakan_burst: null,
      limiter_penolakan_isi_ulang_per_detik: null,
    });
    // Jenis kredensial bawaan oauth2; secret tampil sekali sebelum dialog menutup.
    await waitFor(() =>
      expect(client.createCredential).toHaveBeenCalledWith(CLIENT_ID, { jenis: 'oauth2' }),
    );
    const once = within(await screen.findByRole('alertdialog'));
    expect(once.getByDisplayValue(TAMPIL_SEKALI)).toBeInTheDocument();
    expect(once.getByText(`Kredensial baru untuk Aplikasi Baru`)).toBeInTheDocument();
    expect(client.putWebhookConfig).not.toHaveBeenCalled();
    await user.click(once.getByRole('button', { name: 'Sudah saya simpan' }));

    expect(await screen.findByText('Client tersimpan')).toBeInTheDocument();
    await waitFor(() => expect(client.listClients).toHaveBeenCalledTimes(2));
  });

  it('creates the credential with the api_key kind when selected and shows the secret', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await user.click(dialog.getByRole('button', { name: /Jenis kredensial/ }));
    await user.click(await screen.findByRole('option', { name: 'API key' }));
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));

    await waitFor(() =>
      expect(client.createCredential).toHaveBeenCalledWith(CLIENT_ID, { jenis: 'api_key' }),
    );
    const once = within(await screen.findByRole('alertdialog'));
    expect(once.getByDisplayValue(TAMPIL_SEKALI)).toBeInTheDocument();
  });

  it('keeps the client when the credential call fails, says so, and never re-creates it', async () => {
    const createCredential = vi
      .fn()
      .mockRejectedValue(new ApiError(409, { code: 'batas_tercapai' }));
    const client = stubClient({ createCredential });
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));

    expect(
      await screen.findByText(
        'Client tersimpan, tetapi kredensial belum terbuat. Buat lewat halaman kredensial client.',
      ),
    ).toBeInTheDocument();
    expect(screen.queryByDisplayValue(TAMPIL_SEKALI)).toBeNull();
    expect(client.addClient).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(client.listClients).toHaveBeenCalledTimes(2));
  });

  it('refuses a webhook address with no http(s) scheme, then saves it after the client is created', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await paste('Alamat webhook (opsional)', 'baru.example.test/hook', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));
    expect(
      await dialog.findByText('Alamat webhook harus diawali http:// atau https://.'),
    ).toBeInTheDocument();
    expect(client.addClient).not.toHaveBeenCalled();

    await user.clear(dialog.getByLabelText('Alamat webhook (opsional)'));
    await paste('Alamat webhook (opsional)', 'https://baru.example.test/hook', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));
    // Secret tampil dulu; webhook disimpan setelah pengguna menutupnya.
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Sudah saya simpan',
      }),
    );
    await waitFor(() =>
      expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
        webhook_url: 'https://baru.example.test/hook',
        aktif: true,
      }),
    );
    expect(await screen.findByText('Client tersimpan')).toBeInTheDocument();
  });

  it('asks for the MFA code when saving the webhook of a new client needs a fresh step-up, then saves once', async () => {
    const putWebhookConfig = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(403, { status: 403, code: 'mfa_required' }))
      .mockResolvedValue({ aktif: true });
    const verifikasiMfaSesi = vi.fn().mockResolvedValue(undefined);
    const client = stubClient({ putWebhookConfig, verifikasiMfaSesi });
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await paste('Alamat webhook (opsional)', 'https://baru.example.test/hook', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Sudah saya simpan',
      }),
    );

    const mfa = within(
      await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' }),
    );
    await user.type(mfa.getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(mfa.getByRole('button', { name: 'Verifikasi dan lanjutkan' }));

    expect(await screen.findByText('Client tersimpan')).toBeInTheDocument();
    expect(verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '123456' });
    expect(client.addClient).toHaveBeenCalledTimes(1);
    expect(putWebhookConfig).toHaveBeenCalledTimes(2);
  });

  it('closes after the client is created even when the webhook save fails, and says so', async () => {
    const putWebhookConfig = vi
      .fn()
      .mockRejectedValue(new ApiError(422, { code: 'validation_error' }));
    const client = stubClient({ putWebhookConfig });
    asRole('platform_admin', <ClientListScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await paste('Alamat webhook (opsional)', 'https://luar.example.test/hook', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Sudah saya simpan',
      }),
    );

    expect(
      await screen.findByText(
        'Client tersimpan, tetapi webhook belum tersimpan. Atur lewat halaman webhook client.',
      ),
    ).toBeInTheDocument();
    expect(client.addClient).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('keeps the dialog open and explains a server rejection', async () => {
    const addClient = vi.fn().mockRejectedValue(new ApiError(403, { code: 'dilarang' }));
    asRole('platform_admin', <ClientListScreen client={stubClient({ addClient })} />);
    await user.click(await screen.findByRole('button', { name: 'Tambah client' }));
    const dialog = within(await screen.findByRole('dialog'));
    await paste('Nama client', 'Aplikasi Baru', dialog);
    await user.click(dialog.getByRole('button', { name: 'Simpan client' }));

    expect(await dialog.findByText('Akses tidak diizinkan')).toBeInTheDocument();
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });
});

describe('S08 detail client', () => {
  it('asks for a reason only when the limiter changed, and sends it', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);

    expect(
      await screen.findByRole('heading', { level: 1, name: 'Aplikasi Contoh A' }),
    ).toBeVisible();
    expect(screen.queryByLabelText('Alasan perubahan limiter')).toBeNull();

    await clear('Burst limiter penolakan');
    await paste('Burst limiter penolakan', '50');
    expect(screen.getByLabelText('Alasan perubahan limiter')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Simpan' }));
    expect(
      await screen.findByText('Alasan wajib diisi dengan 10 sampai 500 karakter.'),
    ).toBeInTheDocument();
    expect(client.updateClient).not.toHaveBeenCalled();

    await paste('Alasan perubahan limiter', 'Lonjakan musiman sesuai surat BGN.');
    await user.click(screen.getByRole('button', { name: 'Simpan' }));
    await waitFor(() => expect(client.updateClient).toHaveBeenCalledTimes(1));
    expect(client.updateClient).toHaveBeenCalledWith(CLIENT_ID, {
      nama: 'Aplikasi Contoh A',
      limiter_penolakan_burst: 50,
      limiter_penolakan_isi_ulang_per_detik: 1,
      alasan: 'Lonjakan musiman sesuai surat BGN.',
    });
    expect(await screen.findByText('Perubahan client tersimpan.')).toBeInTheDocument();
  });

  describe('rename failures', () => {
    async function rename(client: ApiClient, lng: 'id' | 'en' = 'id') {
      asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />, lng);
      await screen.findByRole('heading', { level: 1, name: 'Aplikasi Contoh A' });
      const label = lng === 'id' ? 'Nama client' : 'Client name';
      await clear(label);
      await paste(label, 'Client Sudah Ada');
      await user.click(screen.getByRole('button', { name: lng === 'id' ? 'Simpan' : 'Save' }));
    }

    it.each([
      ['a JSON pointer', '/nama'],
      ['the bare field name the server sends', 'nama'],
    ])(
      'shows a duplicate client name (422 duplikat, field as %s) on the name field',
      async (_l, field) => {
        const client = stubClient({
          updateClient: vi.fn().mockRejectedValue(
            new ApiError(422, {
              status: 422,
              code: 'validation_error',
              errors: [galatItem(field, 'duplikat')],
            }),
          ),
        });
        await rename(client);
        expect(
          await screen.findByText('Nama client ini sudah dipakai. Pilih nama lain.'),
        ).toBeInTheDocument();
        expect(screen.getByLabelText('Nama client')).toBeInvalid();
        expect(screen.getByLabelText('Nama client')).toHaveValue('Client Sudah Ada');
        // The specific line replaces the generic one; it must never read as a connection problem.
        expect(screen.queryByText(/Isian belum sah/)).not.toBeInTheDocument();
        expect(screen.queryByText(/Periksa koneksi/)).not.toBeInTheDocument();
      },
    );

    it('words the duplicate name in English too', async () => {
      const client = stubClient({
        updateClient: vi.fn().mockRejectedValue(
          new ApiError(422, {
            status: 422,
            code: 'validation_error',
            errors: [{ loc: ['nama'], type: 'duplicate', msg: 'nama: duplicate' }],
          }),
        ),
      });
      await rename(client, 'en');
      expect(
        await screen.findByText('This client name is already in use. Choose another one.'),
      ).toBeInTheDocument();
    });

    it('clears the name error as soon as the name is edited', async () => {
      const client = stubClient({
        updateClient: vi.fn().mockRejectedValue(
          new ApiError(422, {
            status: 422,
            code: 'validation_error',
            errors: [{ loc: ['nama'], type: 'duplicate', msg: 'nama: duplicate' }],
          }),
        ),
      });
      await rename(client);
      await screen.findByText('Nama client ini sudah dipakai. Pilih nama lain.');
      await paste('Nama client', ' 2');
      expect(screen.queryByText('Nama client ini sudah dipakai. Pilih nama lain.')).toBeNull();
      expect(screen.getByLabelText('Nama client')).not.toBeInvalid();
    });

    it('keeps the generic data line for any other 422 on the form', async () => {
      const client = stubClient({
        updateClient: vi.fn().mockRejectedValue(
          new ApiError(422, {
            status: 422,
            code: 'validation_error',
            errors: [
              {
                loc: ['limiter_penolakan_burst'],
                type: 'out_of_range',
                msg: 'limiter_penolakan_burst: out_of_range',
              },
            ],
          }),
        ),
      });
      await rename(client);
      expect(
        await screen.findByText('Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.'),
      ).toBeInTheDocument();
      expect(screen.getByLabelText('Nama client')).not.toBeInvalid();
      expect(screen.queryByText(/sudah dipakai/)).not.toBeInTheDocument();
    });

    it('keeps the generic data line for a nama error that is not a duplicate', async () => {
      const client = stubClient({
        updateClient: vi.fn().mockRejectedValue(
          new ApiError(422, {
            status: 422,
            code: 'validation_error',
            errors: [{ loc: ['nama'], type: 'out_of_range', msg: 'nama: out_of_range' }],
          }),
        ),
      });
      await rename(client);
      expect(
        await screen.findByText('Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.'),
      ).toBeInTheDocument();
      expect(screen.getByLabelText('Nama client')).not.toBeInvalid();
    });

    it('leaves a non-422 failure as the alert it was', async () => {
      const client = stubClient({
        updateClient: vi.fn().mockRejectedValue(new ApiError(500, { code: 'galat_server' })),
      });
      await rename(client);
      expect(await screen.findByRole('alert')).toHaveTextContent(/Permintaan belum berhasil/);
      expect(screen.getByLabelText('Nama client')).not.toBeInvalid();
    });
  });

  it('a bare 422 duplikat code on rename is worded the same way', async () => {
    const client = stubClient({
      updateClient: vi.fn().mockRejectedValue(new ApiError(422, { status: 422, code: 'duplikat' })),
    });
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    await screen.findByRole('heading', { level: 1, name: 'Aplikasi Contoh A' });
    await clear('Nama client');
    await paste('Nama client', 'Client Sudah Ada');
    await user.click(screen.getByRole('button', { name: 'Simpan' }));
    expect(
      await screen.findByText('Nilai ini sudah dipakai. Pilih nilai lain.'),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Periksa koneksi/)).not.toBeInTheDocument();
  });

  it('renames without a reason and leaves the limiter untouched', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    await screen.findByRole('heading', { level: 1, name: 'Aplikasi Contoh A' });

    await clear('Nama client');
    await paste('Nama client', 'Aplikasi Contoh A2');
    await user.click(screen.getByRole('button', { name: 'Simpan' }));

    await waitFor(() => expect(client.updateClient).toHaveBeenCalledTimes(1));
    expect(client.updateClient).toHaveBeenCalledWith(CLIENT_ID, {
      nama: 'Aplikasi Contoh A2',
      limiter_penolakan_burst: 20,
      limiter_penolakan_isi_ulang_per_detik: 1,
    });
  });

  it('shows the K-20 preview, demands a reason, then deactivates and reports the numbers', async () => {
    const client = stubClient();
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan client' }));

    const dialog = within(await screen.findByRole('dialog'));
    expect(await dialog.findByText(/3 request menunggu akan dibatalkan/)).toBeInTheDocument();
    expect(
      dialog.getByText(/1 request yang menunggu percobaan ulang akan ditandai gagal/),
    ).toBeInTheDocument();
    expect(client.pratinjauNonaktifClient).toHaveBeenCalledWith(CLIENT_ID, expect.anything());

    await user.click(dialog.getByRole('button', { name: 'Nonaktifkan client' }));
    expect(client.nonaktifkanClient).not.toHaveBeenCalled();
    expect(
      await dialog.findByText('Alasan wajib diisi dengan 10 sampai 500 karakter.'),
    ).toBeInTheDocument();

    await paste('Alasan', 'Kontrak client berakhir.', dialog);
    await user.click(dialog.getByRole('button', { name: 'Nonaktifkan client' }));
    await waitFor(() =>
      expect(client.nonaktifkanClient).toHaveBeenCalledWith(CLIENT_ID, 'Kontrak client berakhir.'),
    );
    expect(
      await screen.findByText('Client dinonaktifkan. 3 request dibatalkan dan 1 ditandai gagal.'),
    ).toBeInTheDocument();
    await waitFor(() => expect(client.getClient).toHaveBeenCalledTimes(2));
  });

  it('blocks confirmation until the preview loads, and retries a failed preview', async () => {
    const pratinjau = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce(PRATINJAU);
    const client = stubClient({ pratinjauNonaktifClient: pratinjau });
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan client' }));

    const dialog = within(await screen.findByRole('dialog'));
    await dialog.findByText('Data belum bisa dimuat. Periksa koneksi, lalu coba lagi.');
    expect(dialog.getByRole('button', { name: 'Nonaktifkan client' })).toBeDisabled();
    await user.click(dialog.getByRole('button', { name: 'Coba lagi' }));
    expect(await dialog.findByText(/3 request menunggu akan dibatalkan/)).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Nonaktifkan client' })).toBeEnabled();
  });

  it('says so when nothing is waiting', async () => {
    const client = stubClient({
      pratinjauNonaktifClient: vi
        .fn()
        .mockResolvedValue({ ...PRATINJAU, akan_cancelled: 0, akan_failed: 0 }),
    });
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Nonaktifkan client' }));

    expect(
      await within(await screen.findByRole('dialog')).findByText(
        'Tidak ada request yang menunggu.',
      ),
    ).toBeInTheDocument();
  });

  it('activates an inactive client without a K-20 dialog', async () => {
    const client = stubClient({ getClient: vi.fn().mockResolvedValue(CLIENT_B) });
    asRole('platform_admin', <ClientDetailScreen clientId={LAIN_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Aktifkan client' }));

    await waitFor(() => expect(client.aktifkanClient).toHaveBeenCalledWith(LAIN_ID));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(await screen.findByText('Client diaktifkan.')).toBeInTheDocument();
  });

  it('shows client_owner a read-only view with no write control', async () => {
    const client = stubClient();
    asRole('client_owner', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);

    expect(await screen.findByText('20 burst, isi ulang 1 per detik')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Simpan' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Nonaktifkan client' })).toBeNull();
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getByRole('link', { name: 'Kredensial' })).toHaveAttribute(
      'href',
      `/client/${CLIENT_ID}/kredensial`,
    );
  });

  it('names the client in the breadcrumb on the detail, credential and webhook screens', async () => {
    const screens: [string, ReactNode][] = [
      [`/client/${CLIENT_ID}`, <ClientDetailScreen clientId={CLIENT_ID} client={stubClient()} />],
      [
        `/client/${CLIENT_ID}/kredensial`,
        <CredentialsScreen clientId={CLIENT_ID} client={stubClient()} />,
      ],
      [
        `/client/${CLIENT_ID}/webhook`,
        <WebhookScreen clientId={CLIENT_ID} client={stubClient()} />,
      ],
    ];
    for (const [pathname, ui] of screens) {
      const view = asRole('platform_admin', <AppShell pathname={pathname}>{ui}</AppShell>);
      const trail = within(screen.getByRole('navigation', { name: 'Jejak halaman' }));
      expect(await trail.findByText('Aplikasi Contoh A')).toBeInTheDocument();
      expect(trail.queryByText(CLIENT_ID)).toBeNull();
      view.unmount();
    }
  });

  it('links to the other sections as actions, not as tab chips (frames S08, S09)', async () => {
    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={stubClient()} />);
    const nav = within(await screen.findByRole('navigation', { name: 'Bagian client' }));
    expect(nav.getByRole('link', { name: 'Kredensial' })).toHaveAttribute(
      'href',
      `/client/${CLIENT_ID}/kredensial`,
    );
    expect(nav.getByRole('link', { name: 'Webhook dan riwayat' })).toHaveAttribute(
      'href',
      `/client/${CLIENT_ID}/webhook`,
    );
    // The current section and the back chip are gone: the breadcrumb leads back to the list.
    expect(nav.queryByRole('link', { name: 'Detail client' })).toBeNull();
    expect(screen.queryByRole('link', { name: 'Semua client' })).toBeNull();
  });
});

describe('S08b kredensial', () => {
  it('lists credentials with status and offers revoke only for active ones', async () => {
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={stubClient()} />);

    const table = within(await screen.findByRole('table'));
    const aktif = table.getByRole('row', { name: new RegExp(CRED_A) });
    expect(within(aktif).getByText('Aktif')).toBeInTheDocument();
    expect(within(aktif).getByText('OAuth2 client credentials')).toBeInTheDocument();
    expect(within(aktif).getByRole('button', { name: `Cabut kredensial ${CRED_A}` })).toBeVisible();
    const dicabut = table.getByRole('row', { name: new RegExp(CRED_B) });
    expect(within(dicabut).getByText('API key')).toBeInTheDocument();
    expect(within(dicabut).getByText('Dicabut')).toBeInTheDocument();
    expect(within(dicabut).queryByRole('button')).toBeNull();
  });

  it.each([
    [422, 'validation_error'],
    [500, 'service_unavailable'],
  ])(
    'a %s from credential creation is not worded as a connection problem',
    async (status, kode) => {
      const client = stubClient({
        createCredential: vi.fn().mockRejectedValue(new ApiError(status, { status, code: kode })),
      });
      asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />);
      await user.click(await screen.findByRole('button', { name: 'Buat kredensial' }));
      const form = within(await screen.findByRole('dialog'));
      await user.click(form.getByRole('button', { name: 'Buat kredensial' }));
      await waitFor(() => expect(client.createCredential).toHaveBeenCalledTimes(1));
      await within(await screen.findByRole('dialog')).findByRole('alert');
      expect(screen.queryByText(/Periksa koneksi/)).not.toBeInTheDocument();
    },
  );

  it('creates a credential, shows the secret once, and leaves no trace after closing', async () => {
    const client = stubClient();
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Buat kredensial' }));
    const form = within(await screen.findByRole('dialog'));
    await user.click(form.getByRole('button', { name: 'Buat kredensial' }));

    await waitFor(() => expect(client.createCredential).toHaveBeenCalledTimes(1));
    // Umur bawaan 365 hari: tidak ada kedaluwarsa_at yang dikirim, server memakai bawaannya.
    expect(client.createCredential).toHaveBeenCalledWith(CLIENT_ID, { jenis: 'oauth2' });

    const once = await screen.findByRole('alertdialog', {
      name: 'Kredensial baru untuk Aplikasi Contoh A',
    });
    expect(within(once).getByLabelText('Client ID')).toHaveValue(CLIENT_ID);
    expect(within(once).getByLabelText('Client secret')).toHaveValue(TAMPIL_SEKALI);
    // Client ID kredensial baru tampil di atas secret, sesuai frame Penpot S08.
    expect(within(once).getByLabelText('Client ID')).toHaveValue(CLIENT_ID);
    expect(
      within(once)
        .getAllByRole('button')
        .map((b) => b.textContent),
    ).toEqual(['Salin', 'Sudah saya simpan']);
    // Tidak bisa ditutup dengan Esc, hanya lewat tombol.
    await user.keyboard('{Escape}');
    expect(screen.getByRole('alertdialog')).toBeInTheDocument();

    await user.click(within(once).getByRole('button', { name: 'Sudah saya simpan' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(document.body.innerHTML).not.toContain(TAMPIL_SEKALI);
    const holders = Array.from(document.querySelectorAll('input, textarea')).filter(
      (el) => (el as HTMLInputElement).value === TAMPIL_SEKALI,
    );
    expect(holders).toEqual([]);
    expect(screen.queryByText(/Secret disalin/)).toBeNull();
    await waitFor(() => expect(client.listCredentials).toHaveBeenCalledTimes(2));
  });

  it('copies the secret to the clipboard on request', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={stubClient()} />);
    await user.click(await screen.findByRole('button', { name: 'Buat kredensial' }));
    await user.click(
      within(await screen.findByRole('dialog')).getByRole('button', { name: 'Buat kredensial' }),
    );
    const once = within(await screen.findByRole('alertdialog'));
    await user.click(once.getByRole('button', { name: 'Salin' }));

    await waitFor(() => expect(writeText).toHaveBeenCalledWith(TAMPIL_SEKALI));
    expect(await once.findByText('Secret disalin')).toBeInTheDocument();
  });

  it('sends an expiry date for a shorter validity and the chosen kind', async () => {
    const client = stubClient();
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Buat kredensial' }));
    const form = within(await screen.findByRole('dialog'));
    await user.click(form.getByRole('button', { name: /Jenis kredensial/ }));
    await user.click(await screen.findByRole('option', { name: 'API key' }));
    await user.click(form.getByRole('button', { name: /Masa berlaku/ }));
    await user.click(await screen.findByRole('option', { name: '30 hari' }));
    await user.click(form.getByRole('button', { name: 'Buat kredensial' }));

    await waitFor(() => expect(client.createCredential).toHaveBeenCalledTimes(1));
    const body = vi.mocked(client.createCredential).mock.calls[0]![1];
    expect(body.jenis).toBe('api_key');
    const dalamHari = (new Date(body.kedaluwarsa_at!).getTime() - Date.now()) / 86_400_000;
    expect(dalamHari).toBeGreaterThan(29.9);
    expect(dalamHari).toBeLessThan(30.1);
  });

  it('shows the server refusal when the client already has two active credentials', async () => {
    const createCredential = vi
      .fn()
      .mockRejectedValue(new ApiError(409, { code: 'batas_tercapai' }));
    asRole(
      'platform_admin',
      <CredentialsScreen clientId={CLIENT_ID} client={stubClient({ createCredential })} />,
    );
    await user.click(await screen.findByRole('button', { name: 'Buat kredensial' }));
    const form = within(await screen.findByRole('dialog'));
    await user.click(form.getByRole('button', { name: 'Buat kredensial' }));

    expect(await form.findByText(/sudah punya 2 kredensial aktif/)).toBeInTheDocument();
    expect(form.queryByText(/Periksa koneksi/)).toBeNull();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('disables creation at two active credentials and says why', async () => {
    const dua: Credential[] = [
      CREDS[0]!,
      { credential_id: CRED_C, jenis: 'api_key', status: 'aktif', kedaluwarsa_at: null },
    ];
    const client = stubClient({ listCredentials: vi.fn().mockResolvedValue(dua) });
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />);

    expect(await screen.findByText(/sudah punya 2 kredensial aktif/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Buat kredensial' })).toBeDisabled();
    expect(screen.getByText('Tanpa batas')).toBeInTheDocument();
  });

  it('revokes through the K-20 dialog with a reason', async () => {
    const client = stubClient();
    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: `Cabut kredensial ${CRED_A}` }));

    const dialog = within(await screen.findByRole('dialog'));
    expect(await dialog.findByText(/3 request menunggu akan dibatalkan/)).toBeInTheDocument();
    expect(client.pratinjauCabutCredential).toHaveBeenCalledWith(CRED_A, expect.anything());
    expect(dialog.getByText(/Pencabutan tidak bisa dibatalkan/)).toBeInTheDocument();
    await user.click(dialog.getByRole('button', { name: 'Cabut kredensial' }));
    expect(client.cabutCredential).not.toHaveBeenCalled();

    await paste('Alasan', 'Kredensial bocor di log aplikasi.', dialog);
    await user.click(dialog.getByRole('button', { name: 'Cabut kredensial' }));
    await waitFor(() =>
      expect(client.cabutCredential).toHaveBeenCalledWith(
        CRED_A,
        'Kredensial bocor di log aplikasi.',
      ),
    );
    expect(await screen.findByText('Kredensial dicabut.')).toBeInTheDocument();
    await waitFor(() => expect(client.listCredentials).toHaveBeenCalledTimes(2));
  });

  it('sends one revoke request when the confirm button is pressed twice in the same tick', async () => {
    let selesai: (v: unknown) => void = () => undefined;
    const cabutCredential = vi.fn().mockReturnValue(
      new Promise((resolve) => {
        selesai = resolve;
      }),
    );
    asRole(
      'platform_admin',
      <CredentialsScreen clientId={CLIENT_ID} client={stubClient({ cabutCredential })} />,
    );
    await user.click(await screen.findByRole('button', { name: `Cabut kredensial ${CRED_A}` }));
    const dialog = within(await screen.findByRole('dialog'));
    await dialog.findByText(/3 request menunggu/);
    await paste('Alasan', 'Kredensial bocor di log aplikasi.', dialog);
    const tombol = dialog.getByRole('button', { name: 'Cabut kredensial' });
    // Same tick: React has not re-rendered, so only a ref guard can stop the second press.
    await act(async () => {
      tombol.click();
      tombol.click();
    });
    expect(cabutCredential).toHaveBeenCalledTimes(1);
    selesai({});
  });

  it('keeps the revoke dialog open and shows the failure when the server refuses', async () => {
    const cabutCredential = vi
      .fn()
      .mockRejectedValue(new ApiError(422, { code: 'validation_error' }));
    asRole(
      'platform_admin',
      <CredentialsScreen clientId={CLIENT_ID} client={stubClient({ cabutCredential })} />,
    );
    await user.click(await screen.findByRole('button', { name: `Cabut kredensial ${CRED_A}` }));
    const dialog = within(await screen.findByRole('dialog'));
    await dialog.findByText(/3 request menunggu/);
    await paste('Alasan', 'Kredensial bocor di log aplikasi.', dialog);
    await user.click(dialog.getByRole('button', { name: 'Cabut kredensial' }));

    expect(await dialog.findByText('Aksi belum berhasil. Coba lagi.')).toBeInTheDocument();
    expect(dialog.queryByText(/Periksa koneksi/)).toBeNull();
    expect(screen.queryByText('Kredensial dicabut.')).toBeNull();
  });

  it('lets client_owner manage credentials and gives operator a 403', async () => {
    const client = stubClient();
    asRole('client_owner', <CredentialsScreen clientId={CLIENT_ID} client={client} />);
    expect(await screen.findByRole('button', { name: 'Buat kredensial' })).toBeEnabled();
    cleanup();

    const lain = stubClient();
    asRole('operator', <CredentialsScreen clientId={CLIENT_ID} client={lain} />);
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Akses tidak diizinkan');
    expect(lain.listCredentials).not.toHaveBeenCalled();
  });

  it('shows the 403 problem when a client_owner opens another client', async () => {
    const getClient = vi.fn().mockRejectedValue(new ApiError(403, { code: 'dilarang' }));
    asRole(
      'client_owner',
      <CredentialsScreen clientId={LAIN_ID} client={stubClient({ getClient })} />,
    );
    expect(await screen.findByText('Akses tidak diizinkan')).toBeInTheDocument();
    expect(screen.queryByRole('table')).toBeNull();
  });
});

const LOG: WebhookLog[] = [
  {
    request_id: '00000000-0000-4000-8000-0000000000e1',
    sent_at: new Date(Date.now() - 3_600_000).toISOString(),
    hasil: 'terkirim',
    http_status: 200,
    secret_versi: 2,
  },
  {
    request_id: '00000000-0000-4000-8000-0000000000e2',
    sent_at: new Date(Date.now() - 7_200_000).toISOString(),
    hasil: 'gagal_http',
    http_status: 503,
    error_class: 'provider_sementara',
    secret_versi: 2,
  },
  {
    request_id: '00000000-0000-4000-8000-0000000000e3',
    sent_at: new Date(Date.now() - 400 * 3_600_000).toISOString(),
    hasil: 'gagal_jaringan',
    error_class: 'timeout',
    secret_versi: 1,
  },
];

describe('S09 webhook', () => {
  it('treats a never-configured webhook (404) as an empty state, not an error', async () => {
    const getWebhookConfig = vi.fn().mockRejectedValue(new ApiError(404, { code: 'not_found' }));
    asRole(
      'platform_admin',
      <WebhookScreen clientId={CLIENT_ID} client={stubClient({ getWebhookConfig })} />,
    );

    expect(await screen.findByText(/Webhook belum diatur untuk client ini/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Coba lagi' })).toBeNull();
    expect(screen.getByLabelText('Alamat webhook')).toHaveValue('');
    const secret = within(
      screen.getByRole('heading', { name: 'Secret tanda tangan' }).parentElement!,
    );
    expect(
      secret.getByText(/^Belum ada secret\. Dibuat oleh sistem dan hanya tampil sekali/),
    ).toBeInTheDocument();
    expect(secret.getByRole('button', { name: 'Buat secret' })).toBeInTheDocument();
  });

  it('surfaces any other failure of the config read with a retry', async () => {
    const getWebhookConfig = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(500, { code: 'galat_server' }))
      .mockResolvedValueOnce({ aktif: true, webhook_url: 'https://client.example.test/hook' });
    asRole(
      'platform_admin',
      <WebhookScreen clientId={CLIENT_ID} client={stubClient({ getWebhookConfig })} />,
    );

    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByLabelText('Alamat webhook')).toHaveValue(
      'https://client.example.test/hook',
    );
  });

  it('rejects an address with no http(s) scheme locally and saves a valid one', async () => {
    const client = stubClient();
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    const alamat = await screen.findByLabelText('Alamat webhook');
    expect(alamat).toHaveValue('https://client.example.test/hook');

    await user.clear(alamat);
    await user.click(alamat);
    await user.paste('client.example.test/hook');
    await user.click(screen.getByRole('button', { name: 'Simpan' }));
    expect(
      await screen.findByText('Alamat webhook harus diawali http:// atau https://.'),
    ).toBeInTheDocument();
    expect(client.putWebhookConfig).not.toHaveBeenCalled();

    // http is accepted (owner decision 2026-11-24).
    await user.clear(alamat);
    await user.click(alamat);
    await user.paste('http://baru.example.test/hook');
    await user.click(screen.getByRole('button', { name: 'Simpan' }));
    await waitFor(() =>
      expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
        webhook_url: 'http://baru.example.test/hook',
        aktif: true,
      }),
    );
  });

  describe('enable switch inside the config form', () => {
    const config = (aktif: boolean) => ({
      aktif,
      webhook_url: 'https://client.example.test/hook',
      secret_versi: 2,
    });

    it.each([
      ['on', true],
      ['off', false],
    ])('shows the stored state (%s) and saves it untouched', async (_label, aktif) => {
      const client = stubClient({ getWebhookConfig: vi.fn().mockResolvedValue(config(aktif)) });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      const saklar = await screen.findByRole('switch', { name: 'Kirim webhook ke alamat ini' });
      if (aktif) expect(saklar).toBeChecked();
      else expect(saklar).not.toBeChecked();
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      await waitFor(() =>
        expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
          webhook_url: 'https://client.example.test/hook',
          aktif,
        }),
      );
    });

    it.each([
      ['on to off', true, false],
      ['off to on', false, true],
    ])('saves a flip (%s) only through Simpan, never on the toggle', async (_l, awal, akhir) => {
      const client = stubClient({ getWebhookConfig: vi.fn().mockResolvedValue(config(awal)) });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      const saklar = await screen.findByRole('switch', { name: 'Kirim webhook ke alamat ini' });
      // An unsaved address must not ride along with an instant toggle.
      const alamat = screen.getByLabelText('Alamat webhook');
      await user.clear(alamat);
      await user.click(alamat);
      await user.paste('https://belum-disimpan.example.test/hook');
      await user.click(saklar);
      expect(client.putWebhookConfig).not.toHaveBeenCalled();
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      await waitFor(() =>
        expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
          webhook_url: 'https://belum-disimpan.example.test/hook',
          aktif: akhir,
        }),
      );
      expect(client.putWebhookConfig).toHaveBeenCalledTimes(1);
    });

    it('defaults to on when the webhook was never configured, and sends that', async () => {
      const getWebhookConfig = vi.fn().mockRejectedValue(new ApiError(404, { code: 'not_found' }));
      const client = stubClient({ getWebhookConfig });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      expect(await screen.findByRole('switch', { name: /Kirim webhook/ })).toBeChecked();
      await user.click(screen.getByLabelText('Alamat webhook'));
      await user.paste('https://baru.example.test/hook');
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      await waitFor(() =>
        expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
          webhook_url: 'https://baru.example.test/hook',
          aktif: true,
        }),
      );
    });

    it('Batal restores the switch together with the address', async () => {
      const client = stubClient({ getWebhookConfig: vi.fn().mockResolvedValue(config(true)) });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      const saklar = await screen.findByRole('switch', { name: /Kirim webhook/ });
      const alamat = screen.getByLabelText('Alamat webhook');
      await user.clear(alamat);
      await user.click(alamat);
      await user.paste('https://sementara.example.test/x');
      await user.click(saklar);
      expect(saklar).not.toBeChecked();
      expect(alamat).toHaveValue('https://sementara.example.test/x');
      await user.click(screen.getByRole('button', { name: 'Batal' }));
      expect(saklar).toBeChecked();
      expect(alamat).toHaveValue('https://client.example.test/hook');
      expect(client.putWebhookConfig).not.toHaveBeenCalled();
    });

    it('disables the switch while the save is in flight, so a flip cannot be lost on remount', async () => {
      let selesai: () => void = () => {};
      const putWebhookConfig = vi.fn(
        () => new Promise<WebhookConfig>((resolve) => (selesai = () => resolve(config(true)))),
      );
      const client = stubClient({
        putWebhookConfig,
        getWebhookConfig: vi.fn().mockResolvedValue(config(true)),
      });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      const saklar = await screen.findByRole('switch', { name: /Kirim webhook/ });
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      await waitFor(() => expect(saklar).toBeDisabled());
      selesai();
      await waitFor(() => expect(saklar).toBeEnabled());
    });

    it('states only what a disabled webhook provably does (no overclaim about queued rows)', async () => {
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={stubClient()} />);
      const saklar = await screen.findByRole('switch', { name: /Kirim webhook/ });
      expect(saklar).toHaveAccessibleDescription(/tidak dikirim dan tidak akan dikirim belakangan/);
    });

    it('keeps the address rejection on the address field when a save with the switch on fails', async () => {
      const putWebhookConfig = vi
        .fn()
        .mockRejectedValue(new ApiError(422, { code: 'webhook_domain_not_allowed' }));
      const client = stubClient({
        putWebhookConfig,
        getWebhookConfig: vi.fn().mockResolvedValue(config(true)),
      });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      await screen.findByRole('switch', { name: /Kirim webhook/ });
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      expect(await screen.findByText(/Alamat ditolak/)).toBeInTheDocument();
      expect(screen.getByLabelText('Alamat webhook')).toBeInvalid();
    });

    it('saves with the switch off even when the address domain is not allowlisted (the server accepts it)', async () => {
      // The default stub answers 200, which is what the server now does for aktif:false.
      const client = stubClient({ getWebhookConfig: vi.fn().mockResolvedValue(config(true)) });
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
      await user.click(await screen.findByRole('switch', { name: /Kirim webhook/ }));
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      await waitFor(() =>
        expect(client.putWebhookConfig).toHaveBeenCalledWith(CLIENT_ID, {
          webhook_url: 'https://client.example.test/hook',
          aktif: false,
        }),
      );
      expect(await screen.findByText('Webhook tersimpan')).toBeInTheDocument();
      expect(screen.queryByText(/Alamat ditolak/)).not.toBeInTheDocument();
      expect(screen.getByLabelText('Alamat webhook')).not.toBeInvalid();
    });

    it('does not call a userinfo rejection an allowlist problem', async () => {
      // validasi_gagal with field webhook_url: the address carries user:password@ (admin/webhook.rs).
      const putWebhookConfig = vi.fn().mockRejectedValue(
        new ApiError(422, {
          code: 'validation_error',
          errors: [
            {
              loc: ['webhook_url'],
              type: 'string_pattern_mismatch',
              msg: 'webhook_url: string_pattern_mismatch',
            },
          ],
        }),
      );
      asRole(
        'platform_admin',
        <WebhookScreen clientId={CLIENT_ID} client={stubClient({ putWebhookConfig })} />,
      );
      await screen.findByLabelText('Alamat webhook');
      await user.click(screen.getByRole('button', { name: 'Simpan' }));
      expect(await screen.findByText(/nama pengguna atau kata sandi/)).toBeInTheDocument();
      expect(screen.queryByText(/Alamat ditolak/)).not.toBeInTheDocument();
      expect(screen.getByLabelText('Alamat webhook')).toBeInvalid();
    });

    it('is labelled in English too', async () => {
      asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={stubClient()} />, 'en');
      expect(
        await screen.findByRole('switch', { name: 'Send webhooks to this address' }),
      ).toBeInTheDocument();
    });
  });

  it('puts the secret card between the address and Simpan/Batal, and Batal restores the saved address', async () => {
    const client = stubClient();
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    const alamat = await screen.findByLabelText('Alamat webhook');
    const kartu = screen.getByRole('heading', { name: 'Secret tanda tangan' });
    const simpan = screen.getByRole('button', { name: 'Simpan' });
    const batal = screen.getByRole('button', { name: 'Batal' });
    expect(sesudah(alamat, kartu)).toBe(true);
    expect(sesudah(kartu, simpan)).toBe(true);
    expect(sesudah(simpan, batal)).toBe(true);
    expect(within(kartu.parentElement!).getByText(/Versi aktif: 2\./)).toBeInTheDocument();

    await user.clear(alamat);
    await user.click(alamat);
    await user.paste('https://sementara.example.test/x');
    await user.click(batal);
    expect(alamat).toHaveValue('https://client.example.test/hook');
    expect(client.putWebhookConfig).not.toHaveBeenCalled();
  });

  it.each(['webhook_domain_not_allowed', 'webhook_not_https'])(
    'explains an address rejection (422 %s) on the address field',
    async (kode) => {
      const putWebhookConfig = vi.fn().mockRejectedValue(new ApiError(422, { code: kode }));
      asRole(
        'platform_admin',
        <WebhookScreen clientId={CLIENT_ID} client={stubClient({ putWebhookConfig })} />,
      );
      await screen.findByLabelText('Alamat webhook');
      await user.click(screen.getByRole('button', { name: 'Simpan' }));

      expect(
        await screen.findByText(
          'Alamat ditolak. Gunakan http atau https dan domain yang ada di allowlist.',
        ),
      ).toBeInTheDocument();
      expect(screen.getByLabelText('Alamat webhook')).toBeInvalid();
    },
  );

  it('rotates the secret only after confirmation and shows the new one once', async () => {
    const client = stubClient();
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    expect(await screen.findByText(/Versi aktif: 2\./)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Rotasi secret' }));

    const konfirmasi = within(
      await screen.findByRole('dialog', { name: 'Rotasi secret webhook?' }),
    );
    expect(client.rotateWebhookSecret).not.toHaveBeenCalled();
    expect(
      konfirmasi.getByText('Secret baru tampil satu kali setelah Anda memilih rotasi.'),
    ).toBeInTheDocument();
    await user.click(konfirmasi.getByRole('button', { name: 'Rotasi secret' }));

    await waitFor(() => expect(client.rotateWebhookSecret).toHaveBeenCalledWith(CLIENT_ID));
    const once = await screen.findByRole('alertdialog', {
      name: 'Secret webhook baru untuk Aplikasi Contoh A',
    });
    expect(within(once).getByLabelText('Secret tanda tangan')).toHaveValue(TAMPIL_SEKALI);
    await user.click(within(once).getByRole('button', { name: 'Sudah saya simpan' }));

    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(document.body.innerHTML).not.toContain(TAMPIL_SEKALI);
    expect(
      Array.from(document.querySelectorAll('input')).filter((el) => el.value === TAMPIL_SEKALI),
    ).toEqual([]);
    await waitFor(() => expect(client.getWebhookConfig).toHaveBeenCalledTimes(2));
  });

  it('cancelling the rotation confirmation changes nothing', async () => {
    const client = stubClient();
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Rotasi secret' }));
    await user.click(
      within(await screen.findByRole('dialog')).getByRole('button', { name: 'Batal' }),
    );

    expect(screen.queryByRole('dialog')).toBeNull();
    expect(client.rotateWebhookSecret).not.toHaveBeenCalled();
  });

  it('creates the first secret directly, without the rotation warning', async () => {
    const getWebhookConfig = vi.fn().mockResolvedValue({
      aktif: true,
      webhook_url: 'https://client.example.test/hook',
      secret_versi: null,
    });
    const client = stubClient({ getWebhookConfig });
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Buat secret' }));

    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
    expect(client.rotateWebhookSecret).toHaveBeenCalledTimes(1);
  });

  it('shows a failed secret creation inline without opening the one-time dialog', async () => {
    const getWebhookConfig = vi.fn().mockResolvedValue({ aktif: true, secret_versi: null });
    const rotateWebhookSecret = vi.fn().mockRejectedValue(new TypeError('network'));
    asRole(
      'platform_admin',
      <WebhookScreen
        clientId={CLIENT_ID}
        client={stubClient({ getWebhookConfig, rotateWebhookSecret })}
      />,
    );
    await user.click(await screen.findByRole('button', { name: 'Buat secret' }));

    expect(
      await screen.findByText('Data belum bisa dimuat. Periksa koneksi, lalu coba lagi.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).toBeNull();
  });

  it('labels every sender-recorded failure class, so an allowlist rejection is not "temporary fault"', async () => {
    const kelas = [
      ['domain_tidak_diizinkan', 'ditolak_allowlist', 'Domain tidak ada di allowlist'],
      ['ip_terlarang', 'ditolak_allowlist', 'Alamat IP tujuan dilarang'],
      ['redirect_ditolak', 'ditolak_allowlist', 'Pengalihan (redirect) ditolak'],
      ['http_bukan_2xx', 'gagal_http', 'Tujuan membalas selain 2xx'],
      ['gagal_jaringan', 'gagal_jaringan', 'Gagal di jaringan'],
      ['klaim_kedaluwarsa', 'gagal_internal', 'Klaim pengiriman kedaluwarsa'],
      ['gagal_internal', 'gagal_internal', 'Gagal di sisi PoolRouter'],
      ['dekripsi_gagal', 'gagal_internal', 'Secret webhook gagal didekripsi'],
    ] as const;
    const log = kelas.map(([error_class, hasil], i) => ({
      request_id: `00000000-0000-4000-8000-00000000f${String(i).padStart(3, '0')}`,
      sent_at: new Date(Date.now() - (i + 1) * 3_600_000).toISOString(),
      hasil,
      error_class,
      secret_versi: 2,
    }));
    asRole(
      'platform_admin',
      <WebhookScreen
        clientId={CLIENT_ID}
        client={stubClient({ listWebhookLog: vi.fn().mockResolvedValue(log) })}
      />,
    );
    const table = within(await screen.findByRole('table'));
    for (const [, , label] of kelas) expect(table.getByText(label)).toBeInTheDocument();
    expect(table.queryByText('Gangguan sementara di tujuan')).toBeNull();
  });

  /**
   * The note on a failure row must follow the sender's retry policy (`core/src/webhook/retry.rs`,
   * `klasifikasi`): HTTP 408, 429 and 5xx are retried; any other status is final; with no status,
   * only `gagal_jaringan` and `klaim_kedaluwarsa` are retried; everything else is final. A row that
   * carries neither a status nor a class cannot tell, so it shows no note rather than a wrong one.
   * The log row has no attempt count, so "retries exhausted" is never claimed.
   */
  describe('retry note follows the sender policy', () => {
    type Kelas = NonNullable<WebhookLog['error_class']>;
    const DIULANG = 'Dapat diulang';
    const FINAL = 'Tidak dikirim ulang';
    // Every value of KelasErrorWebhook (14), with no HTTP status on the row.
    const TANPA_STATUS: Array<[Kelas, typeof DIULANG | typeof FINAL]> = [
      ['timeout', FINAL],
      ['koneksi', FINAL],
      ['rate_limit_provider', FINAL],
      ['respons_tidak_valid', FINAL],
      ['tls', FINAL],
      ['provider_sementara', FINAL],
      ['domain_tidak_diizinkan', FINAL],
      ['ip_terlarang', FINAL],
      ['redirect_ditolak', FINAL],
      ['http_bukan_2xx', FINAL],
      ['gagal_jaringan', DIULANG],
      ['klaim_kedaluwarsa', DIULANG],
      ['gagal_internal', FINAL],
      ['dekripsi_gagal', FINAL],
    ];
    // The HTTP status decides first, whatever the class says.
    const DENGAN_STATUS: Array<[number, Kelas, typeof DIULANG | typeof FINAL]> = [
      [408, 'http_bukan_2xx', DIULANG],
      [429, 'http_bukan_2xx', DIULANG],
      [500, 'http_bukan_2xx', DIULANG],
      [503, 'provider_sementara', DIULANG],
      [599, 'http_bukan_2xx', DIULANG],
      [301, 'http_bukan_2xx', FINAL],
      [400, 'http_bukan_2xx', FINAL],
      [404, 'http_bukan_2xx', FINAL],
      [410, 'http_bukan_2xx', FINAL],
    ];

    const baris = (i: number, overrides: Partial<WebhookLog>): WebhookLog => ({
      request_id: `00000000-0000-4000-8000-0000000a${String(i).padStart(4, '0')}`,
      sent_at: new Date(Date.now() - (i + 1) * 60_000).toISOString(),
      hasil: 'gagal_http',
      secret_versi: 2,
      ...overrides,
    });

    async function renderLog(log: WebhookLog[]) {
      asRole(
        'platform_admin',
        <WebhookScreen
          clientId={CLIENT_ID}
          client={stubClient({ listWebhookLog: vi.fn().mockResolvedValue(log) })}
        />,
      );
      return within(await screen.findByRole('table'));
    }

    it('covers all 14 failure classes', () => {
      expect(TANPA_STATUS).toHaveLength(14);
      expect(new Set(TANPA_STATUS.map(([k]) => k)).size).toBe(14);
    });

    it('notes each class without an HTTP status as the sender policy says', async () => {
      const log = TANPA_STATUS.map(([error_class], i) => baris(i, { error_class }));
      const table = await renderLog(log);
      TANPA_STATUS.forEach(([kelas, catatan], i) => {
        const row = table.getByRole('row', { name: new RegExp(log[i]!.request_id) });
        const lain = catatan === DIULANG ? FINAL : DIULANG;
        expect(within(row).getByText(catatan), `${kelas}: ${catatan}`).toBeInTheDocument();
        expect(within(row).queryByText(lain), `${kelas}: bukan ${lain}`).toBeNull();
      });
    });

    it('lets the HTTP status decide before the class', async () => {
      const log = DENGAN_STATUS.map(([http_status, error_class], i) =>
        baris(i, { http_status, error_class }),
      );
      const table = await renderLog(log);
      DENGAN_STATUS.forEach(([kode, , catatan], i) => {
        const row = table.getByRole('row', { name: new RegExp(log[i]!.request_id) });
        const lain = catatan === DIULANG ? FINAL : DIULANG;
        expect(within(row).getByText(catatan), `HTTP ${kode}: ${catatan}`).toBeInTheDocument();
        expect(within(row).queryByText(lain), `HTTP ${kode}: bukan ${lain}`).toBeNull();
      });
    });

    it('shows no note when the row carries neither a status nor a class', async () => {
      const log = [baris(0, { hasil: 'gagal_internal' })];
      const table = await renderLog(log);
      const row = table.getByRole('row', { name: new RegExp(log[0]!.request_id) });
      expect(within(row).queryByText(DIULANG)).toBeNull();
      expect(within(row).queryByText(FINAL)).toBeNull();
    });

    it('never claims that retries are exhausted, because the row has no attempt count', async () => {
      const log = TANPA_STATUS.map(([error_class], i) => baris(i, { error_class }));
      const table = await renderLog(log);
      expect(table.queryByText(/percobaan\s+(sudah\s+)?habis|retries? exhausted/i)).toBeNull();
    });
  });

  it('lets client_owner use the screen and gives auditor a 403 without any call', async () => {
    const client = stubClient();
    asRole('client_owner', <WebhookScreen clientId={CLIENT_ID} client={client} />);
    expect(await screen.findByLabelText('Alamat webhook')).toBeInTheDocument();
    cleanup();

    const lain = stubClient();
    asRole('auditor', <WebhookScreen clientId={CLIENT_ID} client={lain} />);
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('Akses tidak diizinkan');
    expect(lain.getWebhookConfig).not.toHaveBeenCalled();
    expect(lain.listWebhookLog).not.toHaveBeenCalled();
  });
});

describe('S09a kegagalan pengiriman', () => {
  it('lists failures in the design columns with a shortened queue_id and the not-resent note', async () => {
    const client = stubClient({ listWebhookLog: vi.fn().mockResolvedValue(LOG) });
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);

    const table = within(await screen.findByRole('table'));
    const kolom = table.getAllByRole('columnheader').map((h) => h.textContent);
    // Status request tidak ada di WebhookLog, jadi kolomnya tidak ada (bukan tanda hubung).
    expect(kolom).toEqual(['Waktu', 'queue_id', 'Alasan gagal', 'Catatan']);
    const gagal = table.getByRole('row', { name: /0000000000e2/ });
    expect(within(gagal).getByText('0000…00e2', { exact: false })).toBeInTheDocument();
    expect(within(gagal).getByText('HTTP 503')).toBeInTheDocument();
    expect(within(gagal).getByText('Gangguan sementara di tujuan')).toBeInTheDocument();
    // HTTP 503 is retried by the sender (408, 429 and 5xx), so the note must not claim otherwise.
    expect(within(gagal).getByText('Dapat diulang')).toBeInTheDocument();
    expect(within(gagal).queryByText('Tidak dikirim ulang')).toBeNull();
    expect(table.getByRole('row', { name: /0000000000e3/ })).toHaveTextContent('Waktu habis');
    expect(client.listWebhookLog).toHaveBeenLastCalledWith(
      CLIENT_ID,
      { hasil: 'gagal' },
      expect.anything(),
    );
  });

  it('counts only failures from the last 24 hours in the warning, under the failures heading', async () => {
    const client = stubClient({ listWebhookLog: vi.fn().mockResolvedValue(LOG) });
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);

    expect(await screen.findByRole('heading', { name: 'Kegagalan pengiriman' })).toBeVisible();
    const peringatan = await screen.findByText(/webhook gagal dalam 24 jam terakhir/);
    expect(peringatan).toHaveTextContent('1 webhook gagal dalam 24 jam terakhir');
  });

  it('shows the no-failures line and offers no result filter', async () => {
    const listWebhookLog = vi.fn().mockResolvedValue([]);
    asRole(
      'platform_admin',
      <WebhookScreen clientId={CLIENT_ID} client={stubClient({ listWebhookLog })} />,
    );
    expect(
      await screen.findByText('Tidak ada kegagalan dalam 24 jam terakhir.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Hasil pengiriman/ })).toBeNull();
    expect(screen.queryByRole('table')).toBeNull();
  });

  it('retries a failed log read without touching the config card', async () => {
    const listWebhookLog = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce(LOG);
    const client = stubClient({ listWebhookLog });
    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />);

    expect(await screen.findByLabelText('Alamat webhook')).toBeInTheDocument();
    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByRole('table')).toBeInTheDocument();
    expect(client.getWebhookConfig).toHaveBeenCalledTimes(1);
  });
});

describe('English catalog', () => {
  it('renders every K5 screen and dialog without a missing key', async () => {
    const client = stubClient({ listWebhookLog: vi.fn().mockResolvedValue(LOG) });
    asRole('platform_admin', <ClientListScreen client={client} />, 'en');
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Clients and credentials' }),
    ).toBeVisible();
    const kepala = within(screen.getByRole('table')).getAllByRole('columnheader');
    expect(kepala.map((kolom) => kolom.textContent?.trim())).toEqual([
      'Client',
      'Client ID',
      'Status',
      'Actions',
    ]);
    expect(
      screen.getByRole('link', { name: 'Create credential for client Aplikasi Contoh A' }),
    ).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Add client' }));
    const tambah = within(await screen.findByRole('dialog', { name: 'Add client' }));
    expect(tambah.getByText('Must start with http:// or https://')).toBeInTheDocument();
    cleanup();

    asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />, 'en');
    expect(await screen.findByRole('heading', { name: 'Client settings' })).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Deactivate client' }));
    const k20 = within(await screen.findByRole('dialog'));
    expect(await k20.findByText(/3 waiting requests will be cancelled/)).toBeInTheDocument();
    cleanup();

    asRole('platform_admin', <CredentialsScreen clientId={CLIENT_ID} client={client} />, 'en');
    expect(
      await screen.findByRole('heading', { level: 1, name: /Credentials · Aplikasi Contoh A/ }),
    ).toBeVisible();
    expect(screen.getByText('Revoked')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Create credential' }));
    await user.click(
      within(await screen.findByRole('dialog')).getByRole('button', { name: 'Create credential' }),
    );
    expect(await screen.findByRole('alertdialog')).toHaveTextContent('shown only once');
    cleanup();

    asRole('platform_admin', <WebhookScreen clientId={CLIENT_ID} client={client} />, 'en');
    expect(await screen.findByText(/Active version: 2\./)).toBeInTheDocument();
    expect(await screen.findByText('HTTP 503')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Delivery failures' })).toBeVisible();
    expect(screen.getByText('Temporary destination fault')).toBeInTheDocument();
  });
});
