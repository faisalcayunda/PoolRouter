import { beforeAll, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import { ApiError, type AmbangAlert, type ApiClient } from '../src/api/client';
import { ScreenForPath } from '../src/app/routes';
import { AlertThresholdScreen } from '../src/features/alert/AlertThresholdScreen';
import { checkNilai, parseNilai } from '../src/features/alert/thresholdForm';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import type { i18n } from 'i18next';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { renderWithI18n } from './render';

const user = userEvent.setup({ delay: null });

const ROWS: AmbangAlert[] = [
  {
    nama: 'kuota_peringatan',
    nilai: 0.8,
    satuan: 'rasio',
    batas_min: 0.5,
    batas_maks: 0.99,
    diubah_at: '2026-11-03T07:30:00Z',
  },
  {
    nama: 'kuota_kritis',
    nilai: 0.95,
    satuan: 'rasio',
    batas_min: 0.51,
    batas_maks: 1,
    diubah_at: '2026-11-03T07:30:00Z',
  },
  {
    nama: 'dlq_pesan',
    nilai: 0,
    satuan: 'pesan',
    batas_min: 0,
    batas_maks: 10000,
    diubah_at: '2026-11-03T07:30:00Z',
  },
  {
    nama: 'kredensial_sisa_hari',
    nilai: 30,
    satuan: 'hari',
    batas_min: 1,
    batas_maks: 365,
    diubah_at: '2026-11-03T07:30:00Z',
  },
  {
    nama: 'admin_mfa_aktif_min',
    nilai: 2,
    satuan: 'admin',
    batas_min: 1,
    batas_maks: 10,
    diubah_at: '2026-11-03T07:30:00Z',
  },
];

const PERINGATAN = 'Peringatan bila kuota terpakai mencapai';
const KRITIS = 'Kritis bila kuota terpakai mencapai';
const DLQ = 'Alert bila pesan DLQ di atas';
const KREDENSIAL = 'Alert bila sisa umur kredensial di bawah';
const ADMIN_MFA = 'Alert bila admin dengan MFA aktif di bawah';
const ALASAN = 'Menyesuaikan dengan kapasitas baru';

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listAlertThresholds: vi.fn().mockResolvedValue(ROWS),
    updateAlertThreshold: vi
      .fn()
      .mockImplementation((nama, body) =>
        Promise.resolve({ ...ROWS.find((r) => r.nama === nama), nilai: body.nilai }),
      ),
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

async function openEdit(label: string) {
  await user.click(await screen.findByRole('button', { name: `Ubah ambang ${label}` }));
  return screen.findByRole('dialog');
}

async function fill(dialog: HTMLElement, nilai: string, alasan = ALASAN) {
  const value = within(dialog).getByLabelText(/^Nilai baru/);
  await user.clear(value);
  if (nilai) await user.paste(nilai);
  const reason = within(dialog).getByLabelText(/^Alasan perubahan/);
  await user.clear(reason);
  if (alasan) await user.paste(alasan);
}

describe('role gate', () => {
  it.each(['auditor', 'client_owner'] as const)('shows 403 to %s with no API call', (role) => {
    const client = stubClient();
    asRole(role, <AlertThresholdScreen client={client} />);
    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(client.listAlertThresholds).not.toHaveBeenCalled();
  });

  it('is routed at /alert', async () => {
    asRole('client_owner', <ScreenForPath pathname="/alert" />);
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
  });
});

describe('table', () => {
  it('lists the five thresholds with human labels, units, bounds and no edit button for operator', async () => {
    asRole('operator', <AlertThresholdScreen client={stubClient()} />);
    const table = await screen.findByRole('table');
    const body = within(table).getAllByRole('row').slice(1);
    expect(body).toHaveLength(5);
    expect(body[0]).toHaveTextContent(PERINGATAN);
    expect(body[0]).toHaveTextContent('0,8');
    expect(body[0]).toHaveTextContent('rasio');
    expect(body[0]).toHaveTextContent('0,5');
    expect(body[0]).toHaveTextContent('0,99');
    expect(body[1]).toHaveTextContent(KRITIS);
    expect(body[2]).toHaveTextContent(DLQ);
    expect(body[2]).toHaveTextContent('10.000');
    expect(body[3]).toHaveTextContent(KREDENSIAL);
    expect(body[4]).toHaveTextContent(ADMIN_MFA);
    expect(screen.queryByRole('button', { name: /Ubah/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('columnheader', { name: 'Aksi' })).not.toBeInTheDocument();
  });

  it('says the truth about notifications on the page', async () => {
    asRole('operator', <AlertThresholdScreen client={stubClient()} />);
    await screen.findByRole('table');
    expect(screen.getByText('Belum ada kanal notifikasi di build ini')).toBeInTheDocument();
    expect(screen.getByText(/tidak ada email atau push yang terkirim/)).toBeInTheDocument();
  });

  it('gives platform_admin an edit button per row', async () => {
    asRole('platform_admin', <AlertThresholdScreen client={stubClient()} />);
    await screen.findByRole('table');
    expect(screen.getAllByRole('button', { name: /^Ubah ambang / })).toHaveLength(5);
  });

  it('shows the QueryError state when the list fails', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={stubClient({
          listAlertThresholds: vi.fn().mockRejectedValue(new ApiError(500, { code: 'x' })),
        })}
      />,
    );
    expect(await screen.findByText('Data belum bisa dimuat')).toBeInTheDocument();
  });
});

describe('validation (client side)', () => {
  const cases: Array<[string, string, string, string]> = [
    // [threshold label, typed value, expected message, why]
    [DLQ, '1,5', 'Isi bilangan bulat, tanpa pecahan.', 'fraction on a whole-number unit'],
    [DLQ, '10001', 'Nilai harus antara 0 dan 10.000.', 'above the upper bound'],
    [KREDENSIAL, '0', 'Nilai harus antara 1 dan 365.', 'below the lower bound'],
    [KREDENSIAL, 'abc', 'Isi bilangan bulat, tanpa pecahan.', 'not a number'],
    [
      PERINGATAN,
      '0,855',
      'Isi angka dengan paling banyak dua desimal, misalnya 0,85.',
      'three decimals',
    ],
    [PERINGATAN, '0,3', 'Nilai harus antara 0,5 dan 0,99.', 'below the ratio bound'],
    [
      PERINGATAN,
      '0,95',
      'Peringatan harus di bawah kuota kritis (0,95).',
      'warning equal to critical',
    ],
    [
      PERINGATAN,
      '0,97',
      'Peringatan harus di bawah kuota kritis (0,95).',
      'warning above critical',
    ],
    [KRITIS, '0,8', 'Kuota kritis harus di atas peringatan (0,8).', 'critical equal to warning'],
    [KRITIS, '0,7', 'Kuota kritis harus di atas peringatan (0,8).', 'critical below warning'],
    [DLQ, '', 'Nilai wajib diisi.', 'empty'],
    // batas_min 0,51 comes from the response (strictly above the warning minimum), not a table.
    [KRITIS, '0,5', 'Nilai harus antara 0,51 dan 1.', 'critical at the old 0,50 minimum'],
  ];

  it.each(cases)('%s with "%s" is refused: %s (%s)', async (label, typed, message) => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(label);
    await fill(dialog, typed);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByText(message)).toBeInTheDocument();
    expect(client.updateAlertThreshold).not.toHaveBeenCalled();
  });

  it.each([
    [PERINGATAN, '0,85', 'kuota_peringatan', 0.85],
    [PERINGATAN, '0.85', 'kuota_peringatan', 0.85],
    [KRITIS, '1', 'kuota_kritis', 1],
    [DLQ, '250', 'dlq_pesan', 250],
  ] as const)('accepts %s = %s', async (label, typed, nama, nilai) => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(label);
    await fill(dialog, typed);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    await waitFor(() =>
      expect(client.updateAlertThreshold).toHaveBeenCalledWith(nama, { nilai, alasan: ALASAN }),
    );
  });

  it.each([
    ['empty', ''],
    ['shorter than 10 characters', 'terlalu pd'.slice(0, 9)],
    ['only whitespace padding', '   pendek    '],
    ['longer than 500 characters', 'a'.repeat(501)],
  ])('refuses a reason that is %s', async (_name, alasan) => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5', alasan);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(
      await within(dialog).findByText('Isi alasan 10 sampai 500 karakter.'),
    ).toBeInTheDocument();
    expect(client.updateAlertThreshold).not.toHaveBeenCalled();
  });

  it('trims the reason before sending it', async () => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5', `  ${ALASAN}  `);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    await waitFor(() =>
      expect(client.updateAlertThreshold).toHaveBeenCalledWith('dlq_pesan', {
        nilai: 5,
        alasan: ALASAN,
      }),
    );
  });
});

describe('pure rules', () => {
  it('judges decimals on the typed string, not on float math', () => {
    expect(parseNilai('0,85', 'rasio')).toBe(0.85);
    expect(parseNilai('0.855', 'rasio')).toBeNull();
    expect(parseNilai('1.0', 'rasio')).toBe(1);
    expect(parseNilai('5', 'hari')).toBe(5);
    expect(parseNilai('5.0', 'hari')).toBeNull();
    expect(parseNilai('-1', 'hari')).toBeNull();
    expect(parseNilai('1e2', 'pesan')).toBeNull();
  });

  it('keeps the warning below critical in both directions', () => {
    const [warning, critical] = [ROWS[0]!, ROWS[1]!];
    expect(checkNilai('0,9', warning, ROWS).fault).toBeNull();
    expect(checkNilai('0,95', warning, ROWS).fault).toBe('order_peringatan');
    expect(checkNilai('0,81', critical, ROWS).fault).toBeNull();
    expect(checkNilai('0,8', critical, ROWS).fault).toBe('order_kritis');
  });
});

describe('saving', () => {
  it('saves, closes the dialog, announces it and reloads the list', async () => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(KREDENSIAL);
    await fill(dialog, '45');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(screen.getByText(`Ambang ${KREDENSIAL} tersimpan.`)).toBeInTheDocument();
    await waitFor(() => expect(client.listAlertThresholds).toHaveBeenCalledTimes(2));
  });
});

describe('server errors', () => {
  function rejecting(problem: ConstructorParameters<typeof ApiError>[1], status = 422) {
    return stubClient({
      updateAlertThreshold: vi.fn().mockRejectedValue(new ApiError(status, problem)),
    });
  }

  it.each([
    [
      'rentang',
      { loc: ['nilai'], type: 'out_of_range', msg: 'nilai: out_of_range', ctx: { limit: 10000 } },
      'Nilai harus antara 0 dan 10.000.',
    ],
    [
      'format',
      { loc: ['nilai'], type: 'string_pattern_mismatch', msg: 'nilai: string_pattern_mismatch' },
      'Isi bilangan bulat, tanpa pecahan.',
    ],
  ])('maps a 422 %s on nilai onto the value field', async (_kode, err, message) => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={rejecting({ status: 422, code: 'validation_error', errors: [err] })}
      />,
    );
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByText(message)).toBeInTheDocument();
    expect(within(dialog).getByLabelText(/^Nilai baru/)).toBeInvalid();
    expect(within(dialog).queryByTestId('request-error')).not.toBeInTheDocument();
  });

  it('maps urutan with the other threshold from batas when the list is stale', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={rejecting({
          status: 422,
          code: 'validation_error',
          errors: [
            {
              loc: ['nilai'],
              type: 'invalid_order',
              msg: 'nilai: invalid_order',
              ctx: { limit: 0.9 },
            },
          ],
        })}
      />,
    );
    const dialog = await openEdit(PERINGATAN);
    await fill(dialog, '0,85');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(
      await within(dialog).findByText('Peringatan harus di bawah kuota kritis (0,9).'),
    ).toBeInTheDocument();
  });

  it('maps nilai and alasan errors that arrive together, and clears each on edit', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={rejecting({
          status: 422,
          code: 'validation_error',
          errors: [
            {
              loc: ['nilai'],
              type: 'out_of_range',
              msg: 'nilai: out_of_range',
              ctx: { limit: 365 },
            },
            {
              loc: ['alasan'],
              type: 'out_of_range',
              msg: 'alasan: out_of_range',
              ctx: { limit: 10 },
            },
          ],
        })}
      />,
    );
    const dialog = await openEdit(KREDENSIAL);
    await fill(dialog, '45');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByText('Nilai harus antara 1 dan 365.')).toBeInTheDocument();
    expect(within(dialog).getByText('Isi alasan 10 sampai 500 karakter.')).toBeInTheDocument();
    await user.type(within(dialog).getByLabelText(/^Alasan perubahan/), 'x');
    expect(
      within(dialog).queryByText('Isi alasan 10 sampai 500 karakter.'),
    ).not.toBeInTheDocument();
    expect(within(dialog).getByText('Nilai harus antara 1 dan 365.')).toBeInTheDocument();
  });

  it('shows a 422 without a mappable field in the request error, dialog stays open', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen client={rejecting({ status: 422, code: 'validation_error' })} />,
    );
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByTestId('request-error')).toHaveTextContent(
      'Isian belum sah. Periksa data yang dimasukkan, lalu coba lagi.',
    );
  });

  it('shows the 403 (MFA guard) in the request error and keeps the typed values', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen client={rejecting({ status: 403, code: 'forbidden' }, 403)} />,
    );
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByTestId('request-error')).toHaveTextContent(
      'Akses tidak diizinkan',
    );
    expect(within(dialog).getByLabelText(/^Nilai baru/)).toHaveValue('5');
    expect(within(dialog).getByLabelText(/^Alasan perubahan/)).toHaveValue(ALASAN);
  });

  it('shows a transport failure as the network message', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={stubClient({ updateAlertThreshold: vi.fn().mockRejectedValue(new TypeError('x')) })}
      />,
    );
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByTestId('request-error')).toHaveTextContent(
      'Data belum bisa dimuat',
    );
  });
});

describe('503 (documented on both alert operations)', () => {
  it('the list goes through QueryError with retry and no rows', async () => {
    const listAlertThresholds = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(503, { status: 503, code: 'service_unavailable' }, 5))
      .mockResolvedValue(ROWS);
    asRole('platform_admin', <AlertThresholdScreen client={stubClient({ listAlertThresholds })} />);
    expect(await screen.findByText('Data belum bisa dimuat')).toBeInTheDocument();
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByRole('table')).toBeInTheDocument();
  });

  it('a save returns the server message in the request error and keeps the dialog', async () => {
    asRole(
      'platform_admin',
      <AlertThresholdScreen
        client={stubClient({
          updateAlertThreshold: vi
            .fn()
            .mockRejectedValue(new ApiError(503, { status: 503, code: 'service_unavailable' }, 5)),
        })}
      />,
    );
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(await within(dialog).findByTestId('request-error')).toHaveTextContent(
      'Permintaan belum berhasil.',
    );
    expect(within(dialog).getByLabelText(/^Nilai baru/)).toHaveValue('5');
  });
});

describe('stale pair after a 422 urutan (N4)', () => {
  it('reloads the list, so the next local check quotes the fresh other value', async () => {
    const moved = ROWS.map((r) => (r.nama === 'kuota_kritis' ? { ...r, nilai: 0.9 } : r));
    const listAlertThresholds = vi.fn().mockResolvedValueOnce(ROWS).mockResolvedValue(moved);
    const updateAlertThreshold = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [
          {
            loc: ['nilai'],
            type: 'invalid_order',
            msg: 'nilai: invalid_order',
            ctx: { limit: 0.9 },
          },
        ],
      }),
    );
    asRole(
      'platform_admin',
      <AlertThresholdScreen client={stubClient({ listAlertThresholds, updateAlertThreshold })} />,
    );
    const dialog = await openEdit(PERINGATAN);
    await fill(dialog, '0,85');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(
      await within(dialog).findByText('Peringatan harus di bawah kuota kritis (0,9).'),
    ).toBeInTheDocument();
    await waitFor(() => expect(listAlertThresholds).toHaveBeenCalledTimes(2));
    // 0,92 passes the stale 0,95 but not the fresh 0,9: the local check must say so, with no request.
    updateAlertThreshold.mockClear();
    const value = within(dialog).getByLabelText(/^Nilai baru/);
    await user.clear(value);
    await user.paste('0,92');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    expect(
      await within(dialog).findByText('Peringatan harus di bawah kuota kritis (0,9).'),
    ).toBeInTheDocument();
    expect(updateAlertThreshold).not.toHaveBeenCalled();
  });
});

describe('Enter and the saved row (N5, N6)', () => {
  it('submits the dialog with Enter from either field', async () => {
    const client = stubClient();
    asRole('platform_admin', <AlertThresholdScreen client={client} />);
    const dialog = await openEdit(DLQ);
    await fill(dialog, '5');
    await user.type(within(dialog).getByLabelText(/^Alasan perubahan/), '{Enter}');
    await waitFor(() =>
      expect(client.updateAlertThreshold).toHaveBeenCalledWith('dlq_pesan', {
        nilai: 5,
        alasan: ALASAN,
      }),
    );
  });

  it('shows the saved value at once, before the reload lands', async () => {
    const listAlertThresholds = vi
      .fn()
      .mockResolvedValueOnce(ROWS)
      .mockReturnValue(new Promise(() => {}));
    asRole('platform_admin', <AlertThresholdScreen client={stubClient({ listAlertThresholds })} />);
    const dialog = await openEdit(KREDENSIAL);
    await fill(dialog, '45');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan ambang' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    const row = within(screen.getByRole('table')).getByRole('row', {
      name: new RegExp(KREDENSIAL),
    });
    expect(within(row).getAllByRole('cell')[1]).toHaveTextContent(/^45$/);
  });
});

describe('timing and wording of the notice (N8)', () => {
  it('says the new value takes about 10 seconds plus a rule cycle, and that the channel is missing in this build', async () => {
    asRole('operator', <AlertThresholdScreen client={stubClient()} />);
    await screen.findByRole('table');
    expect(screen.getByText('Belum ada kanal notifikasi di build ini')).toBeInTheDocument();
    expect(screen.getByText(/sekitar 10 detik/)).toBeInTheDocument();
  });
});

describe('dialog copy', () => {
  it('prefills the current value with the locale decimal separator and states the effect', async () => {
    asRole('platform_admin', <AlertThresholdScreen client={stubClient()} />);
    const dialog = await openEdit(PERINGATAN);
    expect(within(dialog).getByLabelText(/^Nilai baru \(rasio\)/)).toHaveValue('0,8');
    expect(dialog).toHaveTextContent('Tidak ada notifikasi yang dikirim di build ini.');
    expect(dialog).toHaveTextContent('Rasio dari 0,5 sampai 0,99, paling banyak dua desimal.');
  });

  it('works in English', async () => {
    asRole('platform_admin', <AlertThresholdScreen client={stubClient()} />, 'en');
    await user.click(
      await screen.findByRole('button', { name: 'Edit threshold Warning when quota used reaches' }),
    );
    const dialog = await screen.findByRole('dialog');
    expect(within(dialog).getByLabelText(/^New value \(ratio\)/)).toHaveValue('0.8');
  });
});
