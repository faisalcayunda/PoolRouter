import {
  expect,
  expectNoAxeViolations,
  picuStepUp,
  sampaiSandi,
  stubKeamanan,
  stubSegar,
  stubSesi,
  stubTanpaSesi,
  test,
} from './fixtures';
import type { Page } from '@playwright/test';

/**
 * axe coverage for every screen in scope, in both languages (SHAA-203 acceptance criteria).
 *
 * The shell spec only proves the empty shell passes. These specs load each screen with data so the
 * table rows, filters and reason dialogs are on screen when axe runs — an empty table hides most of
 * the violations. The `en` pass is the one that matters for the catalogue: a wrong ARIA name or a
 * missing accessible label shows up once the copy comes from the second catalogue.
 */
const LOG_PAGE = {
  baris: [
    {
      kode_transaksi: 'TRX-2026-0042',
      client_id: 'c1',
      client_nama: 'Dukcapil Demo',
      queue_id: 'q1',
      nik: '3175********0001',
      status_akses: 'ok',
      requested_at: '2026-11-03T07:30:00.000Z',
    },
  ],
  kursor: null,
  di_luar_retensi_online: false,
};

const AUDIT_PAGE = {
  baris: [
    {
      audit_id: 'a1',
      dilakukan_pada: '2026-11-03T07:30:00.000Z',
      pengguna_id: 'budi',
      aksi: 'lihat_payload',
      hasil: 'berhasil',
      alasan: 'Cek aduan W-2026-07',
    },
  ],
  kursor: null,
};

const KUOTA = [
  {
    upstream_pool_id: '0f0f0f0f-1111-2222-3333-444444444444',
    periode_mulai: '2026-11-03T00:00:00Z',
    periode_selesai: '2026-11-03T01:00:00Z',
    rate_limit_per_jam: 1000,
    kuota_efektif: 800,
    sisa_periode: 100,
    terpakai_jam_berjalan: 700,
    terpakai_sync_jam_berjalan: 50,
    porsi_sync_maks: 100,
    dihitung_pada: '2026-11-03T07:30:00Z',
  },
];

const UPSTREAM_POOLS = [
  {
    upstream_pool_id: '0f0f0f0f-1111-2222-3333-444444444444',
    nama: 'dukcapil-utama',
    base_url: 'https://dukcapil.example.test',
    aktif: true,
    ambang_berdampingan: 4,
    batas_percobaan: 3,
    jeda_min: 200,
    jeda_maks: 800,
  },
];

/** Stub the admin API with data so every table has a row for axe to inspect. */
async function stubScreens(page: Page): Promise<void> {
  await page.route('**/admin/v1/**', async (route) => {
    const url = route.request().url();
    const json = (body: unknown) =>
      route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
        body: JSON.stringify(body),
      });

    if (url.includes('/audit-akses')) return json(AUDIT_PAGE);
    if (url.includes('/kuota')) return json(KUOTA);
    if (url.includes('/providers')) return json([]);
    if (url.includes('/upstream-pools')) return json(UPSTREAM_POOLS);
    if (url.includes('/auditor/log')) return json(LOG_PAGE);
    if (url.includes('/log')) return json(LOG_PAGE);
    return json(LOG_PAGE);
  });
  await stubSesi(page);
}

const SCREENS = [
  {
    path: '/',
    name: 'S11 log transaksi',
    heading: { id: 'Log transaksi', en: 'Transaction logs' },
    // Sejak ARC-247 layar log memuat data sendiri dan filter berlaku langsung: tidak ada tombol Cari.
    table: true,
  },
  {
    path: '/nik',
    name: 'S12 pencarian per NIK',
    heading: { id: 'Pencarian log per NIK', en: 'Search logs by NIK' },
    search: { id: 'Cari', en: 'Search' },
    // S12 needs a full NIK before the search button does anything.
    nikField: { id: 'NIK (16 digit)', en: 'NIK (16 digits)' },
  },
  {
    path: '/audit',
    name: 'S13 audit akses',
    heading: { id: 'Audit akses', en: 'Access audit' },
    search: { id: 'Cari', en: 'Search' },
  },
  { path: '/kuota', name: 'quota tracker', heading: { id: 'Kuota', en: 'Quota' } },
] as const;

const NIK = '3175000000000001';
const REASON = 'Cek tampilan untuk uji aksesibilitas';

for (const screen of SCREENS) {
  for (const bahasa of ['id', 'en'] as const) {
    test(`${screen.name} passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
      await stubScreens(page);
      // `?peran=auditor` pins the role until the session hook lands; `?bahasa=` picks the
      // catalogue. Neither changes what the stub serves, so both runs exercise the same data.
      await page.goto(`${screen.path}?peran=auditor&bahasa=${bahasa}`);

      await expect(page.getByRole('heading', { level: 1 })).toHaveText(screen.heading[bahasa]);

      if ('search' in screen) {
        if ('nikField' in screen) {
          await page.getByRole('textbox', { name: screen.nikField[bahasa] }).fill(NIK);
        }
        // Screens that record a search ask for a reason first; that dialog is where the audit rule
        // lives, so the search is driven through it rather than around it.
        await page.getByRole('button', { name: screen.search[bahasa] }).click();
        const dialog = page.getByRole('dialog');
        if (await dialog.isVisible().catch(() => false)) {
          await dialog.getByLabel(/Alasan|Reason/).fill(REASON);
          await dialog.getByRole('button', { name: screen.search[bahasa] }).click();
        }
      }

      // Wait for the data surface before axe runs: the tables have a row, the quota tracker has a
      // card. An empty screen hides most violations, so this wait is what makes the run meaningful.
      if ('search' in screen || 'table' in screen) {
        await expect(page.getByRole('cell').first()).toBeVisible();
      } else {
        await expect(page.getByText(/Terpakai|used/).first()).toBeVisible();
      }

      await expectNoAxeViolations(page);
      expect(cspViolations).toEqual([]);
    });
  }
}

/**
 * Layar konfigurasi provider dan secret (ARC-101). Hanya platform admin yang boleh membukanya,
 * jadi peran disematkan ke `platform_admin`; stub mengembalikan satu baris supaya tabel dan form
 * terisi saat axe berjalan. Route ini didaftarkan setelah catch-all sehingga dicocokkan lebih dulu.
 */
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
  data_balikan: { versi: 2 },
};

const SECRETS = [
  { nama: 'USER_ID', tersamar: true, dipakai_oleh_provider_count: 1 },
  { nama: 'KUNCI_UJI', tersamar: true, dipakai_oleh_provider_count: 0 },
];

async function stubKonfigurasi(page: Page): Promise<void> {
  await stubScreens(page);
  const json = (body: unknown) => ({
    status: 200,
    headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
    body: JSON.stringify(body),
  });
  await page.route('**/admin/v1/providers', (route) => route.fulfill(json([PROVIDER])));
  await page.route('**/admin/v1/providers/*', (route) => route.fulfill(json(PROVIDER)));
  await page.route('**/admin/v1/secrets', (route) => route.fulfill(json(SECRETS)));
}

const KONFIGURASI = [
  {
    path: '/provider',
    name: 'S02 daftar provider',
    heading: { id: 'Provider', en: 'Providers' },
    ready: (page: Page) => page.getByRole('cell').first(),
  },
  {
    path: `/provider/${PROVIDER.provider_id}`,
    name: 'S03 form provider',
    heading: { id: 'provider-contoh-a', en: 'provider-contoh-a' },
    ready: (page: Page) => page.getByLabel(/Nama provider|Provider name/),
  },
  {
    path: '/secret',
    name: 'S05 secret',
    heading: { id: 'Secret', en: 'Secrets' },
    ready: (page: Page) => page.getByRole('cell').first(),
  },
] as const;

for (const layar of KONFIGURASI) {
  for (const bahasa of ['id', 'en'] as const) {
    test(`${layar.name} passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
      await stubKonfigurasi(page);
      await page.goto(`${layar.path}?peran=platform_admin&bahasa=${bahasa}`);

      await expect(page.getByRole('heading', { level: 1 })).toHaveText(layar.heading[bahasa]);
      await expect(layar.ready(page)).toBeVisible();

      await expectNoAxeViolations(page);
      expect(cspViolations).toEqual([]);
    });
  }
}

for (const bahasa of ['id', 'en'] as const) {
  test(`S05 add-secret dialog passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubKonfigurasi(page);
    await page.goto(`/secret?peran=platform_admin&bahasa=${bahasa}`);
    await expect(page.getByRole('cell').first()).toBeVisible();

    await page
      .getByRole('button', { name: bahasa === 'id' ? 'Tambah secret' : 'Add secret' })
      .click();
    await expect(page.getByRole('dialog')).toBeVisible();

    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });
}

/**
 * Login dan dua dialog sesi (ARC-209). Layar login berdiri di luar shell dan tidak memanggil API.
 * Dialog sesi dipicu lewat stub `GET /auth/sesi` yang jatuh di dalam jendela peringatan 2 menit,
 * jadi hook membukanya saat dimuat tanpa menunggu timer.
 */
const JENDELA_MS = 110_000;

for (const bahasa of ['id', 'en'] as const) {
  test(`S01 login passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubTanpaSesi(page);
    await page.goto(`/login?bahasa=${bahasa}`);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(
      bahasa === 'id' ? 'Masuk ke akun' : 'Sign in to your account',
    );
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`S01 login with the expired-session notice passes axe in ${bahasa}`, async ({
    page,
    cspViolations,
  }) => {
    await stubTanpaSesi(page);
    await page.goto(`/login?alasan=sesi_berakhir&bahasa=${bahasa}`);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`idle session warning dialog passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubScreens(page);
    await stubSesi(page, { idleMs: JENDELA_MS });
    await page.goto(`/?peran=auditor&bahasa=${bahasa}`);
    const dialog = page.getByRole('alertdialog');
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole('button').first()).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`absolute session warning dialog passes axe in ${bahasa}`, async ({
    page,
    cspViolations,
  }) => {
    await stubScreens(page);
    await stubSesi(page, { absolutMs: JENDELA_MS });
    await page.goto(`/?peran=auditor&bahasa=${bahasa}`);
    await expect(page.getByRole('alertdialog')).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });
}

/**
 * Langkah kedua login (ARC-216, ADR-0011) dan halaman Keamanan akun. Backend dijawab stub dengan
 * nilai sintetis yang jelas palsu; axe dijalankan di setiap keadaan yang tampil.
 */
async function masukSampaiMfa(page: Page, bahasa: 'id' | 'en'): Promise<void> {
  await stubTanpaSesi(page);
  await page.route('**/admin/v1/auth/login', (route) =>
    route.fulfill({
      status: 200,
      headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
      body: JSON.stringify({ langkah: 'mfa' }),
    }),
  );
  await page.goto(`/login?bahasa=${bahasa}`);
  await page.getByRole('textbox').first().fill('a');
  await page.locator('input[type="password"]').fill('b');
  await page.locator('form button[type="submit"]').click();
}

for (const bahasa of ['id', 'en'] as const) {
  test(`S17 login second step passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await masukSampaiMfa(page, bahasa);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await expect(page.locator('input[autocomplete="one-time-code"]')).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`S17 recovery code step passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await masukSampaiMfa(page, bahasa);
    await page.getByRole('button').nth(1).click();
    await expect(page.locator('input[autocomplete="off"]')).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`Keamanan akun off and on states pass axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubKeamanan(page, { aktif: false });
    await page.goto(`/keamanan?bahasa=${bahasa}`);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await expect(page.getByRole('button', { name: /^(Aktifkan|Turn on)$/ })).toBeVisible();
    await expectNoAxeViolations(page);
    await page.unrouteAll();
    await stubKeamanan(page, { aktif: true, sisa: 2 });
    await page.goto(`/keamanan?bahasa=${bahasa}`);
    await expect(page.getByRole('button', { name: /^(Nonaktifkan|Turn off)$/ })).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`Keamanan akun enrolment steps pass axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubKeamanan(page, { aktif: false });
    await page.goto(`/keamanan?bahasa=${bahasa}`);
    await sampaiSandi(page);
    await expectNoAxeViolations(page);
    await page.locator('input[type="password"]').fill('sandi-contoh-palsu');
    await page.locator('form button[type="submit"]').click();
    await page.getByRole('img').first().waitFor();
    await expectNoAxeViolations(page);
    await page.locator('input[autocomplete="one-time-code"]').fill('123456');
    await page.locator('form button[type="submit"]').click();
    await page.getByRole('checkbox').waitFor();
    await expect(page.getByRole('list', { name: /^10 / }).getByRole('listitem')).toHaveCount(10);
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`Keamanan akun recovery codes after regenerate pass axe in ${bahasa}`, async ({
    page,
    cspViolations,
  }) => {
    await stubKeamanan(page, { aktif: true });
    await page.goto(`/keamanan?bahasa=${bahasa}`);
    await page.getByRole('button', { name: /^(Buat ulang kode|Regenerate codes)$/ }).click();
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await expectNoAxeViolations(page);
    await dialog.locator('input[type="password"]').fill('sandi-contoh-palsu');
    await dialog.locator('input[autocomplete="one-time-code"]').fill('123456');
    await dialog.getByRole('button').last().click();
    await page.getByRole('checkbox').waitFor();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`Keamanan akun disable dialog passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubKeamanan(page, { aktif: true });
    await page.goto(`/keamanan?bahasa=${bahasa}`);
    await page.getByRole('button', { name: /^(Nonaktifkan|Turn off)$/ }).click();
    await expect(page.getByRole('alertdialog')).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });

  test(`Step-up dialog passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubSegar(page);
    await page.goto(`/secret?peran=platform_admin&bahasa=${bahasa}`);
    await picuStepUp(page);
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });
}

/**
 * ui-v3 (ARC-363 §5, AC1): rute `routes.tsx` yang belum tercakup di atas, dua bahasa. Stub per path
 * supaya tabel dan form terisi saat axe berjalan; data sintetis.
 */
const UP_ID = '00000000-0000-4000-8000-0000000000b1';
const DOWN_ID = '00000000-0000-4000-8000-0000000000c1';
const ENDPOINT_ID = '00000000-0000-4000-8000-0000000000c5';
const CLIENT_ID = '00000000-0000-4000-8000-0000000000e0';

const UPSTREAM = {
  nama: 'upstream-contoh-a',
  ...UPSTREAM_POOLS[0],
  upstream_pool_id: UP_ID,
  provider_id: PROVIDER.provider_id,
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
};

const DOWNSTREAM = {
  downstream_pool_id: DOWN_ID,
  nama: 'pool-hilir-contoh',
  aktif: true,
  boleh_pinjam: false,
  prioritas: 1,
  ttl_antrean_detik: 86_400,
  upstream_pool_ids: [UP_ID],
  strategi_rute: 'urutan',
  rute: [
    {
      upstream_pool_id: UP_ID,
      prioritas_rute: 1,
      bobot: 1,
      aktif: true,
      alokasi_jenis: 'persen',
      alokasi_nilai: 25,
      sifat: 'reserved',
      boleh_pinjam: false,
    },
  ],
  alokasi_jenis: 'persen',
  alokasi_nilai: 25,
  sifat: 'reserved',
};

const ENDPOINT = {
  endpoint_id: ENDPOINT_ID,
  nama: 'Verifikasi NIK MPM',
  provider_id: PROVIDER.provider_id,
  downstream_pool_id: DOWN_ID,
  parameter_literal: { TRESHOLD: '90' },
  log_mode: 'metadata_only',
  metadata_fields: [
    {
      nama_field: 'status_penerima_manfaat',
      tipe: 'string',
      wajib: true,
      klasifikasi: 'Internal',
      kirim_ke_data_balikan: true,
      deskripsi: 'Status penerima',
    },
  ],
  config_schema_version: 1,
  endpoint_config_version: 3,
  aktif: true,
};

const CLIENT = {
  client_id: CLIENT_ID,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
};

const DASHBOARD_AXE = {
  dihitung_pada: '2026-11-03T08:59:30Z',
  upstream_pools: [
    {
      upstream_pool_id: UP_ID,
      nama: 'dukcapil-utama',
      percobaan: 1234,
      galat: [{ error_class: 'timeout', jumlah: 17 }],
      antrean: { queued: 41, dispatched: 5, in_flight: 2 },
      umur_tertua_detik: 96.4,
      keadaan: 'tertutup',
      rute_dipilih: 120,
    },
    {
      upstream_pool_id: '00000000-0000-4000-8000-0000000000b3',
      nama: 'dukcapil-baru',
      percobaan: null,
      galat: null,
      antrean: { queued: null, dispatched: null, in_flight: null },
      umur_tertua_detik: null,
      keadaan: null,
      rute_dipilih: null,
    },
  ],
  webhook: {
    terkirim: 900,
    gagal_http: 11,
    gagal_jaringan: 12,
    ditolak_allowlist: 13,
    gagal_internal: null,
  },
  dlq_pesan: 77,
  data_balikan: { tertunda: 88, gagal_permanen: null },
};

const AMBANG_AXE = [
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

async function stubSemuaRute(page: Page): Promise<void> {
  await page.route('**/admin/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname.replace('/admin/v1', '');
    const json = (body: unknown) =>
      route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
        body: JSON.stringify(body),
      });
    if (/^\/upstream-pools\/[^/]+\/kesehatan$/.test(path)) {
      return json({ keadaan: 'tertutup', alasan: null, gagal_beruntun: 0, sampai: null });
    }
    if (/^\/upstream-pools\/[^/]+$/.test(path)) return json(UPSTREAM);
    if (path.startsWith('/upstream-pools')) return json([UPSTREAM]);
    if (/^\/downstream-pools\/[^/]+$/.test(path)) return json(DOWNSTREAM);
    if (path.startsWith('/downstream-pools')) return json([DOWNSTREAM]);
    if (/^\/providers\/[^/]+$/.test(path)) return json(PROVIDER);
    if (path.startsWith('/providers')) return json([PROVIDER]);
    if (/^\/endpoints\/[^/]+$/.test(path)) return json(ENDPOINT);
    if (path.startsWith('/endpoints')) return json([ENDPOINT]);
    if (path.startsWith('/dashboard')) return json(DASHBOARD_AXE);
    if (path.startsWith('/alert/ambang')) return json(AMBANG_AXE);
    if (path.startsWith('/webhook-allowlist')) {
      return json([
        { domain: 'mpm.example.go.id', aktif: true },
        { domain: 'lama.example.go.id', aktif: false },
      ]);
    }
    if (/^\/clients\/[^/]+\/endpoints$/.test(path)) return json({ endpoint_ids: [ENDPOINT_ID] });
    if (/^\/clients\/[^/]+\/credentials$/.test(path)) {
      return json([
        {
          credential_id: '00000000-0000-4000-8000-0000000000d1',
          jenis: 'oauth2',
          status: 'aktif',
          kedaluwarsa_at: '2027-01-05T03:00:00Z',
        },
      ]);
    }
    if (/^\/clients\/[^/]+\/webhook\/log$/.test(path)) {
      return json([
        {
          request_id: '00000000-0000-4000-8000-0000000000f1',
          sent_at: '2026-11-03T07:30:00.000Z',
          hasil: 'gagal_http',
          http_status: 503,
          error_class: 'provider_sementara',
          secret_versi: 2,
        },
      ]);
    }
    if (/^\/clients\/[^/]+\/webhook$/.test(path)) {
      return json({
        aktif: true,
        webhook_url: 'https://client.example.test/hook',
        secret_versi: 2,
      });
    }
    if (/^\/clients\/[^/]+$/.test(path)) return json(CLIENT);
    if (path.startsWith('/clients')) return json([CLIENT]);
    return json(LOG_PAGE);
  });
  await stubSesi(page, { peran: 'platform_admin' });
}

const RUTE_V3 = [
  { name: 'S11 detail log', path: '/log/TRX-2026-0042', peran: 'operator' },
  { name: 'S03 provider baru', path: '/provider/baru', peran: 'platform_admin' },
  { name: 'allowlist webhook', path: '/webhook-allowlist', peran: 'platform_admin' },
  { name: 'dashboard monitoring', path: '/dashboard', peran: 'platform_admin' },
  { name: 'dashboard monitoring (operator)', path: '/dashboard', peran: 'operator' },
  { name: 'ambang alert', path: '/alert', peran: 'platform_admin' },
  { name: 'ambang alert (operator, hanya baca)', path: '/alert', peran: 'operator' },
  { name: 'S04b daftar endpoint', path: '/endpoint', peran: 'platform_admin' },
  { name: 'S04b form endpoint', path: `/endpoint/${ENDPOINT_ID}`, peran: 'platform_admin' },
  { name: 'S04b endpoint baru', path: '/endpoint/baru', peran: 'platform_admin' },
  { name: 'S08 daftar client', path: '/client', peran: 'platform_admin' },
  { name: 'S08 detail client', path: `/client/${CLIENT_ID}`, peran: 'platform_admin' },
  {
    name: 'S08b kredensial client',
    path: `/client/${CLIENT_ID}/kredensial`,
    peran: 'platform_admin',
  },
  { name: 'S09 webhook client', path: `/client/${CLIENT_ID}/webhook`, peran: 'platform_admin' },
  { name: 'S06 daftar upstream', path: '/upstream', peran: 'platform_admin' },
  { name: 'S06 form upstream', path: `/upstream/${UP_ID}`, peran: 'platform_admin' },
  { name: 'S06 upstream baru', path: '/upstream/baru', peran: 'platform_admin' },
  { name: 'S07 daftar downstream', path: '/downstream', peran: 'platform_admin' },
  { name: 'S07 form downstream', path: `/downstream/${DOWN_ID}`, peran: 'platform_admin' },
  { name: 'S07 downstream baru', path: '/downstream/baru', peran: 'platform_admin' },
  { name: 'not found', path: '/halaman-tidak-ada', peran: 'platform_admin' },
] as const;

for (const rute of RUTE_V3) {
  for (const bahasa of ['id', 'en'] as const) {
    test(`${rute.name} passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
      await stubSemuaRute(page);
      await page.goto(`${rute.path}?peran=${rute.peran}&bahasa=${bahasa}`);
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await expect(page.getByText(/^(Memuat…|Loading…)$/).filter({ visible: true })).toHaveCount(0);
      await expectNoAxeViolations(page);
      expect(cspViolations).toEqual([]);
    });
  }
}

/**
 * Dashboard monitoring: keadaan 503 (Prometheus tidak tersedia) dan kosong, serta dialog ubah
 * ambang alert dengan galat tampil. Tiap keadaan dijalankan lewat axe dalam dua bahasa.
 */
const KEADAAN_DASHBOARD = [
  {
    name: 'dashboard 503',
    respons: {
      status: 503,
      headers: {
        'content-type': 'application/problem+json',
        'cache-control': 'no-store',
        'retry-after': '5',
      },
      body: JSON.stringify({
        title: 'Service Unavailable',
        status: 503,
        code: 'service_unavailable',
      }),
    },
    teks: { id: 'Data monitoring tidak tersedia', en: 'Monitoring data is unavailable' },
  },
  {
    name: 'dashboard kosong',
    respons: {
      status: 200,
      headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
      body: JSON.stringify({ ...DASHBOARD_AXE, upstream_pools: [] }),
    },
    teks: { id: 'Belum ada upstream pool', en: 'No upstream pools yet' },
  },
] as const;

for (const keadaan of KEADAAN_DASHBOARD) {
  for (const bahasa of ['id', 'en'] as const) {
    test(`${keadaan.name} passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
      await stubSemuaRute(page);
      await page.route('**/admin/v1/dashboard**', (route) => route.fulfill(keadaan.respons));
      await page.goto(`/dashboard?peran=platform_admin&bahasa=${bahasa}`);
      await expect(page.getByText(keadaan.teks[bahasa])).toBeVisible();
      await expectNoAxeViolations(page);
      expect(cspViolations).toEqual([]);
    });
  }
}

for (const bahasa of ['id', 'en'] as const) {
  test(`dialog ubah ambang alert passes axe in ${bahasa}`, async ({ page, cspViolations }) => {
    await stubSemuaRute(page);
    await page.goto(`/alert?peran=platform_admin&bahasa=${bahasa}`);
    await page
      .getByRole('button', {
        name:
          bahasa === 'id'
            ? 'Ubah ambang Peringatan bila kuota terpakai mencapai'
            : 'Edit threshold Warning when quota used reaches',
      })
      .click();
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    // Kirim kosong supaya galat bidang (nilai dan alasan) ikut dipindai.
    await dialog.getByLabel(bahasa === 'id' ? /^Nilai baru/ : /^New value/).fill('');
    await dialog
      .getByRole('button', { name: bahasa === 'id' ? 'Simpan ambang' : 'Save threshold' })
      .click();
    await expect(dialog.locator('[data-invalid]').first()).toBeVisible();
    await expectNoAxeViolations(page);
    expect(cspViolations).toEqual([]);
  });
}
