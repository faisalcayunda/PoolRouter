import {
  expect,
  picuStepUp,
  sampaiPemulihan,
  sampaiQr,
  stubKeamanan,
  stubSegar,
  stubSesi,
  stubTanpaSesi,
  test,
  tungguAnimasiSelesai,
} from './fixtures';
import type { Locator, Page } from '@playwright/test';

/**
 * Visual evidence at six widths (handoff spec section 4 / AC 1; ui-v3 ARC-363 §8 menambah 390).
 *
 * Widths: 1440 (expanded), 1024 (drawer modal sejak UI v2), 768 (medium), 390 (compact, ui-v3), 375
 * (compact), 320 (compact). Every
 * screenshot lands in `e2e/screenshots/<layar>@<lebar>.png`; the file name is the contract, so a
 * reviewer can open the folder and check a screen at a glance.
 *
 * The role is pinned with `?peran=` — the seam exists only in a build made for this suite
 * (`vite build --mode playwright`), which is what `make e2e` builds.
 *
 * The CSS custom property check after each shot is deliberate: a screenshot of an unstyled page is
 * worthless evidence, and its `text-align` (`start`) cannot collide with anything sensible.
 */
const WIDTHS = [1440, 1024, 768, 390, 375, 320] as const;

const LOG_PAGE = {
  baris: [
    {
      kode_transaksi: 'TRX-2026-0042',
      client_id: 'c1',
      client_nama: 'Dukcapil Demo',
      queue_id: 'a3f1c2d4-0000-4000-8000-000000000001',
      nik: '3175********0001',
      status_akses: 'ok',
      requested_at: '2026-11-03T07:30:00.000Z',
    },
    {
      kode_transaksi: 'TRX-2026-0043',
      client_id: 'c1',
      client_nama: 'Dukcapil Demo',
      queue_id: 'a3f1c2d4-0000-4000-8000-000000000002',
      nik: '3175********0002',
      status_akses: 'timeout',
      requested_at: '2026-11-03T07:31:00.000Z',
    },
  ],
  kursor: null,
  di_luar_retensi_online: false,
};

const PAYLOAD = {
  request_id: '0b6f2a1e-0000-4000-8000-000000000000',
  kode_transaksi: 'TRX-2026-0042',
  status_akses: 'ok',
  requested_at: '2026-11-03T07:30:00.000Z',
  input: { nik: '3175000000000001' },
  metadata: { client_id: 'c1' },
  hasil: { status: 'sesuai' },
};

const AUDIT_PAGE = {
  baris: [
    {
      audit_id: 'a1',
      dilakukan_pada: '2026-11-03T07:30:00.000Z',
      pengguna_id: '8f1c2d4e-0000-4000-8000-000000000001',
      aksi: 'lihat_payload',
      hasil: 'berhasil',
      alasan: 'Cek aduan W-2026-07',
    },
  ],
  kursor: null,
};

const QUOTA = [
  {
    upstream_pool_id: '9c1f2a3b-0000-4000-8000-000000000001',
    kuota_harian: 5000,
    kuota_efektif: 4800,
    sisa_periode: 3200,
    terpakai_periode: 1600,
    terpakai_jam_berjalan: 120,
    terpakai_sync_jam_berjalan: 40,
    porsi_sync_maks: 200,
    rate_limit_per_jam: 300,
    periode_mulai: '2026-11-03T00:00:00.000Z',
    periode_selesai: '2026-11-03T23:59:59.000Z',
    dihitung_pada: '2026-11-03T07:30:00.000Z',
  },
];

/**
 * Jam dibekukan supaya layar yang memakai "hari ini" (rentang tanggal log dan audit) tidak berubah
 * tiap hari. Hanya `Date` yang dibekukan; timer tetap jalan. Sesuai data sintetis 3 Nov 2026.
 */
const JAM_BEKU = new Date('2026-11-03T09:00:00.000Z');

async function stub(page: Page, logPage: unknown = LOG_PAGE) {
  await page.clock.setFixedTime(JAM_BEKU);
  await page.route('**/admin/v1/**', async (route) => {
    const url = route.request().url();
    // R-16: the payload answer must state `no-store`; the client rejects one that omits it.
    const json = (body: unknown, headers: Record<string, string> = {}) =>
      route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify(body),
        headers,
      });

    if (url.includes('/payload')) return json(PAYLOAD, { 'cache-control': 'no-store' });
    if (url.includes('/audit')) return json(AUDIT_PAGE);
    if (url.includes('/kuota')) return json(QUOTA);
    if (url.includes('/providers')) return json([]);
    if (url.includes('/upstream')) return json([]);
    return json(logPage);
  });
  await stubSesi(page);
}

/** Assert the stylesheet is live, then freeze the animations so the shot is deterministic. */
async function settle(page: Page) {
  // No inline <style>: the production CSP forbids it, and the screenshot call disables animations.
  const align = await page.evaluate(() =>
    getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary'),
  );
  expect(align.trim(), 'stylesheet M3 tidak termuat').not.toBe('');
  await page.evaluate(() => document.fonts.ready);
}

async function shoot(page: Page, screen: string, width: number) {
  await page.setViewportSize({ width, height: 900 });
  await settle(page);
  // Section 4: no width scrolls the page itself. A table that needs more room scrolls inside its
  // own region; the document staying at the viewport is what keeps "Diminta pada" and the payload
  // action on screen at 1024.
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow, `dokumen melebar ${overflow}px pada ${width}px`).toBeLessThanOrEqual(0);
  // Medan rentang tanggal hanya boleh membungkus pada lebar compact; di 1024 ke atas satu baris 40 px
  // dan seluruh isinya (termasuk tombol kalender 32 px) berada di dalam batas medan.
  if (width >= 1024) {
    const medan = await page.evaluate(() =>
      Array.from(document.querySelectorAll('[data-testid="date-range-field"]')).map((el) => {
        const g = el.getBoundingClientRect();
        const t = el.querySelector('button')?.getBoundingClientRect();
        return {
          tinggi: Math.round(g.height),
          tombolKanan: t ? t.right : Infinity,
          grupKanan: g.right,
          luap: el.scrollWidth - el.clientWidth,
        };
      }),
    );
    if (screen.startsWith('log-') || screen === 'audit-akses') {
      expect(medan.length, `tidak ada medan rentang pada ${screen}@${width}`).toBeGreaterThan(0);
    }
    for (const m of medan) {
      expect(m.tinggi, `tinggi medan rentang pada ${width}px`).toBe(40);
      expect(m.tombolKanan, `tombol kalender keluar medan pada ${width}px`).toBeLessThanOrEqual(
        m.grupKanan,
      );
      expect(m.luap, `isi medan rentang meluap ${m.luap}px pada ${width}px`).toBeLessThanOrEqual(0);
    }
  }
  await tungguAnimasiSelesai(page);
  await page.screenshot({
    path: `e2e/screenshots/${screen}@${width}.png`,
    fullPage: true,
    animations: 'disabled',
  });
}

for (const width of WIDTHS) {
  test.describe(`bukti visual @${width}`, () => {
    test.describe.configure({ mode: 'serial' });

    test(`S11 log transaksi (operator) @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/?peran=operator');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await expect(page.getByRole('link', { name: 'TRX-2026-0042' })).toBeVisible();
      await shoot(page, 'log-operator', width);
    });

    test(`S11 log transaksi (auditor) @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/?peran=auditor');
      await expect(page.getByRole('link', { name: 'TRX-2026-0042' })).toBeVisible();
      await shoot(page, 'log-auditor', width);
    });

    test(`dialog payload @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/?peran=auditor');
      await page.getByRole('button', { name: 'Lihat payload — TRX-2026-0042' }).click();
      const dialog = page.getByRole('dialog', { name: 'Alasan membuka payload' });
      await expect(dialog.getByRole('heading', { name: 'Alasan membuka payload' })).toBeVisible();
      await dialog.getByLabel('Alasan membuka payload').fill('Cek aduan W-2026-07');
      await dialog.getByRole('button', { name: 'Lihat payload' }).click();
      await expect(
        page
          .getByRole('dialog', { name: 'Payload transaksi' })
          .getByRole('heading', { name: 'Ringkasan transaksi' }),
      ).toBeVisible();
      await shoot(page, 'dialog-payload', width);
    });

    test(`S12 pencarian NIK @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/nik?peran=auditor');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await shoot(page, 'cari-nik', width);
    });

    test(`S13 audit akses @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/audit?peran=auditor');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await shoot(page, 'audit-akses', width);
    });

    test(`S06 kuota @${width}`, async ({ page }) => {
      await stub(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/kuota?peran=operator');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await shoot(page, 'kuota', width);
    });
  });
}

/**
 * Layar detail provider per tab (S03a Umum, S03 Template, S04 Parameter, S03b Respons; ARC-252).
 * Hanya 1440 dan 375: lebar yang dipakai frame Penpot. Data sintetis; peran platform_admin.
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
  parameters: [
    { nama: 'NIK', rule: { jenis: 'panjang', panjang_min: 16, panjang_maks: 16 } },
    { nama: 'tanggal_lahir', rule: { jenis: 'format_tanggal', format_tanggal: 'yyyy-MM-dd' } },
    { nama: 'TRESHOLD', nilai: '90' },
  ],
  respons_skema: { status: 'string' },
  data_balikan: { versi: 2 },
};

const PROVIDER_TABS = [
  { tab: 'Umum', berkas: 'provider-umum' },
  { tab: 'Template', berkas: 'provider-template' },
  { tab: 'Parameter', berkas: 'provider-rule' },
  { tab: 'Respons', berkas: 'provider-skema' },
] as const;

for (const width of [1440, 375] as const) {
  test.describe(`bukti visual provider @${width}`, () => {
    test.describe.configure({ mode: 'serial' });

    for (const { tab, berkas } of PROVIDER_TABS) {
      test(`detail provider tab ${tab} @${width}`, async ({ page }) => {
        await stub(page);
        await page.route('**/admin/v1/providers/*', (route) =>
          route.fulfill({
            status: 200,
            headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
            body: JSON.stringify(PROVIDER),
          }),
        );
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`/provider/${PROVIDER.provider_id}?peran=platform_admin`);
        await expect(page.getByRole('heading', { level: 1 })).toHaveText('provider-contoh-a');
        await page.getByRole('tab', { name: tab }).click();
        await shoot(page, berkas, width);
      });
    }
  });
}

/**
 * ui-v3 (ARC-363 §5, AC1/AC5): setiap rute `routes.tsx` plus Login dan MFA di 1440 dan 390. Nama
 * berkas `v3-<layar>@<lebar>.png`. Fixture disalin dari `layout.spec.ts` karena Scope S4 tidak
 * membolehkan modul e2e bersama baru; datanya sintetis.
 */
const PROVIDER_ID_V3 = '00000000-0000-4000-8000-0000000000a1';
const UP_ID = '00000000-0000-4000-8000-0000000000b1';
const DOWN_ID = '00000000-0000-4000-8000-0000000000c1';
const ENDPOINT_ID = '00000000-0000-4000-8000-0000000000c5';
const CLIENT_ID = '00000000-0000-4000-8000-0000000000e0';

const LOG_V3 = {
  baris: [
    {
      kode_transaksi: 'TRX-2026-0042',
      client_id: CLIENT_ID,
      client_nama: 'Aplikasi Contoh A',
      queue_id: 'a3f1c2d4-0000-4000-8000-000000000001',
      nik: '3175********0001',
      status_akses: 'ok',
      requested_at: '2026-11-03T07:30:00.000Z',
    },
  ],
  kursor: null,
  di_luar_retensi_online: false,
};

const AUDIT_V3 = {
  baris: [
    {
      audit_id: 'a1',
      dilakukan_pada: '2026-11-03T07:30:00.000Z',
      pengguna_id: '8f1c2d4e-0000-4000-8000-000000000001',
      aksi: 'lihat_payload',
      hasil: 'berhasil',
      alasan: 'Cek aduan W-2026-07',
    },
  ],
  kursor: null,
};

const QUOTA_V3 = [
  {
    upstream_pool_id: UP_ID,
    kuota_harian: 5000,
    kuota_efektif: 4800,
    sisa_periode: 3200,
    terpakai_periode: 1600,
    terpakai_jam_berjalan: 120,
    terpakai_sync_jam_berjalan: 40,
    porsi_sync_maks: 200,
    rate_limit_per_jam: 300,
    periode_mulai: '2026-11-03T00:00:00.000Z',
    periode_selesai: '2026-11-03T23:59:59.000Z',
    dihitung_pada: '2026-11-03T07:30:00.000Z',
  },
];

const PROVIDER_V3 = {
  provider_id: PROVIDER_ID_V3,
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

const UPSTREAM = {
  nama: 'upstream-contoh-a',
  upstream_pool_id: UP_ID,
  provider_id: PROVIDER_ID_V3,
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
  provider_id: PROVIDER_ID_V3,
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

const SECRETS = [{ nama: 'USER_ID', tersamar: true, dipakai_oleh_provider_count: 1 }];

const CLIENT = {
  client_id: CLIENT_ID,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
};

const CREDS = [
  {
    credential_id: '00000000-0000-4000-8000-0000000000d1',
    jenis: 'oauth2',
    status: 'aktif',
    kedaluwarsa_at: '2027-01-05T03:00:00Z',
  },
];

const ALLOWLIST = [
  { domain: 'mpm.example.go.id', aktif: true },
  { domain: 'lama.example.go.id', aktif: false },
];

const WEBHOOK = { aktif: true, webhook_url: 'https://client.example.test/hook', secret_versi: 2 };

/** Dashboard monitoring (US-11): satu pool lengkap, satu pool dengan seri `null`, satu pool nol terukur. */
const DASHBOARD = {
  dihitung_pada: '2026-11-03T08:59:30Z',
  upstream_pools: [
    {
      upstream_pool_id: UP_ID,
      nama: 'dukcapil-utama',
      percobaan: 1234,
      galat: [
        { error_class: 'timeout', jumlah: 17 },
        { error_class: 'rate_limit_provider', jumlah: 3 },
      ],
      antrean: { queued: 41, dispatched: 5, in_flight: 2 },
      umur_tertua_detik: 96.4,
      keadaan: 'tertutup',
      rute_dipilih: 120,
    },
    {
      upstream_pool_id: '00000000-0000-4000-8000-0000000000b2',
      nama: 'dukcapil-cadangan',
      percobaan: 0,
      galat: [],
      antrean: { queued: 0, dispatched: 0, in_flight: 0 },
      umur_tertua_detik: 0,
      keadaan: 'terbuka',
      rute_dipilih: 0,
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

const AMBANG = [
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

const WEBHOOK_LOG = [
  {
    request_id: '00000000-0000-4000-8000-0000000000f1',
    sent_at: '2026-11-03T07:30:00.000Z',
    hasil: 'gagal_http',
    http_status: 503,
    error_class: 'provider_sementara',
    secret_versi: 2,
  },
];

/** Satu stub untuk semua path admin; jawaban dipilih dari path, bukan urutan pemanggilan. */
async function stubSemua(page: Page, peran: string): Promise<void> {
  await page.clock.setFixedTime(JAM_BEKU);
  await page.route('**/admin/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname.replace('/admin/v1', '');
    const json = (body: unknown) =>
      route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
        body: JSON.stringify(body),
      });
    if (/\/pratinjau-(nonaktif|cabut)$/.test(path)) {
      return json({
        akan_cancelled: 7,
        akan_failed: 3,
        dihitung_pada: '2026-11-03T07:30:00.000Z',
        dipakai_oleh_downstream_pool_count: 2,
        upstream_aktif_terakhir_untuk: path.startsWith('/upstream-pools')
          ? [{ downstream_pool_id: DOWN_ID, nama: 'pool-hilir-contoh' }]
          : null,
      });
    }
    if (path.startsWith('/auditor/audit-akses')) return json(AUDIT_V3);
    if (path.startsWith('/kuota')) return json(QUOTA_V3);
    if (path.startsWith('/dashboard')) return json(DASHBOARD);
    if (path.startsWith('/alert/ambang')) return json(AMBANG);
    if (/^\/upstream-pools\/[^/]+\/kesehatan$/.test(path)) {
      return json({ keadaan: 'tertutup', alasan: null, gagal_beruntun: 0, sampai: null });
    }
    if (/^\/upstream-pools\/[^/]+$/.test(path)) return json(UPSTREAM);
    if (path.startsWith('/upstream-pools')) return json([UPSTREAM]);
    if (/^\/downstream-pools\/[^/]+$/.test(path)) return json(DOWNSTREAM);
    if (path.startsWith('/downstream-pools')) return json([DOWNSTREAM]);
    if (/^\/providers\/[^/]+$/.test(path)) return json(PROVIDER_V3);
    if (path.startsWith('/providers')) return json([PROVIDER_V3]);
    if (/^\/endpoints\/[^/]+$/.test(path)) return json(ENDPOINT);
    if (path.startsWith('/endpoints')) return json([ENDPOINT]);
    if (path.startsWith('/secrets')) return json(SECRETS);
    if (path.startsWith('/webhook-allowlist')) return json(ALLOWLIST);
    if (/^\/clients\/[^/]+\/endpoints$/.test(path)) return json({ endpoint_ids: [ENDPOINT_ID] });
    if (/^\/clients\/[^/]+\/credentials$/.test(path)) return json(CREDS);
    if (/^\/clients\/[^/]+\/webhook\/log$/.test(path)) return json(WEBHOOK_LOG);
    if (/^\/clients\/[^/]+\/webhook$/.test(path)) return json(WEBHOOK);
    if (/^\/clients\/[^/]+$/.test(path)) return json(CLIENT);
    if (path.startsWith('/clients')) return json([CLIENT]);
    return json(LOG_V3);
  });
  await stubSesi(page, { peran });
}

const RUTE_V3 = [
  { berkas: 'v3-log', path: '/', peran: 'operator' },
  { berkas: 'v3-log-detail', path: '/log/TRX-2026-0042', peran: 'operator' },
  { berkas: 'v3-nik', path: '/nik', peran: 'auditor' },
  { berkas: 'v3-audit', path: '/audit', peran: 'auditor' },
  { berkas: 'v3-kuota', path: '/kuota', peran: 'operator' },
  { berkas: 'v3-dashboard', path: '/dashboard', peran: 'platform_admin' },
  { berkas: 'v3-alert', path: '/alert', peran: 'platform_admin' },
  { berkas: 'v3-provider', path: '/provider', peran: 'platform_admin' },
  { berkas: 'v3-provider-form', path: `/provider/${PROVIDER_ID_V3}`, peran: 'platform_admin' },
  { berkas: 'v3-provider-baru', path: '/provider/baru', peran: 'platform_admin' },
  { berkas: 'v3-endpoint', path: '/endpoint', peran: 'platform_admin' },
  { berkas: 'v3-endpoint-form', path: `/endpoint/${ENDPOINT_ID}`, peran: 'platform_admin' },
  { berkas: 'v3-endpoint-baru', path: '/endpoint/baru', peran: 'platform_admin' },
  { berkas: 'v3-secret', path: '/secret', peran: 'platform_admin' },
  { berkas: 'v3-webhook-allowlist', path: '/webhook-allowlist', peran: 'platform_admin' },
  { berkas: 'v3-client', path: '/client', peran: 'platform_admin' },
  { berkas: 'v3-client-detail', path: `/client/${CLIENT_ID}`, peran: 'platform_admin' },
  {
    berkas: 'v3-client-kredensial',
    path: `/client/${CLIENT_ID}/kredensial`,
    peran: 'platform_admin',
  },
  { berkas: 'v3-client-webhook', path: `/client/${CLIENT_ID}/webhook`, peran: 'platform_admin' },
  { berkas: 'v3-upstream', path: '/upstream', peran: 'platform_admin' },
  { berkas: 'v3-upstream-form', path: `/upstream/${UP_ID}`, peran: 'platform_admin' },
  { berkas: 'v3-upstream-baru', path: '/upstream/baru', peran: 'platform_admin' },
  { berkas: 'v3-downstream', path: '/downstream', peran: 'platform_admin' },
  { berkas: 'v3-downstream-form', path: `/downstream/${DOWN_ID}`, peran: 'platform_admin' },
  { berkas: 'v3-downstream-baru', path: '/downstream/baru', peran: 'platform_admin' },
  { berkas: 'v3-notfound', path: '/halaman-tidak-ada', peran: 'platform_admin' },
] as const;

/** Kolom alasan dan tombol Batal serta konfirmasi berada utuh di viewport (tidak terpotong di 390). */
async function expectFooterInViewport(
  page: Page,
  dialog: Locator,
  alasan: string,
  konfirmasi: string,
): Promise<void> {
  const vp = page.viewportSize()!;
  for (const [label, el] of [
    ['kolom alasan', dialog.getByLabel(alasan, { exact: true })],
    ['tombol Batal', dialog.getByRole('button', { name: 'Batal', exact: true })],
    [`tombol ${konfirmasi}`, dialog.getByRole('button', { name: konfirmasi, exact: true })],
  ] as const) {
    await expect(el, label).toBeInViewport({ ratio: 1 });
    const box = await el.boundingBox();
    expect(box!.x + box!.width, `${label} melewati tepi kanan ${vp.width}px`).toBeLessThanOrEqual(
      vp.width + 0.5,
    );
  }
}

for (const width of [1440, 390] as const) {
  test.describe(`bukti visual ui-v3 @${width}`, () => {
    for (const rute of RUTE_V3) {
      test(`${rute.berkas} @${width}`, async ({ page }) => {
        await stubSemua(page, rute.peran);
        await page.setViewportSize({ width, height: 900 });
        await page.goto(`${rute.path}?peran=${rute.peran}`);
        await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
        await expect(page.getByText(/^(Memuat…|Loading…)$/).filter({ visible: true })).toHaveCount(
          0,
        );
        await shoot(page, rute.berkas, width);
      });
    }

    test(`v3-dialog-upstream @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/upstream?peran=platform_admin');
      await page.getByRole('button', { name: /Nonaktifkan upstream pool/ }).click();
      const dialog = page.getByRole('dialog', { name: 'Nonaktifkan upstream pool?' });
      await expect(
        dialog.getByText(/Request yang belum diteruskan tidak dibatalkan/),
      ).toBeVisible();
      await shoot(page, 'v3-dialog-upstream', width);
    });

    test(`v3-dialog-provider @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/provider/${PROVIDER_ID_V3}?peran=platform_admin`);
      await page.getByRole('button', { name: 'Nonaktifkan provider' }).click();
      const dialog = page.getByRole('dialog', { name: 'Nonaktifkan provider?' });
      await expect(dialog.getByText(/Rute langsung pulih/)).toBeVisible();
      await shoot(page, 'v3-dialog-provider', width);
    });

    test(`v3-dialog-client-k20 @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/client/${CLIENT_ID}?peran=platform_admin`);
      await page.getByRole('button', { name: 'Nonaktifkan client' }).click();
      const dialog = page.getByRole('dialog', { name: 'Nonaktifkan client?' });
      await expect(
        dialog.getByText('Semua request milik client ini ikut terdampak.'),
      ).toBeVisible();
      await expect(dialog.getByText(/7 request menunggu akan dibatalkan/)).toBeVisible();
      await expectFooterInViewport(page, dialog, 'Alasan', 'Nonaktifkan client');
      await shoot(page, 'v3-dialog-client-k20', width);
    });

    test(`v3-dialog-credential-revoke @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/client/${CLIENT_ID}/kredensial?peran=platform_admin`);
      await page
        .getByRole('button', { name: /Cabut kredensial/ })
        .first()
        .click();
      const dialog = page.getByRole('dialog', { name: 'Cabut kredensial?' });
      await expect(dialog.getByText(/Pencabutan tidak bisa dibatalkan/)).toBeVisible();
      await expect(dialog.getByText(/7 request menunggu akan dibatalkan/)).toBeVisible();
      await expectFooterInViewport(page, dialog, 'Alasan', 'Cabut kredensial');
      await shoot(page, 'v3-dialog-credential-revoke', width);
    });

    test(`v3-dialog-payload-alasan @${width}`, async ({ page }) => {
      await stubSemua(page, 'auditor');
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/?peran=auditor');
      await page.getByRole('button', { name: 'Lihat payload — TRX-2026-0042' }).click();
      const dialog = page.getByRole('dialog', { name: 'Alasan membuka payload' });
      await expect(
        dialog.getByText('Wajib diisi. Pembukaan payload tercatat di audit.'),
      ).toBeVisible();
      await expectFooterInViewport(page, dialog, 'Alasan membuka payload', 'Lihat payload');
      await shoot(page, 'v3-dialog-payload-alasan', width);
    });

    test(`v3-dashboard-503 @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.route('**/admin/v1/dashboard**', (route) =>
        route.fulfill({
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
        }),
      );
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/dashboard?peran=platform_admin');
      await expect(page.getByText('Data monitoring tidak tersedia')).toBeVisible();
      await shoot(page, 'v3-dashboard-503', width);
    });

    test(`v3-dashboard-kosong @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.route('**/admin/v1/dashboard**', (route) =>
        route.fulfill({
          status: 200,
          headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
          body: JSON.stringify({ ...DASHBOARD, upstream_pools: [] }),
        }),
      );
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/dashboard?peran=platform_admin');
      await expect(page.getByText('Belum ada upstream pool')).toBeVisible();
      await shoot(page, 'v3-dashboard-kosong', width);
    });

    test(`v3-dialog-alert @${width}`, async ({ page }) => {
      await stubSemua(page, 'platform_admin');
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/alert?peran=platform_admin');
      await page
        .getByRole('button', { name: 'Ubah ambang Peringatan bila kuota terpakai mencapai' })
        .click();
      const dialog = page.getByRole('dialog', {
        name: 'Ubah ambang: Peringatan bila kuota terpakai mencapai',
      });
      await expect(dialog.getByText(/Tidak ada notifikasi yang dikirim/)).toBeVisible();
      await expectFooterInViewport(page, dialog, 'Alasan perubahan', 'Simpan ambang');
      await shoot(page, 'v3-dialog-alert', width);
    });

    test(`v3-login @${width}`, async ({ page }) => {
      await stubTanpaSesi(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/login');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await expect(page.locator('input[type="password"]')).toBeVisible();
      await shoot(page, 'v3-login', width);
    });

    test(`v3-login-sso @${width}`, async ({ page }) => {
      await stubTanpaSesi(page);
      await page.route('**/admin/v1/auth/metode', (route) =>
        route.fulfill({
          status: 200,
          headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
          body: JSON.stringify({ sso: true, password: 'semua' }),
        }),
      );
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/login');
      await expect(page.getByRole('link', { name: 'Masuk' })).toBeVisible();
      await expect(page.locator('input[type="password"]')).toHaveCount(0);
      await shoot(page, 'v3-login-sso', width);
    });

    test(`v3-mfa @${width}`, async ({ page }) => {
      await stubTanpaSesi(page);
      await page.route('**/admin/v1/auth/login', (route) =>
        route.fulfill({
          status: 200,
          headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
          body: JSON.stringify({ langkah: 'mfa' }),
        }),
      );
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/login');
      await page.getByRole('textbox').first().fill('a');
      await page.locator('input[type="password"]').fill('b');
      await page.locator('form button[type="submit"]').click();
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await expect(page.locator('input[type="password"]')).toHaveCount(0);
      await shoot(page, 'v3-mfa', width);
    });
  });
}

/**
 * Keamanan akun (ADR-0011): tujuh keadaan di 1440 dan 390. Jam dibekukan di 3 Nov 2026 oleh
 * `stubKeamanan`; semua nilai MFA sintetis.
 */
for (const width of [1440, 390] as const) {
  test.describe(`bukti visual keamanan @${width}`, () => {
    test(`v3-keamanan-nonaktif @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: false });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await expect(page.getByRole('heading', { level: 1, name: 'Keamanan akun' })).toBeVisible();
      await expect(page.getByText('Nonaktif')).toBeVisible();
      await shoot(page, 'v3-keamanan-nonaktif', width);
    });

    test(`v3-keamanan-aktif @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: true, sisa: 2 });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await expect(page.getByText('Aktif sejak 3 Nov 2026')).toBeVisible();
      await shoot(page, 'v3-keamanan-aktif', width);
    });

    test(`v3-keamanan-sandi @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: false });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await page.getByRole('button', { name: 'Aktifkan' }).click();
      await expect(page.getByRole('heading', { name: 'Konfirmasi kata sandi' })).toBeVisible();
      await shoot(page, 'v3-keamanan-sandi', width);
    });

    test(`v3-keamanan-qr @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: false });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await sampaiQr(page);
      await expect(page.getByRole('heading', { name: 'Pindai kode QR' })).toBeVisible();
      await shoot(page, 'v3-keamanan-qr', width);
    });

    test(`v3-keamanan-pemulihan @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: false });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await sampaiPemulihan(page);
      await expect(page.getByText('CONTOHPM09')).toBeVisible();
      await shoot(page, 'v3-keamanan-pemulihan', width);
    });

    test(`v3-keamanan-nonaktifkan @${width}`, async ({ page }) => {
      await stubKeamanan(page, { aktif: true });
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/keamanan');
      await page.getByRole('button', { name: 'Nonaktifkan' }).click();
      await expect(
        page.getByRole('alertdialog', { name: 'Nonaktifkan verifikasi dua langkah?' }),
      ).toBeVisible();
      await shoot(page, 'v3-keamanan-nonaktifkan', width);
    });

    test(`v3-keamanan-segar @${width}`, async ({ page }) => {
      await stubSegar(page);
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/secret?peran=platform_admin');
      await picuStepUp(page);
      await shoot(page, 'v3-keamanan-segar', width);
    });
  });
}
