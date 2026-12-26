import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import {
  ApiError,
  type ApiClient,
  type Client,
  type DownstreamPool,
  type Endpoint,
  type Provider,
} from '../src/api/client';
import { ClientDetailScreen } from '../src/features/client/ClientDetailScreen';
import { dicabut, perluKonfirmasi, samaSet } from '../src/features/client/endpointAssignment';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import { renderWithI18n } from './render';

/** Penugasan endpoint di detail client (platform admin). Semua data sintetis. */
const user = userEvent.setup({ delay: null });

const CLIENT_ID = '00000000-0000-4000-8000-0000000000c1';
const EP_A = '00000000-0000-4000-8000-0000000000e1';
const EP_B = '00000000-0000-4000-8000-0000000000e2';
const EP_C = '00000000-0000-4000-8000-0000000000e3';
const PROV_A = '00000000-0000-4000-8000-0000000000a1';
const PROV_B = '00000000-0000-4000-8000-0000000000a2';
const PROV_C = '00000000-0000-4000-8000-0000000000a3';
const POOL_A = '00000000-0000-4000-8000-0000000000b1';

const CLIENT: Client = {
  client_id: CLIENT_ID,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
};

const endpoint = (id: string, provider: string, nama: string, aktif = true): Endpoint =>
  ({
    endpoint_id: id,
    nama,
    provider_id: provider,
    downstream_pool_id: POOL_A,
    aktif,
    config_schema_version: 1,
    endpoint_config_version: 1,
    log_mode: 'metadata_only',
    metadata_fields: [],
    parameter_literal: {},
  }) as unknown as Endpoint;

const ENDPOINTS = [
  endpoint(EP_A, PROV_A, 'Verifikasi NIK MPM'),
  endpoint(EP_B, PROV_B, 'Verifikasi NIK LKS'),
  endpoint(EP_C, PROV_C, 'Verifikasi NIK SIPHR', false),
];
const PROVIDERS = [
  { provider_id: PROV_A, nama: 'Dukcapil Contoh' },
  { provider_id: PROV_B, nama: 'Provider Contoh B' },
  { provider_id: PROV_C, nama: 'Provider Contoh C' },
] as unknown as Provider[];
const POOLS = [{ downstream_pool_id: POOL_A, nama: 'Pool Contoh' }] as unknown as DownstreamPool[];

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getClient: vi.fn().mockResolvedValue(CLIENT),
    getClientEndpoints: vi.fn().mockResolvedValue({ endpoint_ids: [EP_A, EP_B] }),
    setClientEndpoints: vi.fn().mockResolvedValue(CLIENT),
    listEndpoints: vi.fn().mockResolvedValue(ENDPOINTS),
    listProviders: vi.fn().mockResolvedValue(PROVIDERS),
    listDownstreamPools: vi.fn().mockResolvedValue(POOLS),
    ...overrides,
  } as unknown as ApiClient;
}

function asRole(role: AdminRole | null, ui: ReactNode) {
  return renderWithI18n(<RoleProvider current={role}>{ui}</RoleProvider>);
}

const renderAdmin = (client: ApiClient) =>
  asRole('platform_admin', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);

const box = (name: RegExp | string) => screen.findByRole('checkbox', { name });

afterEach(cleanup);

describe('logika konfirmasi penugasan', () => {
  const set = (...ids: string[]) => new Set(ids);

  it('mengosongkan set yang berisi meminta konfirmasi "kosong"', () => {
    expect(perluKonfirmasi(set(EP_A), set())).toBe('kosong');
  });
  it('mencabut sebagian meminta konfirmasi "cabut"', () => {
    expect(perluKonfirmasi(set(EP_A, EP_B), set(EP_A))).toBe('cabut');
    expect(perluKonfirmasi(set(EP_A), set(EP_B))).toBe('cabut');
  });
  it('hanya menambah, atau tidak berubah, tidak perlu konfirmasi', () => {
    expect(perluKonfirmasi(set(EP_A), set(EP_A, EP_B))).toBeNull();
    expect(perluKonfirmasi(set(EP_A), set(EP_A))).toBeNull();
    expect(perluKonfirmasi(set(), set())).toBeNull();
    expect(perluKonfirmasi(set(), set(EP_A))).toBeNull();
  });
  it('membandingkan set tanpa memedulikan urutan', () => {
    expect(samaSet(set(EP_A, EP_B), set(EP_B, EP_A))).toBe(true);
    expect(samaSet(set(EP_A), set(EP_B))).toBe(false);
    expect(dicabut(set(EP_B, EP_A), set(EP_B))).toEqual([EP_A]);
  });
});

describe('panel "Endpoint yang bisa diakses"', () => {
  it('memuat penugasan sekarang dan menandai kotak centang yang sesuai', async () => {
    const client = stubClient();
    renderAdmin(client);

    expect(await box(/Verifikasi NIK MPM/)).toBeChecked();
    expect(screen.getByRole('checkbox', { name: /Verifikasi NIK LKS/ })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: /Verifikasi NIK SIPHR/ })).not.toBeChecked();
    expect(client.getClientEndpoints).toHaveBeenCalledWith(CLIENT_ID, expect.anything());
    expect(screen.getByText('2 dari 3 endpoint dipilih')).toBeInTheDocument();
    // Nama pool dan status tampil tanpa panggilan baru.
    expect(screen.getAllByText('Downstream pool: Pool Contoh')).toHaveLength(3);
    expect(screen.getByRole('button', { name: 'Simpan endpoint' })).toBeDisabled();
    expect(screen.queryByText('Belum disimpan')).toBeNull();
  });

  it('menampilkan penanda belum disimpan dan mengirim set lengkap saat hanya menambah', async () => {
    const client = stubClient();
    renderAdmin(client);
    await user.click(await box(/Verifikasi NIK SIPHR/));

    expect(screen.getByText('Belum disimpan')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    // Tambah saja tidak mencabut apa pun: langsung simpan, tanpa dialog.
    await waitFor(() =>
      expect(client.setClientEndpoints).toHaveBeenCalledWith(CLIENT_ID, {
        endpoint_ids: [EP_A, EP_B, EP_C],
      }),
    );
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(await screen.findByText('Endpoint client tersimpan.')).toBeInTheDocument();
    expect(screen.queryByText('Belum disimpan')).toBeNull();
  });

  it('step-up MFA: 403 mfa_diperlukan pada simpan membuka dialog kode, lalu menyimpan sekali lagi', async () => {
    const setClientEndpoints = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(403, { status: 403, code: 'mfa_required' }))
      .mockResolvedValue(CLIENT);
    const verifikasiMfaSesi = vi.fn().mockResolvedValue(undefined);
    renderAdmin(stubClient({ setClientEndpoints, verifikasiMfaSesi }));
    await user.click(await box(/Verifikasi NIK SIPHR/));
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    const dialog = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(dialog).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));

    await waitFor(() => expect(setClientEndpoints).toHaveBeenCalledTimes(2));
    expect(verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '123456' });
    expect(await screen.findByText('Endpoint client tersimpan.')).toBeInTheDocument();
  });

  it('meminta konfirmasi dengan dampaknya saat satu endpoint dicabut', async () => {
    const client = stubClient();
    renderAdmin(client);
    await user.click(await box(/Verifikasi NIK LKS/));
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    const dialog = within(await screen.findByRole('dialog'));
    expect(dialog.getByText('Akses ke 1 endpoint akan dicabut.')).toBeInTheDocument();
    expect(dialog.getByRole('list', { name: 'Endpoint yang dicabut' })).toHaveTextContent(
      'Verifikasi NIK LKS',
    );
    expect(client.setClientEndpoints).not.toHaveBeenCalled();

    await user.click(dialog.getByRole('button', { name: 'Simpan dan cabut akses' }));
    await waitFor(() =>
      expect(client.setClientEndpoints).toHaveBeenCalledWith(CLIENT_ID, { endpoint_ids: [EP_A] }),
    );
  });

  it('meminta konfirmasi 404-untuk-semua saat set dikosongkan, dan Batal tidak mengirim', async () => {
    const client = stubClient();
    renderAdmin(client);
    await user.click(await box(/Verifikasi NIK MPM/));
    await user.click(screen.getByRole('checkbox', { name: /Verifikasi NIK LKS/ }));
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    const dialog = within(await screen.findByRole('dialog'));
    expect(
      dialog.getByText('Client ini akan menerima 404 dari semua endpoint.'),
    ).toBeInTheDocument();
    await user.click(dialog.getByRole('button', { name: 'Batal' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(client.setClientEndpoints).not.toHaveBeenCalled();
    // Pilihan tetap, jadi admin bisa memperbaikinya.
    expect(screen.getByRole('checkbox', { name: /Verifikasi NIK MPM/ })).not.toBeChecked();

    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));
    await user.click(
      within(await screen.findByRole('dialog')).getByRole('button', {
        name: 'Simpan dan cabut akses',
      }),
    );
    await waitFor(() =>
      expect(client.setClientEndpoints).toHaveBeenCalledWith(CLIENT_ID, { endpoint_ids: [] }),
    );
  });

  it('memetakan galat server ke InlineAlert lewat kode problem+json', async () => {
    const client = stubClient({
      setClientEndpoints: vi
        .fn()
        .mockRejectedValue(new ApiError(403, { status: 403, code: 'forbidden' })),
    });
    renderAdmin(client);
    await user.click(await box(/Verifikasi NIK SIPHR/));
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    const alert = await screen.findByText('Akses tidak diizinkan');
    expect(alert.closest('[role="alert"]')).toHaveAttribute('aria-live', 'assertive');
    // Gagal simpan: tetap dirty, pilihan tidak hilang.
    expect(screen.getByText('Belum disimpan')).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: /Verifikasi NIK SIPHR/ })).toBeChecked();
  });

  it('a 422 for a stale endpoint id is not worded as a connection problem', async () => {
    const client = stubClient({
      setClientEndpoints: vi.fn().mockRejectedValue(
        new ApiError(422, {
          status: 422,
          code: 'validation_error',
          errors: [
            { loc: ['endpoint_ids', 0], type: 'not_found', msg: 'endpoint_ids.0: not_found' },
          ],
        }),
      ),
    });
    renderAdmin(client);
    await user.click(await box(/Verifikasi NIK SIPHR/));
    await user.click(screen.getByRole('button', { name: 'Simpan endpoint' }));

    const alert = await screen.findByText(
      'Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.',
    );
    expect(alert.closest('[role="alert"]')).toHaveAttribute('aria-live', 'assertive');
    expect(screen.queryByText(/Periksa koneksi/)).not.toBeInTheDocument();
    expect(screen.getByText('Belum disimpan')).toBeInTheDocument();
  });

  it('Batalkan perubahan mengembalikan pilihan ke penugasan tersimpan', async () => {
    renderAdmin(stubClient());
    await user.click(await box(/Verifikasi NIK SIPHR/));
    await user.click(screen.getByRole('button', { name: 'Batalkan perubahan' }));
    expect(screen.getByRole('checkbox', { name: /Verifikasi NIK SIPHR/ })).not.toBeChecked();
    expect(screen.queryByText('Belum disimpan')).toBeNull();
  });

  it('menampilkan keadaan kosong dengan tautan ke menu Endpoint', async () => {
    renderAdmin(
      stubClient({
        listEndpoints: vi.fn().mockResolvedValue([]),
        getClientEndpoints: vi.fn().mockResolvedValue({ endpoint_ids: [] }),
      }),
    );
    expect(await screen.findByText('Belum ada endpoint')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Buka menu Endpoint' })).toHaveAttribute(
      'href',
      '/endpoint',
    );
    expect(screen.queryByRole('button', { name: 'Simpan endpoint' })).toBeNull();
  });

  it('menampilkan kerangka saat memuat dan Coba lagi saat gagal', async () => {
    const getClientEndpoints = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network'))
      .mockResolvedValueOnce({ endpoint_ids: [EP_A] });
    renderAdmin(stubClient({ getClientEndpoints }));
    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await box(/Verifikasi NIK MPM/)).toBeChecked();
  });

  it('tidak tampil dan tidak memanggil API untuk client_owner', async () => {
    const client = stubClient();
    asRole('client_owner', <ClientDetailScreen clientId={CLIENT_ID} client={client} />);
    expect(await screen.findByText('20 burst, isi ulang 1 per detik')).toBeInTheDocument();
    expect(screen.queryByText('Endpoint yang bisa diakses')).toBeNull();
    expect(client.getClientEndpoints).not.toHaveBeenCalled();
    expect(client.listEndpoints).not.toHaveBeenCalled();
  });
});
