import { describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import {
  ApiError,
  type ApiClient,
  type DownstreamPool,
  type KesehatanUpstreamPool,
  type PratinjauK20,
  type Provider,
  type UpstreamPool,
} from '../src/api/client';
import { RoleProvider } from '../src/features/common/RoleContext';
import { DownstreamFormScreen } from '../src/features/pool/DownstreamFormScreen';
import { UpstreamFormScreen } from '../src/features/pool/UpstreamFormScreen';
import { UpstreamListScreen } from '../src/features/pool/UpstreamListScreen';
import { renderWithI18n } from './render';

/** Rute multi akun (ADR-0014 D11): editor rute, galat 422, label kesehatan, K-20 dipindah. */
const user = userEvent.setup({ delay: null });

const PROVIDER_ID = '00000000-0000-4000-8000-0000000000a1';
const UP_ID = '00000000-0000-4000-8000-0000000000b1';
const UP2 = '00000000-0000-4000-8000-0000000000b2';
const DOWN_ID = '00000000-0000-4000-8000-0000000000c1';
const ALASAN_UJI = 'Menambah akun cadangan sesuai rencana.';

function upstream(overrides: Partial<UpstreamPool> = {}): UpstreamPool {
  return {
    upstream_pool_id: UP_ID,
    nama: 'upstream-contoh-a',
    provider_id: PROVIDER_ID,
    aktif: true,
    ambang_berdampingan: 4,
    batas_percobaan: 3,
    jeda_min: 200,
    jeda_maks: 800,
    jendela_kuota: 'bergulir_24j',
    kuota_harian: 500,
    margin_kuota: 0.05,
    porsi_sync: 0.1,
    rate_limit_per_jam: 60,
    reset_kuota_jam: 0,
    reset_kuota_zona: 'Asia/Jakarta',
    retry_backoff_base_detik: 2,
    retry_backoff_cap_detik: 60,
    retry_min_per_jam: 10,
    retry_rasio: 0.5,
    ...overrides,
  };
}

const DUA_AKUN = [upstream(), upstream({ upstream_pool_id: UP2, nama: 'upstream-contoh-b' })];

function rute(id: string, over: Record<string, unknown> = {}) {
  return {
    upstream_pool_id: id,
    prioritas_rute: 1,
    bobot: 1,
    aktif: true,
    alokasi_jenis: null,
    alokasi_nilai: null,
    sifat: null,
    boleh_pinjam: true,
    ...over,
  };
}

function satuRute(): DownstreamPool {
  return {
    downstream_pool_id: DOWN_ID,
    nama: 'pool-hilir-contoh',
    aktif: true,
    boleh_pinjam: false,
    prioritas: 1,
    ttl_antrean_detik: 86_400,
    upstream_pool_ids: [UP_ID],
    strategi_rute: 'urutan',
    rute: [
      rute(UP_ID, {
        alokasi_jenis: 'persen',
        alokasi_nilai: 25,
        sifat: 'reserved',
        boleh_pinjam: false,
      }),
    ],
    alokasi_jenis: 'persen',
    alokasi_nilai: 25,
    sifat: 'reserved',
  } as DownstreamPool;
}

function multiRute(): DownstreamPool {
  return {
    ...satuRute(),
    upstream_pool_ids: [UP_ID, UP2],
    strategi_rute: 'berbobot',
    rute: [rute(UP_ID, { bobot: 3 }), rute(UP2, { prioritas_rute: 2, bobot: 7 })],
    alokasi_jenis: null,
    alokasi_nilai: null,
    sifat: null,
    boleh_pinjam: true,
  } as DownstreamPool;
}

const SEHAT: KesehatanUpstreamPool = {
  keadaan: 'tertutup',
  alasan: null,
  gagal_beruntun: 0,
  sampai: null,
};

const PREVIEW: PratinjauK20 = {
  akan_cancelled: 7,
  akan_failed: 3,
  akan_dipindah: 4,
  dihitung_pada: '2026-11-03T07:30:00.000Z',
  dipakai_oleh_downstream_pool_count: 1,
  upstream_aktif_terakhir_untuk: null,
};

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listProviders: vi
      .fn()
      .mockResolvedValue([{ provider_id: PROVIDER_ID, nama: 'provider-contoh-a' }] as Provider[]),
    upstreamPools: vi.fn().mockResolvedValue(DUA_AKUN),
    getUpstreamPool: vi.fn().mockResolvedValue(upstream()),
    updateUpstreamPool: vi.fn(),
    getUpstreamPoolKesehatan: vi.fn().mockResolvedValue(SEHAT),
    pratinjauNonaktifUpstreamPool: vi.fn().mockResolvedValue(PREVIEW),
    nonaktifkanUpstreamPool: vi.fn().mockResolvedValue({
      dilakukan_pada: '2026-11-03T07:31:00.000Z',
      jumlah_cancelled: 7,
      jumlah_failed: 3,
      jumlah_dipindah: 4,
    }),
    getDownstreamPool: vi.fn().mockResolvedValue(satuRute()),
    createDownstreamPool: vi.fn(),
    updateDownstreamPool: vi.fn(),
    ...overrides,
  } as unknown as ApiClient;
}

function asAdmin(ui: ReactNode) {
  return renderWithI18n(<RoleProvider current="platform_admin">{ui}</RoleProvider>);
}

function inForm() {
  return within(document.querySelector('form') as HTMLElement);
}

async function isi(label: string, text: string) {
  const field = screen.getByLabelText(label);
  await user.clear(field);
  await user.click(field);
  await user.paste(text);
}

async function editPool(pool: DownstreamPool, overrides: Partial<ApiClient> = {}) {
  const client = stubClient({
    getDownstreamPool: vi.fn().mockResolvedValue(pool),
    ...overrides,
  });
  asAdmin(<DownstreamFormScreen client={client} poolId={DOWN_ID} />);
  await screen.findByRole('heading', { name: 'Ubah downstream pool pool-hilir-contoh' });
  return client;
}

describe('S07 route editor (ADR-0014)', () => {
  it('never collapses a multi-route pool on edit: sends rute[] and strategi_rute, no allocation', async () => {
    const updateDownstreamPool = vi.fn().mockResolvedValue(multiRute());
    await editPool(multiRute(), { updateDownstreamPool });
    expect(screen.getByLabelText('Bobot akun 1')).toHaveValue('3');
    expect(screen.getByLabelText('Bobot akun 2')).toHaveValue('7');
    expect(screen.queryByLabelText('Persen kuota efektif (0,01 sampai 100)')).toBeNull();
    expect(
      screen.getByText(/Alokasi anggaran hanya tersedia untuk pool dengan satu akun/),
    ).toBeVisible();
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    await waitFor(() => expect(updateDownstreamPool).toHaveBeenCalledTimes(1));
    const body = updateDownstreamPool.mock.calls[0]?.[1] as Record<string, unknown>;
    expect(body).not.toHaveProperty('upstream_pool_ids');
    expect(body.strategi_rute).toBe('berbobot');
    expect(body.rute).toEqual([
      rute(UP_ID, { bobot: 3 }),
      rute(UP2, { prioritas_rute: 2, bobot: 7 }),
    ]);
  });

  it('hides the strategy for one route and shows it from two routes', async () => {
    asAdmin(<DownstreamFormScreen client={stubClient()} />);
    await screen.findByRole('heading', { name: 'Tambah downstream pool' });
    expect(screen.queryByText('Strategi pemilihan akun')).toBeNull();
    expect(screen.queryByRole('button', { name: /Hapus akun/ })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    expect(screen.getByText('Strategi pemilihan akun')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Hapus akun 2' })).toBeVisible();
    // Default strategy is urutan: priority column, no weight column.
    expect(screen.getByLabelText('Prioritas akun 2')).toHaveValue('2');
    expect(screen.queryByLabelText('Bobot akun 1')).toBeNull();
    await user.click(screen.getByRole('button', { name: /Strategi pemilihan akun/ }));
    await user.click(await screen.findByRole('option', { name: 'Berbobot' }));
    expect(screen.getByLabelText('Bobot akun 1')).toBeVisible();
    expect(screen.queryByLabelText('Prioritas akun 1')).toBeNull();
    await user.click(screen.getByRole('button', { name: /Strategi pemilihan akun/ }));
    await user.click(await screen.findByRole('option', { name: 'Bergiliran (round robin)' }));
    expect(screen.queryByLabelText('Bobot akun 1')).toBeNull();
    expect(screen.queryByLabelText('Prioritas akun 1')).toBeNull();
    // Back to one route: the strategy select goes away again.
    await user.click(screen.getByRole('button', { name: 'Hapus akun 2' }));
    expect(screen.queryByText('Strategi pemilihan akun')).toBeNull();
  });

  it('adds up to 10 routes and then disables the add button', async () => {
    asAdmin(<DownstreamFormScreen client={stubClient()} />);
    await screen.findByRole('heading', { name: 'Tambah downstream pool' });
    const tambah = screen.getByRole('button', { name: 'Tambah akun' });
    for (let i = 0; i < 9; i += 1) await user.click(tambah);
    expect(screen.getByRole('button', { name: 'Hapus akun 10' })).toBeVisible();
    expect(tambah).toBeDisabled();
    expect(screen.getByText('Maksimal 10 akun per pool.')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Hapus akun 10' }));
    expect(tambah).toBeEnabled();
  });

  it('drops the allocation of the first account when a second one is added, and says so', async () => {
    const updateDownstreamPool = vi.fn().mockResolvedValue(multiRute());
    await editPool(satuRute(), { updateDownstreamPool });
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    expect(
      screen.getByText('Alokasi yang sudah diisi pada akun pertama dihapus saat Anda menyimpan.'),
    ).toBeVisible();
    await user.click(screen.getByRole('button', { name: /Akun 2/ }));
    await user.click(await screen.findByRole('option', { name: /upstream-contoh-b/ }));
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    await waitFor(() => expect(updateDownstreamPool).toHaveBeenCalledTimes(1));
    const body = updateDownstreamPool.mock.calls[0]?.[1] as { rute: Record<string, unknown>[] };
    expect(body.rute).toHaveLength(2);
    for (const r of body.rute) {
      expect(r).toMatchObject({ alokasi_jenis: null, alokasi_nilai: null, boleh_pinjam: true });
    }
  });

  it('blocks an all-inactive pool before calling the server', async () => {
    const updateDownstreamPool = vi.fn();
    await editPool(multiRute(), { updateDownstreamPool });
    await user.click(screen.getByRole('switch', { name: 'Akun 1 aktif di pool ini' }));
    await user.click(screen.getByRole('switch', { name: 'Akun 2 aktif di pool ini' }));
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(await screen.findByText('Minimal satu akun harus aktif.')).toBeVisible();
    expect(updateDownstreamPool).not.toHaveBeenCalled();
  });

  it('blocks the same account twice before calling the server', async () => {
    const updateDownstreamPool = vi.fn();
    asAdmin(<DownstreamFormScreen client={stubClient({ updateDownstreamPool })} />);
    await screen.findByRole('heading', { name: 'Tambah downstream pool' });
    await user.click(screen.getByLabelText('Nama'));
    await user.paste('pool-baru');
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    for (const nomor of [1, 2]) {
      await user.click(screen.getByRole('button', { name: new RegExp(`Akun ${nomor}`) }));
      await user.click(await screen.findByRole('option', { name: /upstream-contoh-a/ }));
    }
    await user.click(screen.getByRole('button', { name: 'Simpan downstream pool' }));
    expect(await screen.findByText('Akun ini sudah dipilih di baris lain.')).toBeVisible();
    expect(updateDownstreamPool).not.toHaveBeenCalled();
  });

  const item = (loc: (string | number)[], type: string, ctx?: Record<string, unknown>) => ({
    loc,
    type,
    msg: `${loc.join('.')}: ${type}`,
    ...(ctx ? { ctx } : {}),
  });
  const providerSama = 'Semua akun dalam satu pool harus dari provider yang sama.';
  it.each([
    [
      'invalid_count',
      item(['rute'], 'invalid_count', { limit: 10 }),
      'Jumlah akun harus 1 sampai 10.',
      'rute',
    ],
    [
      'repeated',
      item(['rute', 1, 'upstream_pool_id'], 'repeated'),
      'Akun ini sudah dipilih di baris lain.',
      'rute-1-upstream_pool_id',
    ],
    [
      'does_not_exist',
      item(['rute', 1, 'upstream_pool_id'], 'does_not_exist'),
      'Akun ini tidak ditemukan. Pilih akun lain.',
      'rute-1-upstream_pool_id',
    ],
    [
      'provider_mismatch on a row',
      item(['rute', 1, 'upstream_pool_id'], 'provider_mismatch'),
      providerSama,
      'rute-1-upstream_pool_id',
    ],
    ['provider_mismatch on the list', item(['rute'], 'provider_mismatch'), providerSama, 'rute'],
    [
      'at_least_one_active',
      item(['rute'], 'at_least_one_active'),
      'Minimal satu akun harus aktif.',
      'rute',
    ],
    [
      'out_of_range bobot',
      item(['rute', 0, 'bobot'], 'out_of_range'),
      'Harus antara 1 dan 1000.',
      'rute-0-bobot',
    ],
    [
      'not_allowed',
      item(['rute', 1, 'boleh_pinjam'], 'not_allowed'),
      'Isian ini tidak boleh dipakai di sini.',
      'rute-1-boleh_pinjam',
    ],
    [
      'allocation_exceeded',
      item(['rute', 1, 'alokasi_nilai'], 'allocation_exceeded', { limit: 5 }),
      'Total alokasi melebihi kuota efektif sebanyak 5 request.',
      'rute-1-alokasi',
    ],
  ])('maps the 422 type %s to the row or field', async (_name, error, text, target) => {
    const updateDownstreamPool = vi
      .fn()
      .mockRejectedValue(
        new ApiError(422, { status: 422, code: 'validation_error', errors: [error] }),
      );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    const message = await screen.findByText(text);
    expect(message).toBeVisible();
    // The message sits inside the row (or list) it belongs to, not just somewhere on the page.
    expect(message.closest(`[data-field="${target}"]`)).not.toBeNull();
    expect(screen.getByText('1 isian perlu diperbaiki.')).toBeVisible();
    expect(screen.queryByText(/isian lain yang tidak ada/)).toBeNull();
  });

  it('maps out_of_range of the priority to its row when the strategy is urutan', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [item(['rute', 0, 'prioritas_rute'], 'out_of_range')],
      }),
    );
    await editPool({ ...multiRute(), strategi_rute: 'urutan' }, { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(await screen.findByText('Harus antara 1 dan 100.')).toBeVisible();
    expect(screen.getByLabelText('Prioritas akun 1')).toBeInvalid();
  });

  it('shows the three allocation members of one multi-route refusal as one error', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: ['alokasi_jenis', 'alokasi_nilai', 'sifat'].map((f) =>
          item(['rute', 0, f], 'multi_route_allocation_unsupported'),
        ),
      }),
    );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(
      await screen.findByText(
        'Alokasi anggaran belum didukung untuk pool dengan dua akun atau lebih.',
      ),
    ).toBeVisible();
    expect(screen.getByText('1 isian perlu diperbaiki.')).toBeVisible();
  });

  it('puts provider_mismatch on the account field when a second provider is added', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [item(['rute', 1, 'upstream_pool_id'], 'provider_mismatch')],
      }),
    );
    await editPool(satuRute(), { updateDownstreamPool });
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    await user.click(screen.getByRole('button', { name: /Akun 2/ }));
    await user.click(await screen.findByRole('option', { name: /upstream-contoh-b/ }));
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    const message = await screen.findByText(providerSama);
    expect(message.closest('[data-field="rute-1-upstream_pool_id"]')).not.toBeNull();
  });
});

describe('account health label (ADR-0014 D3)', () => {
  const FUTURE = '2099-01-01T00:00:00.000Z';
  async function formWith(kesehatan: KesehatanUpstreamPool | Error) {
    const getUpstreamPoolKesehatan =
      kesehatan instanceof Error
        ? vi.fn().mockRejectedValue(kesehatan)
        : vi.fn().mockResolvedValue(kesehatan);
    asAdmin(
      <UpstreamFormScreen client={stubClient({ getUpstreamPoolKesehatan })} poolId={UP_ID} />,
    );
    await screen.findByRole('heading', { name: 'Upstream pool · upstream-contoh-a' });
  }

  it('shows healthy', async () => {
    await formWith(SEHAT);
    expect(await screen.findByText('Sehat')).toBeVisible();
    expect(screen.getByText('Akun menerima request seperti biasa.')).toBeVisible();
  });

  it('shows resting until a future time with the reason', async () => {
    await formWith({
      keadaan: 'istirahat',
      alasan: 'rate_limit',
      gagal_beruntun: 0,
      sampai: FUTURE,
    });
    expect(await screen.findByText(/^Istirahat sampai /)).toBeVisible();
    expect(
      screen.getByText('Penyebab terakhir: provider membalas 429 (rate limit).'),
    ).toBeVisible();
  });

  it('shows an expired rest as over, not as a future time', async () => {
    await formWith({
      keadaan: 'istirahat',
      alasan: 'kuota_provider',
      gagal_beruntun: 0,
      sampai: '2020-01-01T00:00:00.000Z',
    });
    expect(await screen.findByText('Istirahat selesai')).toBeVisible();
  });

  it('shows open with the reason', async () => {
    await formWith({ keadaan: 'terbuka', alasan: 'auth', gagal_beruntun: 0, sampai: FUTURE });
    expect(await screen.findByText(/^Terbuka sampai /)).toBeVisible();
    expect(screen.getByText(/provider menolak autentikasi/)).toBeVisible();
  });

  it('shows half open', async () => {
    await formWith({ keadaan: 'setengah_terbuka', alasan: null, gagal_beruntun: 0, sampai: null });
    expect(await screen.findByText('Setengah terbuka')).toBeVisible();
  });

  it('falls back to "tidak tersedia" on a 503 and keeps the form usable', async () => {
    await formWith(new ApiError(503, { status: 503, code: 'service_unavailable' }));
    expect(await screen.findByText('Status tidak tersedia')).toBeVisible();
    expect(inForm().getByRole('button', { name: 'Simpan' })).toBeEnabled();
  });

  it('degrades per row in the list', async () => {
    const getUpstreamPoolKesehatan = vi.fn((id: string) =>
      id === UP2
        ? Promise.reject(new ApiError(503, { status: 503, code: 'service_unavailable' }))
        : Promise.resolve(SEHAT),
    );
    asAdmin(
      <UpstreamListScreen
        client={stubClient({
          getUpstreamPoolKesehatan:
            getUpstreamPoolKesehatan as unknown as ApiClient['getUpstreamPoolKesehatan'],
        })}
      />,
    );
    expect(await screen.findByText('Sehat')).toBeVisible();
    expect(await screen.findByText('Status tidak tersedia')).toBeVisible();
    expect(screen.getByText('upstream-contoh-b')).toBeVisible();
  });
});

describe('upstream account name', () => {
  it('maps a duplicate name to the name field and sends the new name', async () => {
    const updateUpstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [{ loc: ['nama'], type: 'already_exists', msg: 'nama: already_exists' }],
      }),
    );
    asAdmin(<UpstreamFormScreen client={stubClient({ updateUpstreamPool })} poolId={UP_ID} />);
    await screen.findByRole('heading', { name: 'Upstream pool · upstream-contoh-a' });
    await isi('Nama akun', 'akun-lain');
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(inForm().getByRole('button', { name: 'Simpan' }));
    expect(await screen.findByText('Nama ini sudah dipakai akun lain.')).toBeVisible();
    expect(screen.getByLabelText('Nama akun')).toBeInvalid();
    expect(updateUpstreamPool).toHaveBeenCalledWith(
      UP_ID,
      expect.objectContaining({ nama: 'akun-lain' }),
    );
  });
});

describe('K-20 dialog of an upstream pool with moved requests', () => {
  it('shows the moved count and says requests go to another active account', async () => {
    const client = stubClient();
    asAdmin(<UpstreamListScreen client={client} />);
    await user.click(
      await screen.findByRole('button', { name: 'Nonaktifkan upstream pool upstream-contoh-a' }),
    );
    const dialog = await screen.findByRole('dialog', { name: 'Nonaktifkan upstream pool?' });
    expect(
      await within(dialog).findByText(
        '4 request yang sudah diteruskan ke pool ini atau menunggu di sana akan dipindah ke akun aktif lain pada downstream pool yang sama. Request ini tidak dibatalkan dan tetap diproses.',
      ),
    ).toBeVisible();
    await user.click(within(dialog).getByLabelText('Alasan penonaktifan'));
    await user.paste(ALASAN_UJI);
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan pool' }));
    expect(
      await screen.findByText(
        'Upstream pool upstream-contoh-a dinonaktifkan: 7 dibatalkan, 3 digagalkan, 4 dipindahkan ke akun lain.',
      ),
    ).toBeVisible();
  });
});

describe('route editor behaviour (review findings)', () => {
  it('sends 1 for a hidden priority or weight that is out of range', async () => {
    const updateDownstreamPool = vi.fn().mockResolvedValue(multiRute());
    await editPool({ ...multiRute(), strategi_rute: 'round_robin' }, { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    await waitFor(() => expect(updateDownstreamPool).toHaveBeenCalledTimes(1));
    // Priorities 1 and 2 and weights 3 and 7 are valid and stay as they were.
    const { ruteKeBody, emptyRute } = await import('../src/features/pool/ruteDraft');
    const kotor = { ...emptyRute(), upstream_pool_id: UP_ID, prioritas_rute: '500', bobot: '0' };
    expect(ruteKeBody(kotor, 2)).toMatchObject({ prioritas_rute: 1, bobot: 1 });
    expect(ruteKeBody({ ...kotor, prioritas_rute: '7', bobot: '9' }, 2)).toMatchObject({
      prioritas_rute: 7,
      bobot: 9,
    });
  });

  it('clears the minimum-one-active error when a switch is toggled', async () => {
    await editPool(multiRute());
    await user.click(screen.getByRole('switch', { name: 'Akun 1 aktif di pool ini' }));
    await user.click(screen.getByRole('switch', { name: 'Akun 2 aktif di pool ini' }));
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(await screen.findByText('Minimal satu akun harus aktif.')).toBeVisible();
    await user.click(screen.getByRole('switch', { name: 'Akun 1 aktif di pool ini' }));
    expect(screen.queryByText('Minimal satu akun harus aktif.')).toBeNull();
  });

  it('drops the error of a column that a strategy switch hides', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [
          { loc: ['rute', 0, 'bobot'], type: 'out_of_range', msg: 'rute.0.bobot: out_of_range' },
        ],
      }),
    );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(await screen.findByText('Harus antara 1 dan 1000.')).toBeVisible();
    await user.click(screen.getByRole('button', { name: /Strategi pemilihan akun/ }));
    await user.click(await screen.findByRole('option', { name: 'Bergiliran (round robin)' }));
    expect(screen.queryByText('Harus antara 1 dan 1000.')).toBeNull();
    expect(screen.queryByText(/isian perlu diperbaiki/)).toBeNull();
  });

  it('clears a duplicate error on every row once an account is chosen again', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [
          {
            loc: ['rute', 1, 'upstream_pool_id'],
            type: 'repeated',
            msg: 'rute.1.upstream_pool_id: repeated',
          },
        ],
      }),
    );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    expect(await screen.findByText('Akun ini sudah dipilih di baris lain.')).toBeVisible();
    // Changing the account of row 1 (not the row that carries the error) clears it too.
    await user.click(screen.getByRole('button', { name: /Akun 1/ }));
    await user.click(await screen.findByRole('option', { name: /upstream-contoh-b/ }));
    expect(screen.queryByText('Akun ini sudah dipilih di baris lain.')).toBeNull();
  });

  it('shows strategy and allocation-type errors on their own selects', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [{ loc: ['strategi_rute'], type: 'enum', msg: 'strategi_rute: enum' }],
      }),
    );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    const message = await screen.findByText('Server menolak nilai ini.');
    expect(message.closest('[data-field="strategi"]')).not.toBeNull();
  });

  it('shows an allocation-type error on a single-route pool next to its select', async () => {
    const updateDownstreamPool = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [{ loc: ['rute', 0, 'alokasi_jenis'], type: 'enum', msg: 'x: enum' }],
      }),
    );
    await editPool(satuRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    const message = await screen.findByText('Server menolak nilai ini.');
    expect(message.closest('[data-field="jenis"]')).not.toBeNull();
  });

  it('disables the row controls while saving', async () => {
    let selesai: (v: DownstreamPool) => void = () => undefined;
    const updateDownstreamPool = vi.fn().mockReturnValue(
      new Promise<DownstreamPool>((resolve) => {
        selesai = resolve;
      }),
    );
    await editPool(multiRute(), { updateDownstreamPool });
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    await waitFor(() => expect(updateDownstreamPool).toHaveBeenCalled());
    expect(screen.getByRole('button', { name: 'Tambah akun' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Hapus akun 2' })).toBeDisabled();
    expect(screen.getByLabelText('Bobot akun 1')).toBeDisabled();
    expect(screen.getByRole('switch', { name: 'Akun 1 aktif di pool ini' })).toBeDisabled();
    selesai(multiRute());
    await waitFor(() => expect(screen.getByRole('button', { name: 'Tambah akun' })).toBeEnabled());
  });

  it('moves focus to the new row on add and to the previous row on remove', async () => {
    asAdmin(<DownstreamFormScreen client={stubClient()} />);
    await screen.findByRole('heading', { name: 'Tambah downstream pool' });
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /Akun 2/ })).toHaveFocus());
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /Akun 3/ })).toHaveFocus());
    await user.click(screen.getByRole('button', { name: 'Hapus akun 3' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /Akun 2/ })).toHaveFocus());
  });

  it('keeps each row typed value with its row when an earlier row is removed', async () => {
    asAdmin(<DownstreamFormScreen client={stubClient()} />);
    await screen.findByRole('heading', { name: 'Tambah downstream pool' });
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    await user.click(screen.getByRole('button', { name: 'Tambah akun' }));
    await isi('Prioritas akun 3', '42');
    await user.click(screen.getByRole('button', { name: 'Hapus akun 1' }));
    expect(screen.getByLabelText('Prioritas akun 2')).toHaveValue('42');
  });

  it('focuses the list error target when the list itself is invalid', async () => {
    await editPool(multiRute());
    await user.click(screen.getByRole('switch', { name: 'Akun 1 aktif di pool ini' }));
    await user.click(screen.getByRole('switch', { name: 'Akun 2 aktif di pool ini' }));
    await isi('Alasan perubahan', ALASAN_UJI);
    await user.click(screen.getByRole('button', { name: 'Simpan perubahan' }));
    await screen.findByText('Minimal satu akun harus aktif.');
    await waitFor(() => expect(document.activeElement?.getAttribute('data-field')).toBe('rute'));
  });
});
