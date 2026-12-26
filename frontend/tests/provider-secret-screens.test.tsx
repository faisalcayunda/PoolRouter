import { describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import {
  ApiError,
  createApiClient,
  SESI_BERAKHIR_EVENT,
  type ApiClient,
  type Endpoint,
  type Provider,
  type ProviderConfig,
  type SecretRingkas,
} from '../src/api/client';
import { AppShell } from '../src/app/AppShell';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import { ProviderFormScreen } from '../src/features/provider/ProviderFormScreen';
import { ProviderListScreen } from '../src/features/provider/ProviderListScreen';
import { SecretScreen } from '../src/features/secret/SecretScreen';
import { renderWithI18n } from './render';

/** S02, S03–S04, S05, S05b (ARC-101). Data sintetis; nilai secret berisi teks contoh. */
const user = userEvent.setup({ delay: null });

const PROVIDER = {
  provider_id: '00000000-0000-4000-8000-0000000000a1',
  provider_config_version: 3,
  aktif: true,
  nama: 'provider-contoh-a',
  base_url: 'https://provider.example.test/api',
  metode: 'POST',
  tls_trust: 'system',
  log_mode: 'metadata_only',
  config_schema_version: 2,
  body_template: '{"NIK":"{{input.NIK}}"}',
  parameters: [{ nama: 'TRESHOLD', nilai: '90' }],
  respons_skema: { status: 'string' },
  data_balikan: { versi: 2, elemen: ['NAMA_LGKP'] },
} as unknown as Provider;

const SECRETS: SecretRingkas[] = [
  { nama: 'USER_ID', tersamar: true, dipakai_oleh_provider_count: 1 },
  { nama: 'KUNCI_UJI', tersamar: true, dipakai_oleh_provider_count: 0 },
];

const NILAI = 'nilai-uji-xq-9f3';

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listProviders: vi.fn().mockResolvedValue([]),
    getProvider: vi.fn().mockResolvedValue(PROVIDER),
    listEndpoints: vi.fn().mockResolvedValue([]),
    createProvider: vi.fn(),
    updateProvider: vi.fn(),
    listSecrets: vi.fn().mockResolvedValue(SECRETS),
    putSecret: vi.fn().mockResolvedValue(undefined),
    deleteSecret: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

function asRole(role: AdminRole | null, ui: ReactNode) {
  return renderWithI18n(<RoleProvider current={role}>{ui}</RoleProvider>);
}

async function openTab(name: string) {
  await user.click(screen.getByRole('tab', { name }));
}

async function paste(label: string, text: string) {
  const field = screen.getByLabelText(label);
  await user.click(field);
  await user.paste(text);
}

/**
 * AC-14: nilai secret tidak boleh tertinggal di layar. Dua pemeriksaan terpisah: `innerHTML` (input
 * terkontrol ikut menyinkronkan atribut `value`, jadi nilainya tampak di sana selagi terisi) dan
 * `value` tiap input dan textarea (menangkap input tak terkontrol atau nilai yang atributnya tidak
 * tersinkron).
 */
function expectNoSecretInMarkup(nilai: string) {
  expect(document.body.innerHTML).not.toContain(nilai);
}

function secretHeldByField(nilai: string) {
  return [
    ...document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>('input, textarea'),
  ].some((field) => field.value.includes(nilai));
}

function expectNoSecretHeld(nilai: string) {
  expectNoSecretInMarkup(nilai);
  expect(secretHeldByField(nilai)).toBe(false);
}

/** Klien asli di atas fetch palsu yang selalu 401, supaya event sesi berakhir ikut diuji. */
function client401() {
  const fetch = vi.fn(
    async () =>
      new Response(JSON.stringify({ status: 401, code: 'unauthenticated' }), {
        status: 401,
        headers: { 'Content-Type': 'application/problem+json' },
      }),
  );
  return createApiClient({ origin: 'http://localhost', fetch });
}

const SESI_BERAKHIR_COPY = 'Sesi Anda telah berakhir. Masuk lagi untuk melanjutkan.';

describe('S16 sesi berakhir (401) pada layar provider dan secret', () => {
  async function expectSessionEnded(heard: ReturnType<typeof vi.fn>) {
    expect(await screen.findByText(SESI_BERAKHIR_COPY)).toBeInTheDocument();
    // Pesan jaringan menyesatkan: sesi habis bukan koneksi putus.
    expect(screen.queryByText(/periksa koneksi/i)).toBeNull();
    expect(heard).toHaveBeenCalled();
  }

  function listen() {
    const heard = vi.fn();
    window.addEventListener(SESI_BERAKHIR_EVENT, heard);
    return { heard, stop: () => window.removeEventListener(SESI_BERAKHIR_EVENT, heard) };
  }

  it('S02 daftar provider: announces the end of the session and says so', async () => {
    const { heard, stop } = listen();
    asRole('platform_admin', <ProviderListScreen client={client401()} />);
    await expectSessionEnded(heard);
    stop();
  });

  it('S03 detail provider: announces the end of the session and says so', async () => {
    const { heard, stop } = listen();
    asRole(
      'platform_admin',
      <ProviderFormScreen client={client401()} providerId={PROVIDER.provider_id} />,
    );
    await expectSessionEnded(heard);
    stop();
  });

  it('S05 secret: announces the end of the session and says so', async () => {
    const { heard, stop } = listen();
    asRole('platform_admin', <SecretScreen client={client401()} />);
    await expectSessionEnded(heard);
    stop();
  });

  it('S05 secret: a 401 on save keeps the dialog open with the session copy', async () => {
    const putSecret = vi.fn().mockRejectedValue(new ApiError(401, { code: 'unauthenticated' }));
    asRole('platform_admin', <SecretScreen client={stubClient({ putSecret })} />);

    await user.click(await screen.findByRole('button', { name: 'Tambah secret' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nama'));
    await user.paste('TOKEN_UJI');
    await user.click(within(dialog).getByLabelText('Nilai'));
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan secret' }));

    expect(await within(dialog).findByText(SESI_BERAKHIR_COPY)).toBeInTheDocument();
    // Dialog tetap terbuka, jadi nilai masih ada, tetapi hanya di input password dan bukan di teks.
    expect(within(dialog).getByLabelText('Nilai')).toHaveAttribute('type', 'password');
    expect(within(dialog).queryByText(NILAI)).toBeNull();
  });
});

describe('S02 daftar provider', () => {
  it('shows the empty state with both actions', async () => {
    asRole('platform_admin', <ProviderListScreen client={stubClient()} />);

    expect(await screen.findByRole('heading', { name: 'Belum ada provider' })).toBeVisible();
    // S02: "Tambah provider" ada di kepala halaman dan di kartu kosong.
    const tambah = screen.getAllByRole('link', { name: 'Tambah provider' });
    expect(tambah).toHaveLength(2);
    for (const link of tambah) expect(link).toHaveAttribute('href', '/provider/baru');
    expect(
      screen.getByText(
        'Tambahkan provider untuk mulai menerima request dari aplikasi client. Siapkan dulu secret (USER_ID, PASSWORD, IP_USER) di menu Secret.',
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Buka menu Secret' })).toHaveAttribute(
      'href',
      '/secret',
    );
  });

  it('lists providers with their version and an edit link per row', async () => {
    const client = stubClient({ listProviders: vi.fn().mockResolvedValue([PROVIDER]) });
    asRole('platform_admin', <ProviderListScreen client={client} />);

    const table = within(await screen.findByRole('table'));
    expect(table.getByText('provider-contoh-a')).toBeInTheDocument();
    expect(table.getByText('3')).toBeInTheDocument();
    expect(table.getByText('Aktif')).toBeInTheDocument();
    expect(table.getByRole('link', { name: 'Ubah provider provider-contoh-a' })).toHaveAttribute(
      'href',
      `/provider/${PROVIDER.provider_id}`,
    );
  });

  it('shows an error with a retry that loads again', async () => {
    const listProviders = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce([PROVIDER]);
    asRole('platform_admin', <ProviderListScreen client={stubClient({ listProviders })} />);

    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByText('provider-contoh-a')).toBeInTheDocument();
    expect(listProviders).toHaveBeenCalledTimes(2);
  });

  it.each(['operator', 'auditor'] as const)('shows 403 to %s without calling the API', (role) => {
    const client = stubClient();
    asRole(role, <ProviderListScreen client={client} />);

    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(client.listProviders).not.toHaveBeenCalled();
  });
});

describe('S03–S04 form provider', () => {
  it('creates a provider from the form and switches to edit mode', async () => {
    const createProvider = vi.fn().mockResolvedValue({
      ...PROVIDER,
      config_schema_version: 1,
      data_balikan: undefined,
      provider_config_version: 1,
    });
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);

    await paste('Nama provider', 'provider-contoh-a');
    await paste('Alamat endpoint (URL)', 'https://provider.example.test/api');
    await openTab('Template');
    await paste('Template body (JSON)', '{"NIK":"{{input.NIK}}"}');
    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const body = createProvider.mock.calls[0]![0] as ProviderConfig;
    expect(body).toEqual({
      nama: 'provider-contoh-a',
      base_url: 'https://provider.example.test/api',
      metode: 'POST',
      tls_trust: 'system',
      log_mode: 'metadata_only',
      config_schema_version: 1,
      body_template: '{"NIK":"{{input.NIK}}"}',
      parameters: [],
    });
    expect(
      await screen.findByText('Provider provider-contoh-a tersimpan sebagai versi 1.'),
    ).toBeInTheDocument();
    // Setelah dibuat, simpan berikutnya adalah PUT yang meminta alasan.
    expect(screen.getByLabelText('Alasan perubahan')).toBeInTheDocument();
  });

  it('names the provider in the breadcrumb instead of its id', async () => {
    asRole(
      'platform_admin',
      <AppShell pathname={`/provider/${PROVIDER.provider_id}`}>
        <ProviderFormScreen client={stubClient()} providerId={PROVIDER.provider_id} />
      </AppShell>,
    );

    const trail = within(screen.getByRole('navigation', { name: 'Jejak halaman' }));
    expect(await trail.findByText('provider-contoh-a')).toHaveAttribute('aria-current', 'page');
    expect(trail.queryByText(PROVIDER.provider_id)).toBeNull();
  });

  it('PUTs every field back, including data_balikan, and clears the reason', async () => {
    const updateProvider = vi
      .fn()
      .mockResolvedValue({ ...PROVIDER, provider_config_version: 4, base_url: 'https://b.test' });
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ updateProvider })}
        providerId={PROVIDER.provider_id}
      />,
    );

    expect(
      await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' }),
    ).toBeInTheDocument();
    await openTab('Respons');
    expect(screen.getByLabelText('Blok data balikan (JSON)')).toHaveValue(
      JSON.stringify(PROVIDER.data_balikan, null, 2),
    );
    await openTab('Umum');
    await paste('Alasan perubahan', 'Ganti alamat sesuai surat ORG.');
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));

    await waitFor(() => expect(updateProvider).toHaveBeenCalledTimes(1));
    const [id, body] = updateProvider.mock.calls[0]! as [string, ProviderConfig];
    expect(id).toBe(PROVIDER.provider_id);
    expect(body).toEqual({
      nama: PROVIDER.nama,
      base_url: PROVIDER.base_url,
      metode: PROVIDER.metode,
      tls_trust: PROVIDER.tls_trust,
      log_mode: PROVIDER.log_mode,
      config_schema_version: 2,
      body_template: PROVIDER.body_template,
      parameters: PROVIDER.parameters,
      data_balikan: PROVIDER.data_balikan,
      alasan: 'Ganti alamat sesuai surat ORG.',
    });
    await waitFor(() => expect(screen.getByLabelText('Alasan perubahan')).toHaveValue(''));
    expect(screen.getByLabelText('Alamat endpoint (URL)')).toHaveValue('https://b.test');
  });

  it('shows the server template error on the template field (AC-13) and focuses it', async () => {
    const createProvider = vi.fn().mockRejectedValue(
      new ApiError(422, {
        code: 'validation_error',
        errors: [
          {
            loc: ['body_template'],
            type: 'template_unbalanced',
            msg: 'body_template: template_unbalanced',
            ctx: { line: 1, column: 9 },
          },
        ],
      }),
    );
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);

    await paste('Nama provider', 'provider-contoh-a');
    await paste('Alamat endpoint (URL)', 'https://provider.example.test/api');
    await openTab('Template');
    await paste('Template body (JSON)', '{"TGL":"{{tanggal_lahir}"}');
    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    const template = screen.getByLabelText('Template body (JSON)');
    expect(
      await screen.findByText('Kurung kurawal placeholder tidak seimbang di baris 1, kolom 9.'),
    ).toBeInTheDocument();
    expect(template).toHaveAttribute('aria-invalid', 'true');
    const panel = within(screen.getByRole('tabpanel'));
    expect(screen.getByText('Template belum bisa disimpan')).toBeInTheDocument();
    expect(panel.getByText('Baris 1: sintaks error')).toBeInTheDocument();
    await waitFor(() => expect(template).toHaveFocus());
    expect(screen.getByText('Periksa 1 isian yang ditandai.')).toBeInTheDocument();
  });

  it('names the missing secret from a template_secret_tidak_ada error', async () => {
    const createProvider = vi.fn().mockRejectedValue(
      new ApiError(422, {
        code: 'validation_error',
        errors: [
          {
            loc: ['body_template'],
            type: 'template_secret_missing',
            msg: 'body_template: template_secret_missing',
            ctx: { name: 'PASSWORD' },
          },
        ],
      }),
    );
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);

    await paste('Nama provider', 'provider-contoh-a');
    await paste('Alamat endpoint (URL)', 'https://provider.example.test/api');
    await openTab('Template');
    await paste('Template body (JSON)', '{"PWD":"{{secret.PASSWORD}}"}');
    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    expect(
      await screen.findByText(
        'Secret PASSWORD belum dibuat. Buat di menu Secret, lalu simpan template lagi.',
      ),
    ).toBeInTheDocument();
    // Galat ini bisa dibereskan dari sini: tautan ke layar Secret, bukan hanya petunjuk teks.
    const link = screen.getByRole('link', { name: 'Buat secret PASSWORD' });
    expect(link).toHaveAttribute('href', '/secret');
    // Tab baru, supaya template yang belum disimpan tidak hilang.
    expect(link).toHaveAttribute('target', '_blank');
  });

  // Versi 2 (data balikan) belum bisa dipilih untuk provider baru: layar S03 yang memuat editor
  // rule terstruktur dan data balikan belum ada (ARC-242, sisa S03a/S03b/S04). Provider yang sudah
  // berversi 2 tetap menampilkannya supaya tidak diturunkan diam-diam.
  it('offers only version 1 for a new provider', async () => {
    asRole('platform_admin', <ProviderFormScreen client={stubClient()} />);
    await user.click(screen.getByRole('button', { name: /Versi skema konfigurasi/ }));
    const options = await screen.findAllByRole('option');
    expect(options.map((o) => o.textContent)).toEqual(['Versi 1 (F0)']);
  });

  it('keeps version 2 selectable on a provider that already uses it', async () => {
    asRole(
      'platform_admin',
      <ProviderFormScreen client={stubClient()} providerId={PROVIDER.provider_id} />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await user.click(screen.getByRole('button', { name: /Versi skema konfigurasi/ }));
    const options = await screen.findAllByRole('option');
    expect(options.map((o) => o.textContent)).toEqual([
      'Versi 1 (F0)',
      'Versi 2 (F1, dengan data balikan)',
    ]);
  });

  it('keeps version 2 selectable after the draft is switched to version 1', async () => {
    asRole(
      'platform_admin',
      <ProviderFormScreen client={stubClient()} providerId={PROVIDER.provider_id} />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await user.click(screen.getByRole('button', { name: /Versi skema konfigurasi/ }));
    await user.click(await screen.findByRole('option', { name: 'Versi 1 (F0)' }));
    await user.click(screen.getByRole('button', { name: /Versi skema konfigurasi/ }));
    const options = await screen.findAllByRole('option');
    expect(options.map((o) => o.textContent)).toEqual([
      'Versi 1 (F0)',
      'Versi 2 (F1, dengan data balikan)',
    ]);
  });

  it('validates required fields before calling the API and focuses the first one', async () => {
    const client = stubClient();
    asRole('platform_admin', <ProviderFormScreen client={client} />);

    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    expect(screen.getByText('Periksa 3 isian yang ditandai.')).toBeInTheDocument();
    await waitFor(() => expect(screen.getByLabelText('Nama provider')).toHaveFocus());
    expect(client.createProvider).not.toHaveBeenCalled();
  });

  it('shows 403 to an operator', () => {
    const client = stubClient();
    asRole('operator', <ProviderFormScreen client={client} providerId={PROVIDER.provider_id} />);
    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(client.getProvider).not.toHaveBeenCalled();
  });
});

describe('S03 nonaktifkan dan aktifkan provider (K-20)', () => {
  const PRATINJAU = {
    akan_cancelled: 5,
    akan_failed: 2,
    dihitung_pada: '2026-11-03T07:30:00.000Z',
  };
  const HASIL = {
    dilakukan_pada: '2026-11-03T07:31:00.000Z',
    jumlah_cancelled: 5,
    jumlah_failed: 2,
  };
  const ALASAN = 'Pemeliharaan jaringan provider.';

  async function renderEdit(
    overrides: Partial<ApiClient> = {},
    role: AdminRole = 'platform_admin',
    provider = PROVIDER,
  ) {
    const client = stubClient({
      pratinjauNonaktifProvider: vi.fn().mockResolvedValue(PRATINJAU),
      nonaktifkanProvider: vi.fn().mockResolvedValue(HASIL),
      aktifkanProvider: vi.fn().mockResolvedValue({ ...PROVIDER, aktif: true }),
      ...overrides,
    });
    asRole(role, <ProviderFormScreen client={client} providerId={provider.provider_id} />);
    await screen.findByRole('heading', { level: 1, name: provider.nama });
    return client;
  }

  it('previews first: the dialog loads GET pratinjau and shows the risk.provider facts', async () => {
    const client = await renderEdit({ getProvider: vi.fn().mockResolvedValue(PROVIDER) });
    await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));

    const dialog = within(await screen.findByRole('dialog', { name: 'Nonaktifkan provider?' }));
    expect(
      await dialog.findByText(
        /Semua request yang menunggu di setiap upstream pool yang memakai provider ini/,
      ),
    ).toBeVisible();
    expect(dialog.getByText(/5 request menunggu akan dibatalkan \(cancelled\)/)).toBeVisible();
    expect(
      dialog.getByText(/2 request yang menunggu percobaan ulang akan ditandai gagal/),
    ).toBeVisible();
    expect(dialog.getByText(/Status aktif pool tidak berubah\./)).toBeVisible();
    expect(client.pratinjauNonaktifProvider).toHaveBeenCalledWith(
      PROVIDER.provider_id,
      expect.anything(),
    );
    expect(client.nonaktifkanProvider).not.toHaveBeenCalled();
  });

  it('keeps confirm disabled until the preview has loaded', async () => {
    let selesai: (v: typeof PRATINJAU) => void = () => undefined;
    const pending = new Promise<typeof PRATINJAU>((r) => {
      selesai = r;
    });
    await renderEdit({ pratinjauNonaktifProvider: vi.fn().mockReturnValue(pending) });
    await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));
    const dialog = within(await screen.findByRole('dialog'));
    expect(dialog.getByRole('button', { name: 'Nonaktifkan provider' })).toBeDisabled();
    selesai(PRATINJAU);
    await waitFor(() =>
      expect(dialog.getByRole('button', { name: 'Nonaktifkan provider' })).toBeEnabled(),
    );
  });

  it.each(['', 'pendek', 'x'.repeat(501)])(
    'refuses a reason of %j characters and sends nothing',
    async (alasan) => {
      const client = await renderEdit();
      await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));
      const dialog = within(await screen.findByRole('dialog'));
      await dialog.findByText(/Semua request yang menunggu/);
      if (alasan) {
        await user.click(dialog.getByLabelText('Alasan penonaktifan'));
        await user.paste(alasan);
      }
      await user.click(dialog.getByRole('button', { name: 'Nonaktifkan provider' }));
      expect(await dialog.findByText('Tulis alasan 10 sampai 500 karakter.')).toBeVisible();
      expect(client.nonaktifkanProvider).not.toHaveBeenCalled();
    },
  );

  it('sends the trimmed reason, reports the counts and shows the provider as inactive', async () => {
    const client = await renderEdit();
    await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));
    const dialog = within(await screen.findByRole('dialog'));
    await dialog.findByText(/Semua request yang menunggu/);
    await user.click(dialog.getByLabelText('Alasan penonaktifan'));
    await user.paste(`  ${ALASAN}  `);
    await user.click(dialog.getByRole('button', { name: 'Nonaktifkan provider' }));

    await waitFor(() =>
      expect(client.nonaktifkanProvider).toHaveBeenCalledWith(PROVIDER.provider_id, ALASAN),
    );
    expect(
      await screen.findByText(
        /Provider provider-contoh-a dinonaktifkan: 5 dibatalkan, 2 digagalkan\./,
      ),
    ).toBeVisible();
    expect(screen.queryByRole('dialog')).toBeNull();
    // Now inactive: the status label says so and the offered action is Aktifkan.
    expect(screen.getByRole('button', { name: 'Aktifkan provider' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Nonaktifkan provider' })).toBeNull();
  });

  it('shows the error inside the dialog, keeps it open and allows a retry', async () => {
    const nonaktifkanProvider = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(500, { status: 500, code: 'service_unavailable' }))
      .mockResolvedValueOnce(HASIL);
    await renderEdit({ nonaktifkanProvider });
    await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));
    const dialog = within(await screen.findByRole('dialog'));
    await dialog.findByText(/Semua request yang menunggu/);
    await user.click(dialog.getByLabelText('Alasan penonaktifan'));
    await user.paste(ALASAN);
    await user.click(dialog.getByRole('button', { name: 'Nonaktifkan provider' }));

    expect(await dialog.findByText(/Permintaan belum berhasil/)).toBeVisible();
    expect(dialog.queryByText(/Periksa koneksi/)).toBeNull();
    await user.click(dialog.getByRole('button', { name: 'Nonaktifkan provider' }));
    await waitFor(() => expect(nonaktifkanProvider).toHaveBeenCalledTimes(2));
  });

  it('shows a failed preview with a retry and keeps confirm disabled', async () => {
    const pratinjauNonaktifProvider = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce(PRATINJAU);
    await renderEdit({ pratinjauNonaktifProvider });
    await user.click(screen.getByRole('button', { name: 'Nonaktifkan provider' }));
    const dialog = within(await screen.findByRole('dialog'));
    // NonaktifkanDialog reads through QueryError: title plus cause line.
    await dialog.findByText('Data belum bisa dimuat');
    expect(dialog.getByText('Periksa koneksi jaringan dan coba lagi.')).toBeVisible();
    expect(dialog.getByRole('button', { name: 'Nonaktifkan provider' })).toBeDisabled();
    await user.click(dialog.getByRole('button', { name: 'Coba lagi' }));
    await dialog.findByText(/Semua request yang menunggu/);
    expect(dialog.getByRole('button', { name: 'Nonaktifkan provider' })).toBeEnabled();
  });

  it('an inactive provider offers Aktifkan, which needs no dialog and no reason', async () => {
    const inactive = { ...PROVIDER, aktif: false } as Provider;
    const aktifkanProvider = vi.fn().mockResolvedValue({ ...PROVIDER, aktif: true });
    const client = await renderEdit(
      { getProvider: vi.fn().mockResolvedValue(inactive), aktifkanProvider },
      'platform_admin',
      inactive,
    );
    expect(screen.queryByRole('button', { name: 'Nonaktifkan provider' })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Aktifkan provider' }));

    await waitFor(() => expect(aktifkanProvider).toHaveBeenCalledWith(PROVIDER.provider_id));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(client.nonaktifkanProvider).not.toHaveBeenCalled();
    expect(
      await screen.findByText(
        'Provider provider-contoh-a diaktifkan. Berlaku untuk request yang masuk setelah ini.',
      ),
    ).toBeVisible();
    expect(screen.getByRole('button', { name: 'Nonaktifkan provider' })).toBeVisible();
  });

  it('shows an activation error without crashing', async () => {
    const inactive = { ...PROVIDER, aktif: false } as Provider;
    await renderEdit(
      {
        getProvider: vi.fn().mockResolvedValue(inactive),
        aktifkanProvider: vi
          .fn()
          .mockRejectedValue(new ApiError(404, { status: 404, code: 'not_found' })),
      },
      'platform_admin',
      inactive,
    );
    await user.click(screen.getByRole('button', { name: 'Aktifkan provider' }));
    expect(await screen.findByText(/Permintaan belum berhasil/)).toBeVisible();
    expect(screen.queryByText(/Periksa koneksi/)).toBeNull();
  });

  it('only a platform admin sees the deactivate button: other roles get the Forbidden screen', async () => {
    const client = stubClient();
    asRole('operator', <ProviderFormScreen client={client} providerId={PROVIDER.provider_id} />);
    expect(await screen.findByRole('heading', { name: 'Akses tidak diizinkan' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Nonaktifkan provider' })).toBeNull();
    expect(client.getProvider).not.toHaveBeenCalled();
  });
});

describe('S03 detail provider: tab dan susunan layar Penpot', () => {
  const WITH_RULES = {
    ...PROVIDER,
    parameters: [
      { nama: 'NIK', rule: { jenis: 'panjang', panjang_min: 16, panjang_maks: 16 } },
      { nama: 'TRESHOLD', nilai: '90' },
    ],
  } as unknown as Provider;

  async function renderEdit(provider: Provider = PROVIDER) {
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ getProvider: vi.fn().mockResolvedValue(provider) })}
        providerId={provider.provider_id}
      />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
  }

  it('shows the five tabs in design order with Umum selected and a single header save', async () => {
    await renderEdit();

    const tabs = within(screen.getByRole('tablist', { name: 'Bagian konfigurasi provider' }));
    expect(tabs.getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Umum',
      'Template',
      'Parameter',
      'Respons',
      'Endpoint',
    ]);
    expect(tabs.getByRole('tab', { name: 'Umum' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getAllByRole('button', { name: 'Simpan perubahan' })).toHaveLength(1);
    expect(screen.getByRole('link', { name: 'Batal' })).toHaveAttribute('href', '/provider');
  });

  it('lays out Umum as titled sections, without placeholder controls for data the API lacks', async () => {
    await renderEdit();

    const panel = within(screen.getByRole('tabpanel'));
    for (const title of ['Identitas provider', 'Metode panggilan', 'Keamanan dan log', 'Status']) {
      expect(panel.getByRole('heading', { level: 2, name: title })).toBeInTheDocument();
    }
    const status = within(panel.getByRole('heading', { name: 'Status' }).closest('section')!);
    expect(status.getByText('Aktif')).toBeInTheDocument();
    expect(status.getByRole('button', { name: 'Nonaktifkan provider' })).toBeEnabled();
    // Provider (ProviderConfig) has no auth-type field and the admin API exposes no blend flag
    // (`butuh_dasar_hukum_blend` is only in ADR-0007 and the F3 migration), so neither control is drawn.
    expect(panel.queryByRole('switch')).not.toBeInTheDocument();
    expect(panel.queryByText('Penanda data kependudukan')).not.toBeInTheDocument();
    expect(panel.queryByLabelText('Autentikasi')).not.toBeInTheDocument();
    expect(panel.queryByText(/Menunggu API/)).not.toBeInTheDocument();
  });

  it('shows the template editor with the literal {{variabel}} hint on the Template tab', async () => {
    await renderEdit();
    await openTab('Template');

    const panel = within(screen.getByRole('tabpanel'));
    expect(
      panel.getByRole('heading', { level: 2, name: 'Editor template JSON request' }),
    ).toBeInTheDocument();
    expect(
      panel.getByText(
        'Variabel secret dan parameter diapit kurung kurawal ganda {{variabel}}. Kunci ditulis persis sesuai dokumen Ditjen Dukcapil.',
      ),
    ).toBeInTheDocument();
    expect(panel.getByLabelText('Template body (JSON)')).toHaveValue(PROVIDER.body_template);
    expect(screen.getByRole('button', { name: 'Simpan template' })).toBeInTheDocument();
  });

  it('lists parameters with rule type and value on the Parameter tab', async () => {
    await renderEdit(WITH_RULES);
    await openTab('Parameter');

    const panel = within(screen.getByRole('tabpanel'));
    expect(panel.getByText('Rule baru hanya berlaku untuk request baru')).toBeInTheDocument();
    const table = within(panel.getByRole('table', { name: 'Parameter dan rule provider' }));
    const rows = table.getAllByRole('row');
    expect(within(rows[1]!).getByText('NIK')).toBeInTheDocument();
    expect(within(rows[1]!).getByText('Panjang')).toBeInTheDocument();
    expect(within(rows[1]!).getByText('16 sampai 16 karakter')).toBeInTheDocument();
    expect(within(rows[2]!).getByText('TRESHOLD')).toBeInTheDocument();
    expect(within(rows[2]!).getByText('Belum ditetapkan')).toBeInTheDocument();
    expect(panel.getByRole('heading', { level: 2, name: 'Atur jenis rule' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Simpan rule' })).toBeInTheDocument();
  });

  it('shows passthrough notice and no code table or respons_skema editor', async () => {
    await renderEdit();
    await openTab('Respons');

    const panel = within(screen.getByRole('tabpanel'));
    expect(panel.queryByLabelText('Skema respons (JSON format)')).not.toBeInTheDocument();
    expect(panel.queryByText('Tabel penanganan kode respons')).not.toBeInTheDocument();
    expect(panel.queryByRole('button', { name: 'Tambah kode respons' })).not.toBeInTheDocument();
    expect(panel.queryByRole('table')).not.toBeInTheDocument();
    expect(panel.queryByText(/Menunggu API/)).not.toBeInTheDocument();
  });

  it("shows the platform-admin notice and this provider's TRESHOLD constant on the Endpoint tab", async () => {
    const endpoint = {
      endpoint_id: '00000000-0000-4000-8000-0000000000e1',
      nama: 'Verifikasi NIK MPM',
      provider_id: PROVIDER.provider_id,
      parameter_literal: { TRESHOLD: '80' },
    } as unknown as Endpoint;
    const other = {
      endpoint_id: '00000000-0000-4000-8000-0000000000e2',
      nama: 'Verifikasi NIK LKS',
      provider_id: '00000000-0000-4000-8000-0000000000b2',
      parameter_literal: { TRESHOLD: '55' },
    } as unknown as Endpoint;
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ listEndpoints: vi.fn().mockResolvedValue([endpoint, other]) })}
        providerId={PROVIDER.provider_id}
      />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await openTab('Endpoint');

    const panel = within(screen.getByRole('tabpanel'));
    expect(await panel.findByText('Konfigurasi tingkat platform admin')).toBeInTheDocument();
    expect(
      panel.getByRole('heading', { level: 2, name: 'Verifikasi NIK MPM' }),
    ).toBeInTheDocument();
    expect(panel.getByText('Parameter konstan endpoint provider-contoh-a')).toBeInTheDocument();
    const field = panel.getByLabelText('TRESHOLD');
    expect(field).toHaveValue('80');
    expect(field).toHaveAttribute('readonly');
    expect(panel.queryByDisplayValue('55')).not.toBeInTheDocument();
    expect(
      panel.getByText(
        'Nilai TRESHOLD dikirimkan ke Dukcapil langsung dari middleware. Client dilarang mengirimkan nilai ini (ditolak 422).',
      ),
    ).toBeInTheDocument();
    expect(panel.getByRole('link', { name: 'Ubah di layar Endpoint' })).toHaveAttribute(
      'href',
      `/endpoint/${endpoint.endpoint_id}`,
    );
  });

  it('keeps the notice and a link to the endpoint list when the provider has no endpoint yet', async () => {
    await renderEdit();
    await openTab('Endpoint');

    const panel = within(screen.getByRole('tabpanel'));
    expect(await panel.findByText('Konfigurasi tingkat platform admin')).toBeInTheDocument();
    expect(panel.getByRole('link', { name: 'Buka daftar endpoint' })).toHaveAttribute(
      'href',
      '/endpoint',
    );
  });

  it('puts one primary action, Tambah parameter, in the Parameter header', async () => {
    await renderEdit(WITH_RULES);
    await openTab('Parameter');

    const header = within(screen.getByRole('heading', { level: 1 }).parentElement!);
    expect(header.getAllByRole('button')).toHaveLength(1);
    expect(header.getByRole('button', { name: 'Tambah parameter' })).toBeInTheDocument();
    expect(header.queryByRole('link', { name: 'Batal' })).not.toBeInTheDocument();
    await user.click(header.getByRole('button', { name: 'Tambah parameter' }));
    // Editor terstruktur, bukan kotak JSON: dialog kosong dengan nama parameter di fokus.
    const dialog = await screen.findByRole('dialog', { name: 'Tambah parameter' });
    expect(within(dialog).getByLabelText('Nama parameter')).toBeInTheDocument();
    expect(screen.queryByLabelText('Parameter dan rule (JSON)')).not.toBeInTheDocument();
  });

  it('shows five columns on the Parameter table, with Wajib and without the status column the API cannot fill', async () => {
    await renderEdit(WITH_RULES);
    await openTab('Parameter');

    const table = within(screen.getByRole('table', { name: 'Parameter dan rule provider' }));
    expect(table.getAllByRole('columnheader').map((c) => c.textContent)).toEqual([
      'Parameter',
      'Wajib',
      'Jenis rule',
      'Nilai rule',
      'Aksi',
    ]);
    expect(table.queryByText('Menunggu API')).not.toBeInTheDocument();
  });

  it('gives the dark template editor a high-contrast focus indicator', async () => {
    await renderEdit();
    await openTab('Template');

    const editor = screen.getByLabelText('Template body (JSON)');
    expect(editor.className).toContain('focus-visible:outline-inverse-primary');
    expect(editor.className).toContain('data-[focus-visible]:outline-inverse-primary');
  });

  it('opens the tab that owns a server rule error before focusing it', async () => {
    const updateProvider = vi.fn().mockRejectedValue(
      new ApiError(422, {
        code: 'validation_error',
        errors: [
          {
            loc: ['parameters', 0, 'rule', 'pola'],
            type: 'regex_tidak_sah',
            msg: 'parameters.0.rule.pola: regex_tidak_sah',
          },
        ],
      }),
    );
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ updateProvider })}
        providerId={PROVIDER.provider_id}
      />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await paste('Alasan perubahan', 'Ganti pola sesuai surat ORG.');
    await openTab('Parameter');
    await user.click(screen.getByRole('button', { name: 'Simpan rule' }));

    const alert = await screen.findByText('Rule belum bisa disimpan');
    expect(alert).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Parameter' })).toHaveAttribute('aria-selected', 'true');
    await waitFor(() => expect(alert.closest('[data-field="parameters"]')).toHaveFocus());
  });

  it('opens Umum when the reason is the only missing field', async () => {
    asRole(
      'platform_admin',
      <ProviderFormScreen client={stubClient()} providerId={PROVIDER.provider_id} />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await openTab('Respons');
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));

    await waitFor(() => expect(screen.getByLabelText('Alasan perubahan')).toHaveFocus());
    expect(screen.getByRole('tab', { name: 'Umum' })).toHaveAttribute('aria-selected', 'true');
  });
});

describe('S05 secret', () => {
  it('lists names only, always masked, with no view or copy action', async () => {
    asRole('platform_admin', <SecretScreen client={stubClient()} />);

    const table = within(await screen.findByRole('table'));
    // Frame S05: the value column is twelve bullets, and the name is plain text, not monospace.
    expect(table.getAllByText('••••••••••••')).toHaveLength(2);
    // Titik hanya visual (aria-hidden); sel punya teks aksesibel "Tersamar".
    for (const dots of table.getAllByText('••••••••••••')) {
      expect(dots).toHaveAttribute('aria-hidden', 'true');
    }
    expect(table.getAllByText('Tersamar')).toHaveLength(2);
    for (const cell of table.getAllByRole('cell', { name: 'Tersamar' })) {
      expect(cell).toHaveAccessibleName('Tersamar');
    }
    expect(table.getByText('USER_ID').className).not.toContain('font-code');
    expect(table.getByText('1 provider')).toBeInTheDocument();
    expect(table.getByText('Tidak dipakai')).toBeInTheDocument();
    // Kolom S05 berurutan sesuai desain; "Diubah" belum punya data di API (celah).
    expect(table.getAllByRole('columnheader').map((th) => th.textContent)).toEqual([
      'Nama',
      'Nilai',
      'Dipakai oleh',
      'Diubah',
      'Aksi',
    ]);
    expect(table.getAllByText('Belum tersedia')).toHaveLength(2);
    expect(screen.queryByRole('button', { name: /lihat|salin|tampilkan/i })).toBeNull();
  });

  it('stores a new secret and keeps the value out of the DOM afterwards (AC-14)', async () => {
    const client = stubClient();
    asRole('platform_admin', <SecretScreen client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Tambah secret' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nama'));
    await user.paste('TOKEN_UJI');
    expect(within(dialog).getByLabelText('Nama')).toHaveAttribute('autocomplete', 'off');
    const nilai = within(dialog).getByLabelText('Nilai');
    expect(nilai).toHaveAttribute('type', 'password');
    expect(nilai).toHaveAttribute('autocomplete', 'new-password');
    await user.click(nilai);
    await user.paste(NILAI);
    // Penjaga uji: selagi dialog terbuka, kedua pemeriksaan memang melihat nilainya, masing-masing
    // lewat jalurnya sendiri.
    expect(secretHeldByField(NILAI)).toBe(true);
    expect(() => expectNoSecretInMarkup(NILAI)).toThrow();
    await user.click(within(dialog).getByRole('button', { name: 'Simpan secret' }));

    await waitFor(() => expect(client.putSecret).toHaveBeenCalledWith('TOKEN_UJI', NILAI));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(await screen.findByText('Secret TOKEN_UJI tersimpan.')).toBeInTheDocument();
    expectNoSecretHeld(NILAI);
    expect(screen.queryByLabelText('Nilai')).toBeNull();
    await waitFor(() => expect(client.listSecrets).toHaveBeenCalledTimes(2));
  });

  it('refuses a name that already exists and an invalid name without calling the API', async () => {
    const client = stubClient();
    asRole('platform_admin', <SecretScreen client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Tambah secret' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nama'));
    await user.paste('USER_ID');
    await user.click(within(dialog).getByLabelText('Nilai'));
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan secret' }));

    expect(
      within(dialog).getByText(
        'Secret dengan nama ini sudah ada. Pakai Ganti untuk mengganti nilainya.',
      ),
    ).toBeInTheDocument();

    await user.clear(within(dialog).getByLabelText('Nama'));
    await user.paste('1-salah');
    expect(
      within(dialog).getByText(
        'Nama diawali huruf, lalu huruf, angka, atau garis bawah, paling panjang 64 karakter.',
      ),
    ).toBeInTheDocument();
    expect(client.putSecret).not.toHaveBeenCalled();
  });

  it('replaces a value through S05b', async () => {
    const client = stubClient();
    asRole('platform_admin', <SecretScreen client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog', { name: 'Ganti secret USER_ID' });
    const nilaiBaru = within(dialog).getByLabelText('Nilai baru');
    expect(nilaiBaru).toHaveAttribute('type', 'password');
    expect(nilaiBaru).toHaveAttribute('autocomplete', 'new-password');
    await user.click(nilaiBaru);
    await user.paste(NILAI);
    expect(
      within(dialog).getByText(
        'Nilai tersamar. Setelah disimpan, nilai tidak bisa dilihat atau disalin.',
      ),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'Batal' })).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));

    await waitFor(() => expect(client.putSecret).toHaveBeenCalledWith('USER_ID', NILAI));
    expect(await screen.findByText('Nilai secret USER_ID sudah diganti.')).toBeInTheDocument();
    expectNoSecretHeld(NILAI);
    expect(screen.queryByLabelText('Nilai baru')).toBeNull();
  });

  it('opens "Secret masih dipakai" straight from Hapus when a provider uses it (S05)', async () => {
    const client = stubClient();
    asRole('platform_admin', <SecretScreen client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Hapus secret USER_ID' }));
    const dialog = await screen.findByRole('dialog', { name: 'Secret masih dipakai' });
    expect(
      within(dialog).getByText(
        'USER_ID masih dipakai oleh provider aktif: 1 provider. Nonaktifkan atau ubah provider itu dulu, lalu hapus secret ini.',
      ),
    ).toBeInTheDocument();
    expect(within(dialog).queryByRole('button', { name: 'Hapus secret' })).toBeNull();
    await user.click(within(dialog).getByRole('button', { name: 'Mengerti' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(client.deleteSecret).not.toHaveBeenCalled();
  });

  it('explains a 409 secret_dipakai and offers no delete button afterwards', async () => {
    const deleteSecret = vi.fn().mockRejectedValue(
      new ApiError(409, {
        code: 'secret_in_use',
        title: 'Secret masih dipakai',
        detail: 'Masih dipakai 1 provider aktif.',
      }),
    );
    asRole('platform_admin', <SecretScreen client={stubClient({ deleteSecret })} />);

    await user.click(await screen.findByRole('button', { name: 'Hapus secret KUNCI_UJI' }));
    const dialog = await screen.findByRole('dialog', { name: 'Hapus secret KUNCI_UJI?' });
    await user.click(within(dialog).getByRole('button', { name: 'Hapus secret' }));

    expect(await within(dialog).findByText('Secret masih dipakai')).toBeInTheDocument();
    expect(within(dialog).getByText('Masih dipakai 1 provider aktif.')).toBeInTheDocument();
    expect(within(dialog).queryByRole('button', { name: 'Hapus secret' })).toBeNull();
  });

  it('deletes an unused secret and reloads the list', async () => {
    const client = stubClient();
    asRole('platform_admin', <SecretScreen client={client} />);

    await user.click(await screen.findByRole('button', { name: 'Hapus secret KUNCI_UJI' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Hapus secret' }));

    await waitFor(() => expect(client.deleteSecret).toHaveBeenCalledWith('KUNCI_UJI'));
    expect(await screen.findByText('Secret KUNCI_UJI dihapus.')).toBeInTheDocument();
    await waitFor(() => expect(client.listSecrets).toHaveBeenCalledTimes(2));
  });

  it('shows the empty state with an add action', async () => {
    asRole(
      'platform_admin',
      <SecretScreen client={stubClient({ listSecrets: vi.fn().mockResolvedValue([]) })} />,
    );
    expect(await screen.findByRole('heading', { name: 'Belum ada secret' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Tambah secret' })).toBeInTheDocument();
  });

  it('shows 403 to an auditor without calling the API', () => {
    const client = stubClient();
    asRole('auditor', <SecretScreen client={client} />);
    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(client.listSecrets).not.toHaveBeenCalled();
  });
});

describe('S03 bahan TLS provider (ARC-239)', () => {
  const PIN_A = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=';
  const PIN_B = 'ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8=';
  const PEM = '-----BEGIN CERTIFICATE-----\nMIIBsynthetic\n-----END CERTIFICATE-----';

  async function pilihMode(nama: string) {
    await user.click(screen.getByRole('button', { name: /Kepercayaan TLS/ }));
    await user.click(await screen.findByRole('option', { name: nama }));
  }

  async function isiDasar() {
    await paste('Nama provider', 'provider-contoh-a');
    await paste('Alamat endpoint (URL)', 'https://provider.example.test/api');
    await openTab('Template');
    await paste('Template body (JSON)', '{"NIK":"{{input.NIK}}"}');
    await openTab('Umum');
  }

  it('shows the PEM field only for ca_kustom and the pin field only for pin_spki', async () => {
    asRole('platform_admin', <ProviderFormScreen client={stubClient()} />);
    expect(screen.queryByLabelText('Sertifikat CA kustom (PEM)')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Pin SPKI (base64 SHA-256)')).not.toBeInTheDocument();

    await pilihMode('CA kustom');
    expect(screen.getByLabelText('Sertifikat CA kustom (PEM)')).toBeInTheDocument();
    expect(screen.queryByLabelText('Pin SPKI (base64 SHA-256)')).not.toBeInTheDocument();

    await pilihMode('Pin SPKI');
    expect(screen.queryByLabelText('Sertifikat CA kustom (PEM)')).not.toBeInTheDocument();
    expect(screen.getByLabelText('Pin SPKI (base64 SHA-256)')).toBeInTheDocument();

    await pilihMode('Sertifikat sistem');
    expect(screen.queryByLabelText('Pin SPKI (base64 SHA-256)')).not.toBeInTheDocument();
  });

  it('shows the openssl command that computes the SPKI pin of the leaf certificate', async () => {
    asRole('platform_admin', <ProviderFormScreen client={stubClient()} />);
    await pilihMode('Pin SPKI');
    expect(
      screen.getByText(
        /openssl x509 -in leaf\.pem -pubkey -noout \| openssl pkey -pubin -outform der \| openssl dgst -sha256 -binary \| base64/,
      ),
    ).toBeInTheDocument();
  });

  it('hides the TLS controls, warns, and sends system for an http base_url', async () => {
    const createProvider = vi.fn().mockResolvedValue({ ...PROVIDER });
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);
    await isiDasar();
    await pilihMode('CA kustom');
    await paste('Sertifikat CA kustom (PEM)', PEM);
    await user.clear(screen.getByLabelText('Alamat endpoint (URL)'));
    await paste('Alamat endpoint (URL)', 'http://provider.example.test/api');

    expect(screen.queryByRole('button', { name: /Kepercayaan TLS/ })).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Sertifikat CA kustom (PEM)')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Pin SPKI (base64 SHA-256)')).not.toBeInTheDocument();
    expect(screen.getByText('Koneksi tidak terenkripsi')).toBeInTheDocument();
    expect(
      screen.getByText(/NIK dan kredensial provider dikirim sebagai plain text/),
    ).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));
    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const body = createProvider.mock.calls[0]![0] as ProviderConfig;
    expect(body.base_url).toBe('http://provider.example.test/api');
    expect(body.tls_trust).toBe('system');
    expect(body).not.toHaveProperty('tls_ca_pem');
    expect(body).not.toHaveProperty('tls_pin_spki');
  });

  it('offers tanpa_verifikasi with a warning and sends no CA or pin', async () => {
    const createProvider = vi.fn().mockResolvedValue({ ...PROVIDER });
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);
    await isiDasar();
    expect(screen.queryByText('Sertifikat server tidak diperiksa')).not.toBeInTheDocument();
    await pilihMode('Tanpa verifikasi (tidak aman)');
    expect(screen.getByText('Sertifikat server tidak diperiksa')).toBeInTheDocument();
    expect(screen.queryByLabelText('Sertifikat CA kustom (PEM)')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Pin SPKI (base64 SHA-256)')).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));
    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const body = createProvider.mock.calls[0]![0] as ProviderConfig;
    expect(body.tls_trust).toBe('tanpa_verifikasi');
    expect(body).not.toHaveProperty('tls_ca_pem');
    expect(body).not.toHaveProperty('tls_pin_spki');
  });

  it('sends tls_ca_pem for ca_kustom and nothing for the hidden pin field', async () => {
    const createProvider = vi
      .fn()
      .mockResolvedValue({ ...PROVIDER, tls_trust: 'ca_kustom', tls_ca_pem: PEM });
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);
    await isiDasar();
    await pilihMode('CA kustom');
    await paste('Sertifikat CA kustom (PEM)', PEM);
    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const body = createProvider.mock.calls[0]![0] as ProviderConfig;
    expect(body.tls_trust).toBe('ca_kustom');
    expect(body.tls_ca_pem).toBe(PEM);
    expect(body).not.toHaveProperty('tls_pin_spki');
  });

  it('sends the pins for pin_spki and warns while only one pin is set', async () => {
    const createProvider = vi
      .fn()
      .mockResolvedValue({ ...PROVIDER, tls_trust: 'pin_spki', tls_pin_spki: [PIN_A, PIN_B] });
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);
    await isiDasar();
    await pilihMode('Pin SPKI');
    const peringatan = /Hanya ada satu pin/;
    expect(screen.queryByText(peringatan)).not.toBeInTheDocument();

    await paste('Pin SPKI (base64 SHA-256)', PIN_A);
    expect(screen.getByText(peringatan)).toBeInTheDocument();

    await paste('Pin SPKI (base64 SHA-256)', `\n${PIN_B}`);
    expect(screen.queryByText(peringatan)).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));
    await waitFor(() => expect(createProvider).toHaveBeenCalledTimes(1));
    const body = createProvider.mock.calls[0]![0] as ProviderConfig;
    expect(body.tls_pin_spki).toEqual([PIN_A, PIN_B]);
    expect(body).not.toHaveProperty('tls_ca_pem');
  }, 15_000);

  it('maps a 422 on /tls_pin_spki/1 to the pin field and focuses it', async () => {
    const createProvider = vi.fn().mockRejectedValue(
      new ApiError(422, {
        code: 'validation_error',
        errors: [
          { loc: ['tls_pin_spki', 1], type: 'invalid_pin', msg: 'tls_pin_spki.1: invalid_pin' },
        ],
      }),
    );
    asRole('platform_admin', <ProviderFormScreen client={stubClient({ createProvider })} />);
    await isiDasar();
    await pilihMode('Pin SPKI');
    await paste('Pin SPKI (base64 SHA-256)', `${PIN_A}\nbukan-pin`);
    await user.click(screen.getByRole('button', { name: 'Simpan provider' }));

    const pin = screen.getByLabelText('Pin SPKI (base64 SHA-256)');
    expect(
      await screen.findByText('Pin belum sah: harus base64 dari 32 byte.'),
    ).toBeInTheDocument();
    expect(pin).toHaveAttribute('aria-invalid', 'true');
    await waitFor(() => expect(pin).toHaveFocus());
  });

  it('fills the fields from a stored ca_kustom provider', async () => {
    const getProvider = vi.fn().mockResolvedValue({
      ...PROVIDER,
      tls_trust: 'ca_kustom',
      tls_ca_pem: PEM,
      tls_pin_spki: null,
    });
    asRole(
      'platform_admin',
      <ProviderFormScreen client={stubClient({ getProvider })} providerId={PROVIDER.provider_id} />,
    );
    expect(await screen.findByLabelText('Sertifikat CA kustom (PEM)')).toHaveValue(PEM);
  });
});

describe('S04 editor rule terstruktur (ARC-252)', () => {
  const RULES = {
    ...PROVIDER,
    parameters: [
      { nama: 'NIK', rule: { jenis: 'regex', pola: '^\\d{16}$' } },
      { nama: 'TRESHOLD', nilai: '90' },
    ],
  } as unknown as Provider;

  async function renderRules(updateProvider = vi.fn().mockResolvedValue(RULES)) {
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ getProvider: vi.fn().mockResolvedValue(RULES), updateProvider })}
        providerId={RULES.provider_id}
      />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await paste('Alasan perubahan', 'Ubah rule sesuai surat ORG.');
    await openTab('Parameter');
    return updateProvider;
  }

  async function pickJenis(name: string) {
    const dialog = screen.getByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: /Jenis rule/ }));
    await user.click(await screen.findByRole('option', { name }));
  }

  async function sentParameters(updateProvider: ReturnType<typeof vi.fn>) {
    await user.click(screen.getByRole('button', { name: 'Simpan rule' }));
    await waitFor(() => expect(updateProvider).toHaveBeenCalledTimes(1));
    return (updateProvider.mock.calls[0]! as [string, ProviderConfig])[1].parameters;
  }

  it('adds a parameter with a length rule and sends it in the contract shape', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Tambah parameter' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah parameter' });
    await paste('Nama parameter', 'KODE');
    await pickJenis('Panjang');
    await user.click(within(dialog).getByLabelText('Panjang minimum'));
    await user.paste('2');
    await user.click(within(dialog).getByLabelText('Panjang maksimum'));
    await user.paste('5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));

    const table = within(screen.getByRole('table', { name: 'Parameter dan rule provider' }));
    expect(table.getByText('KODE')).toBeInTheDocument();
    expect(table.getByText('2 sampai 5 karakter')).toBeInTheDocument();
    expect(await sentParameters(updateProvider)).toEqual([
      ...RULES.parameters,
      { nama: 'KODE', rule: { jenis: 'panjang', panjang_min: 2, panjang_maks: 5 } },
    ]);
  });

  it('edits a rule: switching type drops the keys of the old type', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Ubah rule parameter NIK' }));
    const dialog = await screen.findByRole('dialog', { name: 'Ubah parameter' });
    expect(within(dialog).getByLabelText('Nama parameter')).toHaveValue('NIK');
    expect(within(dialog).getByLabelText('Pola regex')).toHaveValue('^\\d{16}$');
    await pickJenis('Enum');
    await user.click(within(dialog).getByLabelText('Nilai yang diizinkan'));
    await user.paste('A\nB');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));

    expect(await sentParameters(updateProvider)).toEqual([
      { nama: 'NIK', rule: { jenis: 'enum', nilai_diizinkan: ['A', 'B'] } },
      { nama: 'TRESHOLD', nilai: '90' },
    ]);
  });

  it('marks a parameter Wajib with the checkbox and sends wajib: true', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Tambah parameter' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah parameter' });
    const wajib = within(dialog).getByRole('checkbox', { name: 'Wajib' });
    expect(wajib).not.toBeChecked();
    expect(wajib).toHaveAccessibleDescription(/Tandai NIK sebagai Wajib/);
    await paste('Nama parameter', 'KODE');
    await user.click(wajib);
    expect(wajib).toBeChecked();
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));

    const table = within(screen.getByRole('table', { name: 'Parameter dan rule provider' }));
    expect(table.getByRole('columnheader', { name: 'Wajib' })).toBeInTheDocument();
    const baris = table.getByText('KODE').closest('tr')!;
    expect(within(baris).getByText('Ya')).toBeInTheDocument();
    expect(await sentParameters(updateProvider)).toEqual([
      ...RULES.parameters,
      { nama: 'KODE', wajib: true },
    ]);
  });

  it('fills the checkbox from a stored wajib parameter and clearing it drops the key', async () => {
    const wajibRules = {
      ...RULES,
      parameters: [{ nama: 'NIK', wajib: true }, { nama: 'NAMA_LGKP' }],
    } as unknown as Provider;
    const updateProvider = vi.fn().mockResolvedValue(wajibRules);
    asRole(
      'platform_admin',
      <ProviderFormScreen
        client={stubClient({ getProvider: vi.fn().mockResolvedValue(wajibRules), updateProvider })}
        providerId={wajibRules.provider_id}
      />,
    );
    await screen.findByRole('heading', { level: 1, name: 'provider-contoh-a' });
    await paste('Alasan perubahan', 'Ubah rule sesuai surat ORG.');
    await openTab('Parameter');

    const table = within(screen.getByRole('table', { name: 'Parameter dan rule provider' }));
    expect(within(table.getByText('NIK').closest('tr')!).getByText('Ya')).toBeInTheDocument();
    expect(
      within(table.getByText('NAMA_LGKP').closest('tr')!).getByText('Tidak'),
    ).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Ubah rule parameter NIK' }));
    const dialog = await screen.findByRole('dialog', { name: 'Ubah parameter' });
    const wajib = within(dialog).getByRole('checkbox', { name: 'Wajib' });
    expect(wajib).toBeChecked();
    await user.click(wajib);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));
    expect(await sentParameters(updateProvider)).toEqual([{ nama: 'NIK' }, { nama: 'NAMA_LGKP' }]);
  });

  it('deletes a parameter', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Hapus parameter NIK' }));
    expect(await sentParameters(updateProvider)).toEqual([{ nama: 'TRESHOLD', nilai: '90' }]);
  });

  it('keeps the dialog open and names the problem when the input is invalid', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Tambah parameter' }));
    const dialog = await screen.findByRole('dialog', { name: 'Tambah parameter' });
    await paste('Nama parameter', 'NIK');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));
    expect(await within(dialog).findByText('Nama parameter sudah dipakai.')).toBeInTheDocument();
    await pickJenis('Regex');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan parameter' }));
    expect(within(dialog).getByText('Wajib diisi.')).toBeInTheDocument();
    expect(updateProvider).not.toHaveBeenCalled();
  });

  it('cancel leaves the list untouched', async () => {
    const updateProvider = await renderRules();
    await user.click(screen.getByRole('button', { name: 'Tambah parameter' }));
    const dialog = await screen.findByRole('dialog');
    await paste('Nama parameter', 'BARU');
    await user.click(within(dialog).getByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(await sentParameters(updateProvider)).toEqual(RULES.parameters);
  });
});
