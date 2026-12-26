import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { parseDate } from '@internationalized/date';
import {
  api,
  ApiError,
  type ApiClient,
  type ArsipRestoreItem,
  type ArsipRestorePage,
  type LogPage,
  type ValidasiErrorAdmin,
} from '../src/api/client';
import { navGroupsFor } from '../src/app/nav';
import { ScreenForPath } from '../src/app/routes';
import { ArsipRestoreScreen } from '../src/features/auditor/ArsipRestoreScreen';
import { NikSearchScreen } from '../src/features/auditor/NikSearchScreen';
import {
  arsipHref,
  checkRentang,
  nikValid,
  parsePrefill,
  type ArsipPrefill,
} from '../src/features/auditor/arsipForm';
import { POLL_MS } from '../src/features/auditor/useArsipDaftar';
import { OPERASI_MFA_SEGAR } from '../src/features/auth/useMfaSegar';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import { renderWithI18n } from './render';

const NIK = '3175000000000001';
const PROVIDER = '123e4567-e89b-12d3-a456-426614174000';
const PROVIDER_NAMA = 'Dukcapil Contoh';
const PROVIDER_LAIN = '223e4567-e89b-12d3-a456-426614174001';
const PROVIDERS = {
  baris: [
    { provider_id: PROVIDER_LAIN, nama: 'Alpha Contoh' },
    { provider_id: PROVIDER, nama: PROVIDER_NAMA },
  ],
};
const ALASAN = 'Audit aduan W-2026-07';

function item(over: Partial<ArsipRestoreItem> = {}): ArsipRestoreItem {
  return {
    restore_id: '0194f2a0-0000-7000-8000-000000000001',
    provider_id: PROVIDER,
    dari: '2026-08-01',
    sampai: '2026-08-03',
    status: 'antre',
    diminta_at: '2026-11-18T03:00:00Z',
    ...over,
  };
}

function page(baris: ArsipRestoreItem[], kursor?: string): ArsipRestorePage {
  return { baris, ...(kursor ? { kursor } : {}) };
}

function problem(status: number, kode: string, errors?: ValidasiErrorAdmin[]) {
  return new ApiError(status, { status, code: kode, ...(errors ? { errors } : {}) });
}

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    createArsipRestore: vi
      .fn()
      .mockResolvedValue({ restore_id: '0194f2a0-0000-7000-8000-000000000009', status: 'antre' }),
    listArsipRestore: vi.fn().mockResolvedValue(page([])),
    listProvidersAuditor: vi.fn().mockResolvedValue(PROVIDERS),
    verifikasiMfaSesi: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

function renderScreen(
  client: ApiClient,
  prefill?: ArsipPrefill,
  role: AdminRole | null = 'auditor',
) {
  return renderWithI18n(
    <RoleProvider current={role}>
      <ArsipRestoreScreen client={client} {...(prefill ? { prefill } : {})} />
    </RoleProvider>,
  );
}

const user = userEvent.setup({ delay: null });

async function paste(label: string, value: string) {
  await user.click(screen.getByLabelText(label));
  await user.paste(value);
}

/** The provider field is a select over `listProvidersAuditor`: open it and take the option by name. */
async function pilihProvider(nama: string) {
  await user.click(await screen.findByRole('button', { name: /Pilih provider|Provider/ }));
  await user.click(await screen.findByRole('option', { name: nama }));
}

async function fillForm({
  nik,
  alasan = ALASAN,
  provider = PROVIDER_NAMA,
}: { nik?: string; alasan?: string; provider?: string } = {}) {
  if (provider) await pilihProvider(provider);
  if (nik) await paste('NIK (opsional)', nik);
  if (alasan) await paste('Alasan (10 sampai 500 karakter)', alasan);
}

const submitButton = () => screen.getByRole('button', { name: 'Minta restore' });

afterEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
});

describe('akses dan navigasi', () => {
  it('only the auditor sees Restore arsip, right after Pencarian log per NIK', () => {
    const compliance = (role: AdminRole) =>
      navGroupsFor(role)
        .find((g) => g.id === 'compliance')
        ?.items.map((i) => i.href) ?? [];
    expect(compliance('auditor')).toEqual(['/audit', '/nik', '/arsip']);
    for (const role of ['platform_admin', 'operator', 'client_owner'] as const) {
      expect(compliance(role)).not.toContain('/arsip');
    }
  });

  it('only the request asks for a fresh MFA stamp, not the status list', () => {
    expect(OPERASI_MFA_SEGAR).toContain('createArsipRestore');
    expect(OPERASI_MFA_SEGAR).not.toContain('listArsipRestore');
    expect(OPERASI_MFA_SEGAR).not.toContain('listProvidersAuditor');
  });

  it.each(['platform_admin', 'operator', 'client_owner'] as const)(
    '%s gets 403 and no API call',
    (role) => {
      const client = stubClient();
      renderScreen(client, undefined, role);
      expect(
        screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
      ).toBeInTheDocument();
      expect(client.listArsipRestore).not.toHaveBeenCalled();
    },
  );

  it('/arsip routes to the screen and fills only dates and provider from the query, never a NIK', async () => {
    const list = vi.spyOn(api, 'listArsipRestore').mockResolvedValue(page([]));
    const providers = vi.spyOn(api, 'listProvidersAuditor').mockResolvedValue(PROVIDERS);
    renderWithI18n(
      <RoleProvider current="auditor">
        <ScreenForPath
          pathname="/arsip"
          search={`?provider=${PROVIDER}&dari=2026-08-01&sampai=2026-08-03&nik=${NIK}`}
        />
      </RoleProvider>,
    );
    // the id from the link selects the provider of that id in the list (shown by name)
    expect(
      await screen.findByRole('button', { name: new RegExp(PROVIDER_NAMA) }),
    ).toBeInTheDocument();
    expect(screen.getByLabelText('NIK (opsional)')).toHaveValue('');
    await waitFor(() => expect(list).toHaveBeenCalled());
    list.mockRestore();
    providers.mockRestore();
  });
});

describe('arsipForm', () => {
  it('limits: with a NIK up to dari + 12 calendar months, without one 7 days counting both ends', () => {
    const d = parseDate('2026-01-15');
    expect(checkRentang(d, parseDate('2027-01-15'), true)).toBeNull();
    expect(checkRentang(d, parseDate('2027-01-16'), true)).toBe('terlalu_panjang');
    expect(checkRentang(d, parseDate('2026-01-21'), false)).toBeNull();
    expect(checkRentang(d, parseDate('2026-01-22'), false)).toBe('terlalu_panjang');
    expect(checkRentang(d, parseDate('2026-01-14'), false)).toBe('urutan');
    expect(checkRentang(d, d, false)).toBeNull();
  });

  it('NIK format is exactly 16 digits', () => {
    expect(nikValid(NIK)).toBe(true);
    expect(nikValid('317500000000000')).toBe(false);
    expect(nikValid('31750000000000012')).toBe(false);
    expect(nikValid('317500000000000a')).toBe(false);
  });

  it('prefill drops invalid values and never reads a NIK', () => {
    expect(
      parsePrefill(`?provider=${PROVIDER}&dari=2026-08-01&sampai=2026-08-03&nik=${NIK}`),
    ).toEqual({ provider: PROVIDER, dari: '2026-08-01', sampai: '2026-08-03' });
    expect(
      parsePrefill('?provider=bukan-uuid&dari=2026-13-45&sampai=kemarin&status=hilang'),
    ).toEqual({});
    expect(parsePrefill('?status=gagal')).toEqual({ status: 'gagal' });
    expect(arsipHref({ dari: '2026-08-01', sampai: '2026-08-03' })).toBe(
      '/arsip?dari=2026-08-01&sampai=2026-08-03',
    );
  });
});

describe('form', () => {
  it('shows every field error at once and sends nothing', async () => {
    const client = stubClient();
    renderScreen(client);
    await paste('NIK (opsional)', '31750');
    await user.click(submitButton());

    expect(await screen.findByText('Pilih provider dari daftar.')).toBeInTheDocument();
    expect(screen.getByText('NIK harus 16 digit angka, atau kosongkan.')).toBeInTheDocument();
    expect(screen.getByText('Alasan harus 10 sampai 500 karakter.')).toBeInTheDocument();
    expect(client.createArsipRestore).not.toHaveBeenCalled();
  });

  it('strips non-digits from a pasted NIK so spaces still validate', async () => {
    renderScreen(stubClient());
    await paste('NIK (opsional)', '3175 0000 0000 0001');
    expect(screen.getByLabelText('NIK (opsional)')).toHaveValue(NIK);
  });

  it('without a NIK, 8 days is refused and 7 days is sent', async () => {
    const client = stubClient();
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-08' });
    await fillForm();
    await user.click(submitButton());
    expect(
      await screen.findByText('Tanpa NIK, rentang paling panjang 7 hari.'),
    ).toBeInTheDocument();
    expect(client.createArsipRestore).not.toHaveBeenCalled();
  });

  it('without a NIK, a 7 day range is accepted and no nik key is sent', async () => {
    const client = stubClient();
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-07' });
    await fillForm();
    await user.click(submitButton());
    await waitFor(() => expect(client.createArsipRestore).toHaveBeenCalledTimes(1));
    expect(client.createArsipRestore).toHaveBeenCalledWith({
      provider_id: PROVIDER,
      dari: '2026-08-01',
      sampai: '2026-08-07',
      alasan: ALASAN,
    });
  });

  it('with a NIK, 12 months plus one day is refused and exactly 12 months is sent', async () => {
    const client = stubClient();
    const { unmount } = renderScreen(client, { dari: '2026-01-15', sampai: '2027-01-16' });
    await fillForm({ nik: NIK });
    await user.click(submitButton());
    expect(
      await screen.findByText('Dengan NIK, rentang paling panjang 12 bulan.'),
    ).toBeInTheDocument();
    expect(client.createArsipRestore).not.toHaveBeenCalled();
    unmount();

    renderScreen(client, { dari: '2026-01-15', sampai: '2027-01-15' });
    await fillForm({ nik: NIK });
    await user.click(submitButton());
    await waitFor(() => expect(client.createArsipRestore).toHaveBeenCalledTimes(1));
    expect(client.createArsipRestore).toHaveBeenCalledWith(
      expect.objectContaining({ nik: NIK, dari: '2026-01-15', sampai: '2027-01-15' }),
    );
  });

  it('an end date before the start is refused', async () => {
    const client = stubClient();
    renderScreen(client, { dari: '2026-08-05', sampai: '2026-08-01' });
    await fillForm();
    await user.click(submitButton());
    expect(
      await screen.findByText('Tanggal akhir harus sama dengan atau setelah tanggal awal.'),
    ).toBeInTheDocument();
    expect(client.createArsipRestore).not.toHaveBeenCalled();
  });
});

describe('NIK handling', () => {
  it('clears the NIK field after submit and leaves it out of the URL and storage', async () => {
    const client = stubClient();
    window.history.replaceState(null, '', '/arsip');
    const setItem = vi.spyOn(Storage.prototype, 'setItem');
    const log = vi.spyOn(console, 'log').mockImplementation(() => undefined);
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03' });
    await fillForm({ nik: NIK });
    await user.click(submitButton());

    await waitFor(() => expect(client.createArsipRestore).toHaveBeenCalledTimes(1));
    expect(client.createArsipRestore).toHaveBeenCalledWith(expect.objectContaining({ nik: NIK }));
    expect(screen.getByLabelText('NIK (opsional)')).toHaveValue('');
    expect(
      `${window.location.pathname}${window.location.search}${window.location.hash}`,
    ).not.toContain(NIK);
    expect(window.location.search).toBe('');
    expect(JSON.stringify({ ...window.localStorage })).not.toContain(NIK);
    expect(JSON.stringify({ ...window.sessionStorage })).not.toContain(NIK);
    expect(setItem.mock.calls.flat().join(' ')).not.toContain(NIK);
    expect(log.mock.calls.flat().join(' ')).not.toContain(NIK);
    // Nothing the screen shows repeats the NIK either.
    expect(document.body.textContent).not.toContain(NIK);
    expect(await screen.findByText('Permintaan restore masuk antrean')).toBeInTheDocument();
    setItem.mockRestore();
    log.mockRestore();
  });

  it('clears the NIK field even when the server refuses the request', async () => {
    const client = stubClient({
      createArsipRestore: vi
        .fn()
        .mockRejectedValue(
          problem(422, 'validation_error', [
            { loc: ['alasan'], type: 'out_of_range', msg: 'alasan: out_of_range' },
          ]),
        ),
    });
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03' });
    await fillForm({ nik: NIK });
    await user.click(submitButton());
    await screen.findByText('Alasan harus 10 sampai 500 karakter.');
    expect(screen.getByLabelText('NIK (opsional)')).toHaveValue('');
  });

  it('a refused request does not turn the range red with the no-NIK limit after the NIK was cleared', async () => {
    const client = stubClient({
      createArsipRestore: vi.fn().mockRejectedValue(problem(404, 'not_found')),
    });
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-10-31' });
    await fillForm({ nik: NIK });
    await user.click(submitButton());
    await screen.findByText('Provider ini tidak dikenal. Pilih provider lain dari daftar.');
    expect(screen.queryByText(/Tanpa NIK, rentang paling panjang/)).not.toBeInTheDocument();
  });

  it('reloads the list after a successful request and clears the reason', async () => {
    const client = stubClient();
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03' });
    await waitFor(() => expect(client.listArsipRestore).toHaveBeenCalledTimes(1));
    await fillForm();
    await user.click(submitButton());
    await waitFor(() => expect(client.listArsipRestore).toHaveBeenCalledTimes(2));
    expect(screen.getByLabelText('Alasan (10 sampai 500 karakter)')).toHaveValue('');
  });
});

describe('problem mapping', () => {
  async function submitWith(error: unknown, nik?: string) {
    const client = stubClient({ createArsipRestore: vi.fn().mockRejectedValue(error) });
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03' });
    await fillForm(nik ? { nik } : {});
    await user.click(submitButton());
    return client;
  }

  it('422 nik/format points at the NIK field', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        {
          loc: ['nik'],
          type: 'string_pattern_mismatch',
          msg: 'nik: string_pattern_mismatch',
          ctx: { limit: 16 },
        },
      ]),
      NIK,
    );
    expect(
      await screen.findByText('NIK harus 16 digit angka, atau kosongkan.'),
    ).toBeInTheDocument();
  });

  it('422 alasan/rentang points at the reason field', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        { loc: ['alasan'], type: 'out_of_range', msg: 'alasan: out_of_range', ctx: { limit: 500 } },
      ]),
    );
    expect(await screen.findByText('Alasan harus 10 sampai 500 karakter.')).toBeInTheDocument();
  });

  it('422 sampai/rentang points at the range', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        { loc: ['sampai'], type: 'out_of_range', msg: 'sampai: out_of_range' },
      ]),
    );
    expect(
      await screen.findByText('Tanggal akhir harus sama dengan atau setelah tanggal awal.'),
    ).toBeInTheDocument();
  });

  it('422 sampai/rentang_terlalu_panjang names the limit in days without a NIK', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        {
          loc: ['sampai'],
          type: 'range_too_long',
          msg: 'sampai: range_too_long',
          ctx: { limit: 5 },
        },
      ]),
    );
    expect(
      await screen.findByText('Tanpa NIK, rentang paling panjang 5 hari.'),
    ).toBeInTheDocument();
  });

  it('422 sampai/rentang_terlalu_panjang names the limit in months with a NIK', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        {
          loc: ['sampai'],
          type: 'range_too_long',
          msg: 'sampai: range_too_long',
          ctx: { limit: 6 },
        },
      ]),
      NIK,
    );
    expect(
      await screen.findByText('Dengan NIK, rentang paling panjang 6 bulan.'),
    ).toBeInTheDocument();
  });

  it('422 rentang_terlalu_panjang without a limit falls back to a plain line', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        { loc: ['sampai'], type: 'range_too_long', msg: 'sampai: range_too_long' },
      ]),
    );
    expect(
      await screen.findByText('Rentang terlalu panjang. Persempit tanggalnya.'),
    ).toBeInTheDocument();
  });

  it('editing the field removes its server error', async () => {
    await submitWith(
      problem(422, 'validation_error', [
        { loc: ['alasan'], type: 'out_of_range', msg: 'alasan: out_of_range' },
      ]),
    );
    await screen.findByText('Alasan harus 10 sampai 500 karakter.');
    await paste('Alasan (10 sampai 500 karakter)', ALASAN);
    await waitFor(() =>
      expect(screen.queryByText('Alasan harus 10 sampai 500 karakter.')).not.toBeInTheDocument(),
    );
  });

  it.each([
    [
      '404 tidak_ditemukan',
      problem(404, 'not_found'),
      'Provider ini tidak dikenal. Pilih provider lain dari daftar.',
    ],
    [
      '409 kunci_hmac_tidak_tersedia',
      problem(409, 'hmac_key_unavailable'),
      /versi kunci NIK yang tidak dipegang server/,
    ],
    [
      '503 layanan_tidak_tersedia',
      problem(503, 'service_unavailable'),
      /^Layanan restore belum tersedia/,
    ],
    [
      '409 batas_restore_aktif',
      problem(409, 'active_restore_limit_reached'),
      /Anda sudah mencapai batas permintaan restore aktif/,
    ],
    ['403 akses_ditolak', problem(403, 'forbidden'), 'Akses tidak diizinkan'],
    ['network failure', new TypeError('failed to fetch'), /Periksa koneksi/],
  ])('%s shows its own line in a request error', async (_nama, error, copy) => {
    await submitWith(error);
    const box = await screen.findByTestId('request-error');
    expect(within(box).getByText(copy)).toBeInTheDocument();
  });

  it('403 mfa_diperlukan opens the step-up dialog, and cancelling it says what is needed', async () => {
    await submitWith(problem(403, 'mfa_required'));
    const dialog = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.click(within(dialog).getByRole('button', { name: 'Batal' }));
    const box = await screen.findByTestId('request-error');
    expect(within(box).getByText(/butuh verifikasi MFA/)).toBeInTheDocument();
  });
});

describe('daftar', () => {
  it('shows the masked NIK, "Semua baris", the status label and the error code', async () => {
    const client = stubClient({
      listArsipRestore: vi.fn().mockResolvedValue(
        page([
          item({
            status: 'siap',
            nik_tersamar: '************0001',
            jumlah_baris_pulih: 1234,
            kedaluwarsa_at: '2026-12-02T03:00:00Z',
          }),
          item({
            restore_id: '0194f2a0-0000-7000-8000-000000000002',
            status: 'gagal',
            error_terakhir: 'kek_tidak_membuka',
          }),
        ]),
      ),
    });
    renderScreen(client);
    const table = await screen.findByRole('table');
    expect(within(table).getByText('************0001')).toBeInTheDocument();
    expect(within(table).getByText('Semua baris')).toBeInTheDocument();
    expect(within(table).getByText('Siap dicari')).toBeInTheDocument();
    expect(within(table).getByText('Gagal')).toBeInTheDocument();
    expect(within(table).getByText('kek_tidak_membuka')).toBeInTheDocument();
    expect(within(table).getByText('1.234')).toBeInTheDocument();
  });

  it('shows an empty state when there are no requests', async () => {
    renderScreen(stubClient());
    expect(await screen.findByText('Belum ada permintaan restore')).toBeInTheDocument();
  });

  it('loads the next page with the cursor and appends it', async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce(page([item({ status: 'siap' })], 'k2'))
      .mockResolvedValueOnce(
        page([item({ restore_id: '0194f2a0-0000-7000-8000-000000000002', status: 'kedaluwarsa' })]),
      );
    renderScreen(stubClient({ listArsipRestore: list }));
    await user.click(await screen.findByRole('button', { name: 'Muat lebih banyak' }));
    await waitFor(() => expect(list).toHaveBeenLastCalledWith({ kursor: 'k2' }));
    expect(await screen.findByText('Kedaluwarsa', { selector: 'span' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Muat lebih banyak' })).not.toBeInTheDocument();
  });
});

describe('polling', () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });
  afterEach(() => {
    vi.useRealTimers();
  });
  const tick = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

  it('does not poll while every row is final', async () => {
    const list = vi
      .fn()
      .mockResolvedValue(
        page([item({ status: 'siap' }), item({ restore_id: 'b', status: 'gagal' })]),
      );
    renderScreen(stubClient({ listArsipRestore: list }));
    await screen.findByRole('table');
    await tick(POLL_MS * 3);
    expect(list).toHaveBeenCalledTimes(1);
  });

  it('polls every 10 seconds while a row is antre or berjalan, then stops once all are final', async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce(page([item({ status: 'antre' })]))
      .mockResolvedValueOnce(page([item({ status: 'berjalan' })]))
      .mockResolvedValue(page([item({ status: 'siap', jumlah_baris_pulih: 3 })]));
    renderScreen(stubClient({ listArsipRestore: list }));
    expect(await screen.findByText('Antre', { selector: 'span' })).toBeInTheDocument();
    expect(screen.getByText(/Status diperbarui otomatis tiap 10 detik/)).toBeInTheDocument();

    // `shouldAdvanceTime` lets a little real time pass during the awaits above, so test with margin.
    await tick(POLL_MS / 2);
    expect(list).toHaveBeenCalledTimes(1);
    await tick(POLL_MS / 2 + 500);
    expect(list).toHaveBeenCalledTimes(2);
    expect(await screen.findByText('Berjalan', { selector: 'span' })).toBeInTheDocument();

    await tick(POLL_MS + 500);
    expect(list).toHaveBeenCalledTimes(3);
    expect(await screen.findByText('Siap dicari', { selector: 'span' })).toBeInTheDocument();

    await tick(POLL_MS * 3);
    expect(list).toHaveBeenCalledTimes(3);
    expect(screen.queryByText(/Status diperbarui otomatis/)).not.toBeInTheDocument();
  });

  it('keeps the last rows and keeps polling when a poll fails with a plain error', async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce(page([item({ status: 'antre' })]))
      .mockRejectedValueOnce(problem(500, 'internal'))
      .mockResolvedValue(page([item({ status: 'siap' })]));
    renderScreen(stubClient({ listArsipRestore: list }));
    await screen.findByRole('table');
    await tick(POLL_MS);
    expect(screen.getByRole('table')).toBeInTheDocument();
    expect(screen.queryByText('Data belum bisa dimuat')).not.toBeInTheDocument();
    await tick(POLL_MS);
    expect(list).toHaveBeenCalledTimes(3);
  });

  it('stops polling on a 403 and shows an error, with no step-up dialog', async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce(page([item({ status: 'antre' })]))
      .mockRejectedValue(problem(403, 'forbidden'));
    renderScreen(stubClient({ listArsipRestore: list }));
    await screen.findByRole('table');

    await tick(POLL_MS + 500);
    expect(await screen.findByText('Akses tidak diizinkan')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.queryByText(/Status diperbarui otomatis/)).not.toBeInTheDocument();
    await tick(POLL_MS * 4);
    expect(list).toHaveBeenCalledTimes(2);
  });

  it('stops polling when the screen unmounts', async () => {
    const list = vi.fn().mockResolvedValue(page([item({ status: 'antre' })]));
    const { unmount } = renderScreen(stubClient({ listArsipRestore: list }));
    await screen.findByRole('table');
    unmount();
    await tick(POLL_MS * 3);
    expect(list).toHaveBeenCalledTimes(1);
  });
});

describe('/nik: sumber and retention banner', () => {
  const ROW = {
    provider_id: PROVIDER,
    kode_transaksi: 'TRX-2026-0042',
    client_id: 'c1',
    queue_id: 'q1',
    requested_at: '2026-11-03T07:30:00.000Z',
    client_nama: 'Dukcapil Jabar',
    nik: NIK,
    status_akses: 'ok',
  };

  async function search(pageBody: LogPage) {
    const client = {
      cariLogNik: vi.fn().mockResolvedValue(pageBody),
      verifikasiMfaSesi: vi.fn(),
    } as unknown as ApiClient;
    const view = renderWithI18n(
      <RoleProvider current="auditor">
        <NikSearchScreen client={client} />
      </RoleProvider>,
    );
    await user.click(screen.getByLabelText('NIK (16 digit)'));
    await user.paste(NIK);
    await user.click(screen.getByRole('button', { name: 'Cari' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Alasan (minimal 10 karakter)'));
    await user.paste(ALASAN);
    await user.click(within(dialog).getByRole('button', { name: 'Cari' }));
    return { client, view };
  }

  it('marks each row with its source', async () => {
    await search({
      baris: [
        { ...ROW, sumber: 'online' },
        { ...ROW, kode_transaksi: 'TRX-2026-0043', sumber: 'arsip' },
      ],
      kursor: null,
      di_luar_retensi_online: false,
    });
    const table = within(await screen.findByRole('table'));
    const rows = table.getAllByRole('row');
    expect(within(rows[1]!).getByText('Log online')).toBeInTheDocument();
    expect(within(rows[2]!).getByText('Arsip')).toBeInTheDocument();
    expect(screen.queryByText('Sebagian data ada di arsip')).not.toBeInTheDocument();
  });

  it('shows the retention banner with a link carrying the dates and no NIK', async () => {
    await search({
      baris: [{ ...ROW, sumber: 'online' }],
      kursor: null,
      di_luar_retensi_online: true,
    });
    const banner = await screen.findByText('Sebagian data ada di arsip');
    const alert = banner.closest('[role="alert"]') as HTMLElement;
    expect(within(alert).getByText(/Data yang lebih lama baru muncul/)).toBeInTheDocument();
    const link = within(alert).getByRole('link', { name: 'Pulihkan dari arsip' });
    const href = link.getAttribute('href') ?? '';
    expect(href).toMatch(
      /^\/arsip\?provider=[0-9a-f-]{36}&dari=\d{4}-\d{2}-\d{2}&sampai=\d{4}-\d{2}-\d{2}$/,
    );
    expect(href).not.toContain(NIK);
    expect(href).not.toMatch(/nik/i);
    const params = new URLSearchParams(href.split('?')[1]);
    expect(params.get('provider'), 'all rows went to one provider').toBe(PROVIDER);
    expect([...params.keys()].sort()).toEqual(['dari', 'provider', 'sampai']);
  });

  it('leaves the provider out of the link when the rows went to more than one', async () => {
    await search({
      baris: [
        { ...ROW, sumber: 'online' },
        { ...ROW, kode_transaksi: 'TRX-2026-0043', provider_id: PROVIDER_LAIN, sumber: 'online' },
      ],
      kursor: null,
      di_luar_retensi_online: true,
    });
    const banner = await screen.findByText('Sebagian data ada di arsip');
    const alert = banner.closest('[role="alert"]') as HTMLElement;
    const href =
      within(alert).getByRole('link', { name: 'Pulihkan dari arsip' }).getAttribute('href') ?? '';
    expect(new URLSearchParams(href.split('?')[1]).has('provider')).toBe(false);
  });

  it('shows the banner even when the search returned no rows (no provider to prefill)', async () => {
    await search({ baris: [], kursor: null, di_luar_retensi_online: true });
    const banner = await screen.findByText('Sebagian data ada di arsip');
    const alert = banner.closest('[role="alert"]') as HTMLElement;
    const href =
      within(alert).getByRole('link', { name: 'Pulihkan dari arsip' }).getAttribute('href') ?? '';
    expect(new URLSearchParams(href.split('?')[1]).has('provider')).toBe(false);
  });
});

describe('pilihan provider', () => {
  it('reads the providers once, offers them by name, and sends the id of the chosen one', async () => {
    const client = stubClient();
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03' });
    await waitFor(() => expect(client.listProvidersAuditor).toHaveBeenCalledTimes(1));
    await user.click(await screen.findByRole('button', { name: /Pilih provider|Provider/ }));
    const opsi = within(await screen.findByRole('listbox')).getAllByRole('option');
    expect(opsi.map((o) => o.textContent)).toEqual(['Alpha Contoh', PROVIDER_NAMA]);
    await user.click(opsi[0]!);
    await paste('Alasan (10 sampai 500 karakter)', ALASAN);
    await user.click(submitButton());
    await waitFor(() => expect(client.createArsipRestore).toHaveBeenCalledTimes(1));
    expect(client.createArsipRestore).toHaveBeenCalledWith(
      expect.objectContaining({ provider_id: PROVIDER_LAIN }),
    );
  });

  it('an id from a link that is not in the list selects nothing and the form refuses to send', async () => {
    const client = stubClient();
    renderScreen(client, {
      provider: '323e4567-e89b-12d3-a456-426614174002',
      dari: '2026-08-01',
      sampai: '2026-08-03',
    });
    await waitFor(() => expect(client.listProvidersAuditor).toHaveBeenCalledTimes(1));
    await paste('Alasan (10 sampai 500 karakter)', ALASAN);
    await user.click(submitButton());
    expect(await screen.findByText('Pilih provider dari daftar.')).toBeInTheDocument();
    expect(client.createArsipRestore).not.toHaveBeenCalled();
  });

  it('a failed read says so and offers a retry that reads again', async () => {
    const baca = vi
      .fn()
      .mockRejectedValueOnce(problem(500, 'internal'))
      .mockResolvedValue(PROVIDERS);
    renderScreen(stubClient({ listProvidersAuditor: baca }));
    const ulang = await screen.findByRole('button', { name: /Coba lagi/ });
    await user.click(ulang);
    await waitFor(() => expect(baca).toHaveBeenCalledTimes(2));
    await user.click(await screen.findByRole('button', { name: /Pilih provider|Provider/ }));
    expect(await screen.findByRole('option', { name: PROVIDER_NAMA })).toBeInTheDocument();
  });

  it('neither read goes through the step-up wrapper: a 403 mfa_diperlukan on the provider list is just an error', async () => {
    const client = stubClient({
      listProvidersAuditor: vi.fn().mockRejectedValue(problem(403, 'mfa_required')),
    });
    renderScreen(client);
    await screen.findByRole('button', { name: /Coba lagi/ });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(client.verifikasiMfaSesi).not.toHaveBeenCalled();
  });
});

describe('saringan status', () => {
  async function pilihSaringan(nama: string) {
    await user.click(await screen.findByRole('button', { name: /Status|Semua status/ }));
    await user.click(await screen.findByRole('option', { name: nama }));
  }

  it('asks the server for the chosen status, without the other rows, and says so when none match', async () => {
    const list = vi
      .fn()
      .mockImplementation((params: { status?: string }) =>
        Promise.resolve(
          params.status === 'gagal'
            ? page([])
            : page([item({ status: 'siap' }), item({ restore_id: 'b', status: 'gagal' })]),
        ),
      );
    renderScreen(stubClient({ listArsipRestore: list }));
    await screen.findByRole('table');
    expect(list.mock.calls[0]![0]).toEqual({});

    await pilihSaringan('Gagal');
    await waitFor(() => expect(list.mock.calls.at(-1)![0]).toEqual({ status: 'gagal' }));
    expect(await screen.findByText('Belum ada permintaan restore')).toBeInTheDocument();
    expect(screen.getByText(/Tidak ada permintaan dengan status ini/)).toBeInTheDocument();
    expect(screen.queryByRole('table')).not.toBeInTheDocument();

    await pilihSaringan('Semua status');
    await waitFor(() => expect(list.mock.calls.at(-1)![0]).toEqual({}));
    expect(await screen.findByRole('table')).toBeInTheDocument();
  });

  it('takes the initial status from the link and keeps it on later pages', async () => {
    const list = vi
      .fn()
      .mockResolvedValueOnce(page([item({ status: 'gagal' })], 'k2'))
      .mockResolvedValueOnce(page([]));
    renderScreen(stubClient({ listArsipRestore: list }), { status: 'gagal' });
    await user.click(await screen.findByRole('button', { name: 'Muat lebih banyak' }));
    expect(list.mock.calls[0]![0]).toEqual({ status: 'gagal' });
    await waitFor(() => expect(list).toHaveBeenLastCalledWith({ status: 'gagal', kursor: 'k2' }));
  });

  it('goes back to every status after a new request, which is queued and would not match the filter', async () => {
    const list = vi.fn().mockResolvedValue(page([item({ status: 'gagal' })]));
    const client = stubClient({ listArsipRestore: list });
    renderScreen(client, { dari: '2026-08-01', sampai: '2026-08-03', status: 'gagal' });
    await screen.findByRole('table');
    await fillForm();
    await user.click(submitButton());
    await waitFor(() => expect(client.createArsipRestore).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(list.mock.calls.at(-1)![0]).toEqual({}));
  });
});
