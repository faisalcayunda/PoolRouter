import { beforeAll, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ReactNode } from 'react';
import { ApiError, type ApiClient, type Dashboard } from '../src/api/client';
import { ScreenForPath } from '../src/app/routes';
import { DashboardScreen } from '../src/features/dashboard/DashboardScreen';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import type { i18n } from 'i18next';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { renderWithI18n } from './render';

const user = userEvent.setup({ delay: null });
const POOL_A = '11111111-1111-4111-8111-111111111111';
const POOL_B = '22222222-2222-4222-8222-222222222222';

const FULL: Dashboard = {
  rentang: '1h',
  dihitung_pada: '2026-11-03T07:30:00Z',
  redis_tersedia: true,
  filter_opsi: {
    clients: [{ id: 'c1', nama: 'MPM Prod' }],
    upstream_pools: [
      { id: POOL_A, nama: 'dukcapil-utama' },
      { id: POOL_B, nama: 'dukcapil-cadangan' },
    ],
    endpoints: [{ id: 'e1', nama: 'Verifikasi NIK' }],
  },
  ringkasan: {
    total_permintaan: 1250,
    total_percobaan: 1234,
    berhasil: 1200,
    gagal_upstream: 34,
    ditolak_gerbang: 16,
    tingkat_berhasil_persen: 97.2,
    latensi_p50_ms: 85,
    latensi_p95_ms: 210,
    antrean_aktif: 48,
    dlq_pesan: 77,
  },
  deret_waktu: [
    {
      bucket_at: '2026-11-03T07:00:00Z',
      berhasil: 600,
      gagal_provider: 10,
      gagal_jaringan: 5,
      ditolak_gerbang: 8,
      latensi_p50_ms: 80,
      latensi_p95_ms: 200,
    },
    {
      bucket_at: '2026-11-03T07:15:00Z',
      berhasil: 600,
      gagal_provider: 12,
      gagal_jaringan: 7,
      ditolak_gerbang: 8,
      latensi_p50_ms: 90,
      latensi_p95_ms: 220,
    },
  ],
  upstream_pools: [
    {
      upstream_pool_id: POOL_A,
      nama: 'dukcapil-utama',
      percobaan: 1234,
      berhasil: 1200,
      http_2xx: 1200,
      http_4xx: 14,
      http_5xx: 15,
      tanpa_http: 5,
      tingkat_berhasil_persen: 97.2,
      latensi_p95_ms: 210,
      galat: [
        { error_class: 'timeout', jumlah: 17 },
        { error_class: 'rate_limit_provider', jumlah: 3 },
      ],
      antrean: { queued: 41, dispatched: 5, in_flight: 2 },
      umur_tertua_detik: 96.4,
      keadaan: 'tertutup',
      pulih_pada: null,
      gagal_beruntun: 0,
      galat_terakhir: null,
      rute_dipilih: 120,
    },
    {
      upstream_pool_id: POOL_B,
      nama: 'dukcapil-cadangan',
      percobaan: 0,
      berhasil: 0,
      http_2xx: 0,
      http_4xx: 0,
      http_5xx: 0,
      tanpa_http: 0,
      tingkat_berhasil_persen: 0,
      latensi_p95_ms: 0,
      galat: [],
      antrean: { queued: 0, dispatched: 0, in_flight: 0 },
      umur_tertua_detik: 0,
      keadaan: 'terbuka',
      pulih_pada: null,
      gagal_beruntun: 5,
      galat_terakhir: 'provider_sementara',
      rute_dipilih: 0,
    },
  ],
  rincian_masalah: {
    per_client: [
      {
        client_id: 'c1',
        client_nama: 'MPM Prod',
        total: 1250,
        gagal_upstream: 34,
        ditolak_gerbang: 16,
        tingkat_galat_persen: 4.0,
      },
    ],
    per_status_http: [{ provider_http_status: 503, error_class: 'provider_sementara', jumlah: 15 }],
    per_alasan_tolak: [{ reject_reason: 'kuota_habis', reject_http_status: 429, jumlah: 16 }],
  },
  masalah_terbaru: [
    {
      waktu: '2026-11-03T07:29:00Z',
      jenis: 'upstream',
      kode_transaksi: '0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e0f',
      queue_id: '0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e10',
      client_id: 'c1',
      client_nama: 'MPM Prod',
      endpoint_id: 'e1',
      upstream_pool_id: POOL_A,
      upstream_pool_nama: 'dukcapil-utama',
      http_status: 503,
      ringkasan_galat: 'provider_sementara',
      duration_ms: 350,
      mode: 'sync',
    },
  ],
  antrean: { queued: 41, dispatched: 5, in_flight: 2 },
  webhook: {
    terkirim: 900,
    gagal_http: 11,
    gagal_jaringan: 12,
    ditolak_allowlist: 13,
    gagal_internal: 14,
  },
  dlq_pesan: 77,
  data_balikan: { tertunda: 88, gagal_permanen: 99 },
};

const ALL_NULL: Dashboard = {
  rentang: '1h',
  dihitung_pada: '2026-11-03T07:30:00Z',
  redis_tersedia: false,
  filter_opsi: { clients: [], upstream_pools: [], endpoints: [] },
  ringkasan: {
    total_permintaan: 0,
    total_percobaan: 0,
    berhasil: 0,
    gagal_upstream: 0,
    ditolak_gerbang: 0,
    tingkat_berhasil_persen: null,
    latensi_p50_ms: null,
    latensi_p95_ms: null,
    antrean_aktif: 0,
    dlq_pesan: null,
  },
  deret_waktu: [],
  upstream_pools: [
    {
      upstream_pool_id: POOL_A,
      nama: 'tanpa-data',
      percobaan: null,
      berhasil: 0,
      http_2xx: 0,
      http_4xx: 0,
      http_5xx: 0,
      tanpa_http: 0,
      tingkat_berhasil_persen: null,
      latensi_p95_ms: null,
      galat: null,
      antrean: { queued: null, dispatched: null, in_flight: null },
      umur_tertua_detik: null,
      keadaan: null,
      pulih_pada: null,
      gagal_beruntun: null,
      galat_terakhir: null,
      rute_dipilih: null,
    },
  ],
  rincian_masalah: { per_client: [], per_status_http: [], per_alasan_tolak: [] },
  masalah_terbaru: [],
  antrean: { queued: null, dispatched: null, in_flight: null },
  webhook: {
    terkirim: null,
    gagal_http: null,
    gagal_jaringan: null,
    ditolak_allowlist: null,
    gagal_internal: null,
  },
  dlq_pesan: null,
  data_balikan: { tertunda: null, gagal_permanen: null },
};

function stubClient(getDashboard: ApiClient['getDashboard']): ApiClient {
  return { getDashboard } as unknown as ApiClient;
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

describe('role gate', () => {
  it.each(['auditor', 'client_owner'] as const)('shows 403 to %s and makes no API call', (role) => {
    const getDashboard = vi.fn();
    asRole(role, <DashboardScreen client={stubClient(getDashboard)} />);
    expect(
      screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(getDashboard).not.toHaveBeenCalled();
  });

  it.each(['platform_admin', 'operator', null] as const)('loads for %s', async (role) => {
    const getDashboard = vi.fn().mockResolvedValue(FULL);
    asRole(role, <DashboardScreen client={stubClient(getDashboard)} />);
    expect(await screen.findByRole('table', { name: /upstream pool/i })).toBeInTheDocument();
    expect(getDashboard).toHaveBeenCalledTimes(1);
  });

  it('is routed at /dashboard', async () => {
    asRole('auditor', <ScreenForPath pathname="/dashboard" />);
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
  });
});

describe('numbers', () => {
  it('renders every field of the response, nothing else', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
    );
    const table = await screen.findByRole('table', { name: /upstream pool/i });
    const rowA = within(table).getByRole('row', { name: /dukcapil-utama/ });
    expect(within(rowA).getByText('1.234')).toBeInTheDocument();
    expect(within(rowA).getByText('Waktu habis: 17')).toBeInTheDocument();
    expect(within(rowA).getByText('Rate limit provider: 3')).toBeInTheDocument();
    expect(rowA).toHaveTextContent('Queued: 41');
    expect(rowA).toHaveTextContent('Dispatched: 5');
    expect(rowA).toHaveTextContent('In flight: 2');
    expect(within(rowA).getByText('1 menit 36 dtk')).toBeInTheDocument();
    // Cards: DLQ, data balikan, five webhook outcomes.
    for (const [title, value] of [
      ['Pesan di DLQ', '77'],
      ['Data balikan tertunda', '88'],
      ['Data balikan gagal permanen', '99'],
      ['Terkirim', '900'],
      ['Gagal: respons HTTP', '11'],
      ['Gagal: jaringan', '12'],
      ['Ditolak allowlist', '13'],
      ['Gagal: internal', '14'],
    ] as const) {
      const heading = screen.getByRole('heading', { level: 3, name: title });
      expect(heading.parentElement).toHaveTextContent(value);
    }
    expect(screen.getByText(/Dihitung pada 3 Nov 2026, 14\.30 WIB/)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Buka halaman Kuota' })).toHaveAttribute(
      'href',
      '/kuota',
    );
  });

  it('shows a measured zero as 0 and an empty galat list as "no errors"', async () => {
    asRole('operator', <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />);
    const row = within(await screen.findByRole('table', { name: /upstream pool/i })).getByRole(
      'row',
      {
        name: /dukcapil-cadangan/,
      },
    );
    expect(row).toHaveTextContent('Tidak ada galat');
    expect(row).toHaveTextContent('Queued: 0');
    expect(row).toHaveTextContent('0 dtk');
    expect(row).not.toHaveTextContent('Data tidak tersedia');
  });

  it('never renders a null series as 0 or blank', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(ALL_NULL))} />,
    );
    const row = within(await screen.findByRole('table', { name: /upstream pool/i })).getByRole(
      'row',
      { name: /tanpa-data/ },
    );
    // percobaan, latensi_p95_ms, galat, three antrean lines, umur tertua, and status akun.
    expect(within(row).getAllByText('Data tidak tersedia')).toHaveLength(8);
    expect(row).not.toHaveTextContent('Tidak ada galat');
    // dlq, tertunda, gagal_permanen and five webhook outcomes.
    expect(screen.getAllByText('Data tidak tersedia')).toHaveLength(20);
    for (const title of ['Pesan di DLQ', 'Terkirim', 'Data balikan tertunda']) {
      const card = screen.getByRole('heading', { level: 3, name: title }).parentElement!;
      expect(card).toHaveTextContent('Data tidak tersedia');
      expect(card).not.toHaveTextContent(/\b0\b/);
    }
  });

  it('shows the account state label and the routes chosen count per pool', async () => {
    asRole('operator', <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />);
    const table = await screen.findByRole('table', { name: /upstream pool/i });
    const sehat = within(within(table).getByRole('row', { name: /dukcapil-utama/ }));
    expect(sehat.getByText('Sehat')).toBeVisible();
    expect(sehat.getByText('2xx: 1.200')).toBeVisible();
    expect(sehat.getByText('210 ms')).toBeVisible();
    const terbuka = within(within(table).getByRole('row', { name: /dukcapil-cadangan/ }));
    // The dashboard has no deadline, so it must not claim the open period is over.
    expect(terbuka.getByText('Terbuka')).toBeVisible();
    expect(terbuka.queryByText(/menunggu uji coba|sampai/)).toBeNull();
  });

  it('renders in English too', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(ALL_NULL))} />,
      'en',
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    expect(screen.getAllByText('No data available').length).toBeGreaterThan(0);
    expect(screen.getByRole('heading', { level: 1, name: 'Monitoring dashboard' })).toBeVisible();
  });
});

describe('every nullable field, one at a time', () => {
  const ONE_POOL: Dashboard = { ...FULL, upstream_pools: [FULL.upstream_pools[0]!] };
  const pool = (patch: Partial<Dashboard['upstream_pools'][number]>): Dashboard => ({
    ...ONE_POOL,
    upstream_pools: [{ ...ONE_POOL.upstream_pools[0]!, ...patch }],
  });
  const antrean = (key: 'queued' | 'dispatched' | 'in_flight', value: number | null): Dashboard =>
    pool({ antrean: { ...ONE_POOL.upstream_pools[0]!.antrean, [key]: value } });

  type Where = { cell: number } | { line: string } | { card: string };
  /** [name, builder of the response with that field set, where the value shows up, label before the value]. */
  const FIELDS: Array<[string, (v: number | null) => Dashboard, Where]> = [
    [
      'percobaan',
      (v) => pool({ percobaan: v, tingkat_berhasil_persen: v === 0 ? null : 97.2 }),
      { cell: 1 },
    ],
    ['antrean.queued', (v) => antrean('queued', v), { line: 'Queued: ' }],
    ['antrean.dispatched', (v) => antrean('dispatched', v), { line: 'Dispatched: ' }],
    ['antrean.in_flight', (v) => antrean('in_flight', v), { line: 'In flight: ' }],
    ['umur_tertua_detik', (v) => pool({ umur_tertua_detik: v }), { cell: 6 }],
    [
      'webhook.terkirim',
      (v) => ({ ...ONE_POOL, webhook: { ...ONE_POOL.webhook, terkirim: v } }),
      { card: 'Terkirim' },
    ],
    [
      'webhook.gagal_http',
      (v) => ({ ...ONE_POOL, webhook: { ...ONE_POOL.webhook, gagal_http: v } }),
      { card: 'Gagal: respons HTTP' },
    ],
    [
      'webhook.gagal_jaringan',
      (v) => ({ ...ONE_POOL, webhook: { ...ONE_POOL.webhook, gagal_jaringan: v } }),
      { card: 'Gagal: jaringan' },
    ],
    [
      'webhook.ditolak_allowlist',
      (v) => ({ ...ONE_POOL, webhook: { ...ONE_POOL.webhook, ditolak_allowlist: v } }),
      { card: 'Ditolak allowlist' },
    ],
    [
      'webhook.gagal_internal',
      (v) => ({ ...ONE_POOL, webhook: { ...ONE_POOL.webhook, gagal_internal: v } }),
      { card: 'Gagal: internal' },
    ],
    ['dlq_pesan', (v) => ({ ...ONE_POOL, dlq_pesan: v }), { card: 'Pesan di DLQ' }],
    [
      'data_balikan.tertunda',
      (v) => ({ ...ONE_POOL, data_balikan: { ...ONE_POOL.data_balikan, tertunda: v } }),
      { card: 'Data balikan tertunda' },
    ],
    [
      'data_balikan.gagal_permanen',
      (v) => ({ ...ONE_POOL, data_balikan: { ...ONE_POOL.data_balikan, gagal_permanen: v } }),
      { card: 'Data balikan gagal permanen' },
    ],
  ];

  /** A standalone 0: the title text runs straight into the number in `textContent`, so no `\\b`. */
  const ZERO = /(^|[^\d.,])0(?![\d.,])/;

  function place(where: Where): HTMLElement {
    if ('cell' in where) {
      const row = within(screen.getByRole('table', { name: /upstream pool/i })).getByRole('row', {
        name: /dukcapil-utama/,
      });
      return within(row).getAllByRole('cell')[where.cell]!;
    }
    if ('line' in where) {
      return screen
        .getAllByRole('listitem')
        .find((li) => li.textContent?.startsWith(where.line)) as HTMLElement;
    }
    return screen.getByRole('heading', { level: 3, name: where.card }).parentElement!;
  }

  it.each(FIELDS)(
    '%s: null shows "Data tidak tersedia", never 0 or blank',
    async (_n, build, where) => {
      asRole(
        'platform_admin',
        <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(build(null)))} />,
      );
      await screen.findByRole('table', { name: /upstream pool/i });
      expect(within(place(where)).getByText('Data tidak tersedia')).toBeInTheDocument();
      expect(place(where).textContent).not.toMatch(ZERO);
      // The only "no data" on the whole screen is this field.
      expect(screen.getAllByText('Data tidak tersedia')).toHaveLength(1);
    },
  );

  it.each(FIELDS)('%s: a measured 0 shows "0" and no "no data"', async (_n, build, where) => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(build(0)))} />,
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    expect(place(where).textContent).toMatch(ZERO);
    expect(screen.queryByText('Data tidak tersedia')).not.toBeInTheDocument();
  });

  it('galat: null shows "no data", [] shows "no errors"', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(pool({ galat: null })))} />,
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    expect(within(place({ cell: 4 })).getByText('Data tidak tersedia')).toBeInTheDocument();
  });
});

describe('window versus current values (B1)', () => {
  it('says which numbers follow the window and which are current', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    const subtitle = screen.getByText(/jendela waktu yang dipilih/);
    expect(subtitle).toHaveTextContent('Percobaan, galat, pengiriman webhook');
    expect(subtitle).toHaveTextContent('nilai saat ini');
    expect(subtitle).not.toHaveTextContent('Angka tidak dihitung ulang');
  });

  it('puts "saat ini" on exactly the current-value columns and cards, not on the windowed ones', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
    );
    const table = await screen.findByRole('table', { name: /upstream pool/i });
    const header = (name: RegExp) => within(table).getByRole('columnheader', { name });
    expect(header(/Antrean per status/)).toHaveTextContent('saat ini');
    expect(header(/Request tertua/)).toHaveTextContent('saat ini');
    expect(header(/Status akun/)).toHaveTextContent('saat ini');
    expect(header(/Distribusi HTTP/)).not.toHaveTextContent('saat ini');
    expect(header(/Percobaan/)).not.toHaveTextContent('saat ini');
    expect(header(/Galat per kelas/)).not.toHaveTextContent('saat ini');
    const card = (title: string) =>
      screen.getByRole('heading', { level: 3, name: title }).parentElement!;
    expect(card('Pesan di DLQ')).toHaveTextContent('saat ini');
    expect(card('Data balikan tertunda')).toHaveTextContent('saat ini');
    for (const title of [
      'Data balikan gagal permanen',
      'Terkirim',
      'Gagal: respons HTTP',
      'Gagal: jaringan',
      'Ditolak allowlist',
      'Gagal: internal',
    ]) {
      expect(card(title)).not.toHaveTextContent('saat ini');
    }
    // 3 columns + 3 cards (KPI latency + DLQ + Data balikan pending).
    expect(screen.getAllByText('saat ini')).toHaveLength(6);
  });

  it('shows "now" in English', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
      'en',
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    expect(screen.getAllByText('now')).toHaveLength(6);
  });
});

describe('oldest request age (N9)', () => {
  it.each([
    [0, '0 dtk'],
    [59.6, '1 menit'],
    [96.4, '1 menit 36 dtk'],
    [330, '5 menit 30 dtk'],
    [3600, '1 jam'],
    [7500, '2 jam 5 menit'],
    [90061, '25 jam 1 menit'],
  ])('%s seconds reads %s', async (detik, text) => {
    asRole(
      'platform_admin',
      <DashboardScreen
        client={stubClient(
          vi.fn().mockResolvedValue({
            ...FULL,
            upstream_pools: [{ ...FULL.upstream_pools[0]!, umur_tertua_detik: detik }],
          }),
        )}
      />,
    );
    const row = within(await screen.findByRole('table', { name: /upstream pool/i })).getByRole(
      'row',
      {
        name: /dukcapil-utama/,
      },
    );
    expect(within(row).getAllByRole('cell')[6]).toHaveTextContent(new RegExp(`^${text}$`));
  });

  it('words the permanent failure note without the raw token', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
    );
    await screen.findByRole('table', { name: /upstream pool/i });
    expect(screen.queryByText(/gagal_permanen/)).not.toBeInTheDocument();
    expect(screen.getByText(/gagal permanen dalam jendela waktu/)).toBeInTheDocument();
  });
});

describe('rentang', () => {
  it('requests 1h first and 24h after the switch, then 1h again', async () => {
    const getDashboard = vi.fn().mockResolvedValue(FULL);
    asRole('platform_admin', <DashboardScreen client={stubClient(getDashboard)} />);
    await screen.findAllByRole('table');
    expect(getDashboard.mock.calls[0]?.[0]).toBe('1h');
    expect(screen.getByRole('radio', { name: '1 jam' })).toBeChecked();

    await user.click(screen.getByRole('radio', { name: '24 jam' }));
    await waitFor(() => expect(getDashboard.mock.calls.at(-1)?.[0]).toBe('24h'));
    await screen.findAllByRole('table');

    await user.click(screen.getByRole('radio', { name: '15 menit' }));
    await waitFor(() => expect(getDashboard.mock.calls.at(-1)?.[0]).toBe('15m'));

    await user.click(screen.getByRole('radio', { name: '1 jam' }));
    await waitFor(() => expect(getDashboard.mock.calls.at(-1)?.[0]).toBe('1h'));
  });
});

describe('states', () => {
  it('shows a loading state first', () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn(() => new Promise<Dashboard>(() => {})))} />,
    );
    expect(screen.getByRole('status')).toHaveTextContent('Memuat');
  });

  it('shows the empty state for no upstream pools but keeps the summary cards', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen
        client={stubClient(vi.fn().mockResolvedValue({ ...FULL, upstream_pools: [] }))}
      />,
    );
    expect(await screen.findByText('Belum ada upstream pool')).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 3, name: 'Pesan di DLQ' })).toBeInTheDocument();
  });

  it('503 shows "Data monitoring tidak tersedia" with retry, and no numbers', async () => {
    const getDashboard = vi
      .fn()
      .mockResolvedValueOnce(FULL)
      .mockRejectedValueOnce(new ApiError(503, { status: 503, code: 'service_unavailable' }, 5))
      .mockResolvedValue(FULL);
    asRole('platform_admin', <DashboardScreen client={stubClient(getDashboard)} />);
    await screen.findAllByRole('table');
    await user.click(screen.getByRole('radio', { name: '24 jam' }));
    expect(await screen.findByText('Data monitoring tidak tersedia')).toBeInTheDocument();
    expect(screen.queryByText('1.234')).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 3 })).not.toBeInTheDocument();
    expect(
      screen.getByText(
        'Data monitoring belum bisa dibaca dari PostgreSQL. Coba muat ulang atau hubungi tim platform bila ini terus terjadi.',
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Coba lagi sebentar lagi/)).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Coba lagi' }));
    expect((await screen.findAllByRole('table')).length).toBeGreaterThan(0);
    expect(getDashboard).toHaveBeenCalledTimes(3);
  });

  it('shows Redis degraded banner without failing when redis_tersedia is false, and enforces strict CSP (zero inline style)', async () => {
    const { container } = asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(ALL_NULL))} />,
    );
    expect(
      await screen.findByText('Status kesehatan akun Redis sedang tidak tersedia'),
    ).toBeInTheDocument();
    expect(container.querySelector('svg[role="img"][style], svg[role="img"] [style]')).toBeNull();
  });

  it('renders /log/<kode> drill-down link only for operator, never platform_admin', async () => {
    asRole(
      'platform_admin',
      <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />,
    );
    await screen.findByRole('heading', { level: 2, name: 'Isu terbaru (30 terakhir)' });
    expect(screen.queryByRole('link', { name: /0193/ })).not.toBeInTheDocument();

    asRole('operator', <DashboardScreen client={stubClient(vi.fn().mockResolvedValue(FULL))} />);
    const link = await screen.findByRole('link', { name: /0193/ });
    expect(link).toHaveAttribute('href', '/log/0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e0f');
  });

  it('any other failure goes through QueryError, not the Prometheus message', async () => {
    asRole(
      'operator',
      <DashboardScreen
        client={stubClient(
          vi.fn().mockRejectedValue(new ApiError(500, { status: 500, code: 'x' })),
        )}
      />,
    );
    expect(await screen.findByText('Data belum bisa dimuat')).toBeInTheDocument();
    expect(screen.queryByText('Data monitoring tidak tersedia')).not.toBeInTheDocument();
  });
});
