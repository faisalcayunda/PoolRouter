import { expect, stubSesi, test } from './fixtures';
import type { Locator, Page } from '@playwright/test';

/**
 * Dialog panjang tidak boleh memotong judul atau tombol aksinya (Dialog.tsx: tinggi maksimum
 * `100dvh - 48px`, judul dan baris aksi tetap, hanya badan yang di-scroll). Setiap dialog dibuka di
 * 1440x600 dan 390x844; judul, tombol tutup dan SEMUA tombol di baris aksi harus berada di dalam
 * viewport, dan bila badannya meluap, badan itu harus region berlabel yang bisa difokus papan ketik.
 * Data sintetis; peran lewat seam `?peran=`.
 */
const PROVIDER_ID = '00000000-0000-4000-8000-0000000000a1';
const UP_ID = '00000000-0000-4000-8000-0000000000b1';
const DOWN_ID = '00000000-0000-4000-8000-0000000000c1';
const ENDPOINT_ID = '00000000-0000-4000-8000-0000000000c5';
const CLIENT_ID = '00000000-0000-4000-8000-0000000000e0';
const CRED_ID = '00000000-0000-4000-8000-0000000000d1';
const NIK = '3175000000000001';

const PROVIDER = {
  provider_id: PROVIDER_ID,
  provider_config_version: 3,
  aktif: true,
  nama: 'provider-contoh-a',
  base_url: 'https://provider.example.test/api',
  metode: 'POST',
  tls_trust: 'system',
  log_mode: 'metadata_only',
  body_template: '{"NIK":"{{input.NIK}}"}',
  parameters: [],
  respons_skema: {},
  config_schema_version: 1,
};
const UPSTREAM = {
  nama: 'upstream-contoh-a',
  upstream_pool_id: UP_ID,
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
  provider_id: PROVIDER_ID,
  downstream_pool_id: DOWN_ID,
  parameter_literal: { TRESHOLD: '90' },
  log_mode: 'metadata_only',
  metadata_fields: [],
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
const CREDS = [
  {
    credential_id: CRED_ID,
    jenis: 'oauth2',
    status: 'aktif',
    kedaluwarsa_at: '2027-01-05T03:00:00Z',
  },
];
const LOG_PAGE = {
  baris: [
    {
      kode_transaksi: 'TRX-2026-0042',
      client_id: CLIENT_ID,
      client_nama: 'Aplikasi Contoh A',
      queue_id: 'a3f1c2d4-0000-4000-8000-000000000001',
      nik: '3175********0001',
      status_akses: 'berhasil',
      requested_at: '2026-11-03T07:30:00.000Z',
    },
  ],
  kursor: null,
  di_luar_retensi_online: false,
};
const PRATINJAU = {
  akan_cancelled: 7,
  akan_failed: 3,
  dihitung_pada: '2026-11-03T07:30:00.000Z',
  dipakai_oleh_downstream_pool_count: 2,
  upstream_aktif_terakhir_untuk: [{ downstream_pool_id: DOWN_ID, nama: 'pool-hilir-contoh' }],
};

/** `galat`: aksi K-20 (nonaktifkan, cabut) dijawab 500 supaya galat permintaan tampil di dialog. */
async function stub(page: Page, peran: string, galat = false): Promise<void> {
  await page.route('**/admin/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname.replace('/admin/v1', '');
    if (galat && route.request().method() === 'POST' && /\/(nonaktifkan|cabut)$/.test(path)) {
      return route.fulfill({
        status: 500,
        headers: { 'content-type': 'application/problem+json' },
        body: JSON.stringify({ status: 500, code: 'internal' }),
      });
    }
    const json = (body: unknown) =>
      route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
        body: JSON.stringify(body),
      });
    if (/pratinjau-(nonaktif|cabut)$/.test(path)) {
      return json(
        path.startsWith('/upstream-pools')
          ? PRATINJAU
          : { ...PRATINJAU, upstream_aktif_terakhir_untuk: null },
      );
    }
    if (path.startsWith('/auditor/payload')) {
      return json({
        request_id: '0190f2c4-0000-7000-8000-000000000001',
        kode_transaksi: 'TRX-2026-0042',
        status_akses: 'berhasil',
        requested_at: '2026-11-03T07:30:00.000Z',
        input: { nik: NIK },
        metadata: {},
        hasil: { status: 'ok' },
      });
    }
    if (path.startsWith('/auditor/log')) return json(LOG_PAGE);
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
    if (path.startsWith('/secrets')) {
      return json([{ nama: 'USER_ID', tersamar: true, dipakai_oleh_provider_count: 1 }]);
    }
    if (/^\/clients\/[^/]+\/endpoints$/.test(path)) return json({ endpoint_ids: [ENDPOINT_ID] });
    if (/^\/clients\/[^/]+\/credentials$/.test(path)) return json(CREDS);
    if (/^\/clients\/[^/]+\/webhook\/log$/.test(path)) return json([]);
    if (/^\/clients\/[^/]+\/webhook$/.test(path)) {
      return json({
        aktif: true,
        webhook_url: 'https://client.example.test/hook',
        secret_versi: 2,
      });
    }
    if (/^\/clients\/[^/]+$/.test(path)) return json(CLIENT);
    if (path.startsWith('/clients')) return json([CLIENT]);
    if (path.startsWith('/kuota')) return json([]);
    return json(LOG_PAGE);
  });
  await stubSesi(page, { peran });
}

interface Kasus {
  nama: string;
  peran: string;
  path: string;
  /** Membuka dialog; mengembalikan dialog yang terbuka. */
  buka: (page: Page) => Promise<Locator>;
  /** Label field alasan (wajib) bila dialognya meminta alasan. */
  alasan?: string;
}

const KASUS: Kasus[] = [
  {
    nama: 'upstream pool (nonaktifkan)',
    peran: 'platform_admin',
    path: '/upstream',
    alasan: 'Alasan penonaktifan',
    buka: async (page) => {
      await page.getByRole('button', { name: /Nonaktifkan upstream pool/ }).click();
      const d = page.getByRole('dialog', { name: 'Nonaktifkan upstream pool?' });
      await expect(d.getByText(/Request yang belum diteruskan tidak dibatalkan/)).toBeVisible();
      return d;
    },
  },
  {
    nama: 'downstream pool (nonaktifkan)',
    peran: 'platform_admin',
    path: '/downstream',
    alasan: 'Alasan penonaktifan',
    buka: async (page) => {
      await page.getByRole('button', { name: /Nonaktifkan downstream pool/ }).click();
      const d = page.getByRole('dialog', { name: 'Nonaktifkan downstream pool?' });
      await expect(d.getByLabel('Alasan penonaktifan')).toBeVisible();
      return d;
    },
  },
  {
    nama: 'provider (nonaktifkan)',
    peran: 'platform_admin',
    path: `/provider/${PROVIDER_ID}`,
    alasan: 'Alasan penonaktifan',
    buka: async (page) => {
      await page.getByRole('button', { name: 'Nonaktifkan provider' }).click();
      const d = page.getByRole('dialog', { name: 'Nonaktifkan provider?' });
      await expect(d.getByText(/Rute langsung pulih/)).toBeVisible();
      return d;
    },
  },
  {
    nama: 'endpoint (nonaktifkan)',
    peran: 'platform_admin',
    path: '/endpoint',
    alasan: 'Alasan penonaktifan',
    buka: async (page) => {
      await page.getByRole('button', { name: /Nonaktifkan endpoint/ }).click();
      const d = page.getByRole('dialog', { name: /Nonaktifkan endpoint/ });
      await expect(d.getByLabel('Alasan penonaktifan')).toBeVisible();
      return d;
    },
  },
  {
    nama: 'client (nonaktifkan)',
    peran: 'platform_admin',
    path: `/client/${CLIENT_ID}`,
    alasan: 'Alasan',
    buka: async (page) => {
      await page.getByRole('button', { name: 'Nonaktifkan client' }).click();
      const d = page.getByRole('dialog', { name: 'Nonaktifkan client?' });
      await expect(d.getByText('Perkiraan terdampak')).toBeVisible();
      return d;
    },
  },
  {
    nama: 'kredensial (cabut)',
    peran: 'platform_admin',
    path: `/client/${CLIENT_ID}/kredensial`,
    alasan: 'Alasan',
    buka: async (page) => {
      await page.getByRole('button', { name: /Cabut/ }).first().click();
      const d = page.getByRole('dialog', { name: 'Cabut kredensial?' });
      await expect(d.getByText('Perkiraan terdampak')).toBeVisible();
      return d;
    },
  },
  {
    nama: 'kredensial (buat)',
    peran: 'platform_admin',
    path: `/client/${CLIENT_ID}/kredensial`,
    buka: async (page) => {
      await page.getByRole('button', { name: 'Buat kredensial' }).click();
      return page.getByRole('dialog');
    },
  },
  {
    nama: 'alasan membuka payload',
    peran: 'auditor',
    path: '/',
    alasan: 'Alasan membuka payload',
    buka: async (page) => {
      await page.getByRole('button', { name: 'Lihat payload — TRX-2026-0042' }).click();
      return page.getByRole('dialog', { name: 'Alasan membuka payload' });
    },
  },
  {
    nama: 'payload transaksi',
    peran: 'auditor',
    path: '/',
    buka: async (page) => {
      await page.getByRole('button', { name: 'Lihat payload — TRX-2026-0042' }).click();
      const alasan = page.getByRole('dialog', { name: 'Alasan membuka payload' });
      await alasan.getByLabel('Alasan membuka payload').fill('Cek aduan W-2026-07');
      await alasan.getByRole('button', { name: 'Lihat payload' }).click();
      const d = page.getByRole('dialog', { name: 'Payload transaksi' });
      await expect(d.getByRole('heading', { name: 'Ringkasan transaksi' })).toBeVisible();
      return d;
    },
  },
  {
    nama: 'ekspor log NIK',
    peran: 'auditor',
    path: '/nik',
    alasan: 'Alasan (minimal 10 karakter)',
    buka: async (page) => {
      await page.getByRole('textbox', { name: 'NIK (16 digit)' }).fill(NIK);
      await page.getByRole('button', { name: 'Cari' }).click();
      const cari = page.getByRole('dialog', { name: 'Alasan mencari log NIK' });
      await cari.getByRole('textbox').fill('Cek aduan W-2026-07');
      await cari.getByRole('button', { name: 'Cari' }).click();
      await expect(page.getByRole('link', { name: 'TRX-2026-0042' })).toBeVisible();
      await page.getByRole('button', { name: 'Ekspor hasil' }).click();
      return page.getByRole('dialog', { name: 'Alasan mencari log NIK' });
    },
  },
];

/** Kotak elemen berada seluruhnya di dalam viewport. */
async function dalamViewport(page: Page, el: Locator, label: string): Promise<void> {
  const box = await el.boundingBox();
  const vp = page.viewportSize()!;
  expect(box, `${label} tidak terukur`).not.toBeNull();
  expect(box!.y, `${label} terpotong di atas`).toBeGreaterThanOrEqual(0);
  expect(box!.y + box!.height, `${label} terpotong di bawah`).toBeLessThanOrEqual(vp.height + 0.5);
  expect(box!.x, `${label} terpotong di kiri`).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width, `${label} terpotong di kanan`).toBeLessThanOrEqual(vp.width + 0.5);
}

for (const vp of [
  { width: 1440, height: 600 },
  { width: 390, height: 844 },
] as const) {
  test.describe(`dialog panjang @${vp.width}x${vp.height}`, () => {
    for (const kasus of KASUS) {
      test(`${kasus.nama}: judul dan semua tombol aksi di dalam viewport`, async ({ page }) => {
        await stub(page, kasus.peran);
        await page.setViewportSize(vp);
        await page.goto(`${kasus.path}?peran=${kasus.peran}`);
        const dialog = await kasus.buka(page);
        await expect(dialog).toBeVisible();

        // Dialog sendiri tidak lebih tinggi dari viewport dikurangi 48 px.
        const kotak = await dialog.boundingBox();
        expect(kotak!.height).toBeLessThanOrEqual(vp.height - 48 + 0.5);
        await dalamViewport(page, dialog, 'dialog');

        // Judul dan tombol tutup di header.
        await dalamViewport(page, dialog.getByRole('heading').first(), 'judul');
        await dalamViewport(
          page,
          dialog.getByRole('button', { name: 'Tutup' }).first(),
          'tombol tutup',
        );

        // SEMUA tombol di luar badan (baris aksi) terlihat penuh.
        const tombol = dialog.getByTestId('dialog-actions').getByRole('button');
        const jumlah = await tombol.count();
        expect(jumlah, 'dialog tanpa tombol aksi').toBeGreaterThan(0);
        for (let i = 0; i < jumlah; i += 1) {
          await dalamViewport(page, tombol.nth(i), `tombol aksi ${i + 1}`);
        }

        // Badan yang meluap harus region berlabel yang bisa difokus, dan bisa di-scroll.
        const badan = dialog.getByTestId('dialog-body');
        const meluap = await badan.evaluate((el) => el.scrollHeight - el.clientHeight > 1);
        if (meluap) {
          await expect(badan).toHaveAttribute('role', 'region');
          await expect(badan).toHaveAttribute('tabindex', '0');
          await expect(badan).toHaveAttribute('data-scrollable', /bottom|both|top/);
          expect(((await badan.getAttribute('aria-label')) ?? '').length).toBeGreaterThan(0);
          const sebelum = await badan.evaluate((el) => el.scrollTop);
          await badan.evaluate((el) => el.scrollTo({ top: el.scrollHeight }));
          const sesudah = await badan.evaluate((el) => el.scrollTop);
          expect(sesudah, 'badan tidak bisa di-scroll').toBeGreaterThan(sebelum);
          // Setelah scroll, tombol aksi masih di tempatnya.
          await dalamViewport(page, tombol.last(), 'tombol aksi terakhir setelah scroll');
        }
      });
    }

    // Galat permintaan harus terlihat tanpa scroll: ia dirender di atas badan (bukan di dasarnya) dan
    // digulirkan ke tampilan, sementara kolom alasan dan tombol konfirmasi tetap terlihat.
    for (const kasus of KASUS.filter(
      (k) => k.alasan !== undefined && k.peran === 'platform_admin',
    )) {
      test(`${kasus.nama}: galat permintaan terlihat tanpa scroll`, async ({ page }, testInfo) => {
        await stub(page, kasus.peran, true);
        await page.setViewportSize(vp);
        await page.goto(`${kasus.path}?peran=${kasus.peran}`);
        const dialog = await kasus.buka(page);
        await expect(dialog).toBeVisible();

        const tombol = dialog.getByTestId('dialog-actions').getByRole('button');
        const field = dialog.getByLabel(kasus.alasan!, { exact: true });
        // Alasan cukup panjang (3 baris di textarea endpoint) supaya batas tinggi kolom terukur.
        await field.fill(
          'Kontrak berakhir dan dinonaktifkan sesuai tiket W-2026-07. Pemilik layanan sudah ' +
            'dihubungi lewat surel, tidak ada request aktif yang menunggu, dan tidak ada ' +
            'pengecualian yang disetujui untuk periode berjalan.',
        );
        await tombol.last().click();

        const galat = dialog.getByTestId('request-error');
        await expect(galat).toBeVisible();
        await expect(galat).toContainText(/\S/);
        await expect(dialog.getByTestId('dialog-body').getByTestId('request-error')).toHaveCount(1);
        await page.screenshot({ path: testInfo.outputPath(`galat-${vp.width}x${vp.height}.png`) });
        // Tinggi kolom alasan: satu baris tumbuh paling banyak sampai batas (sekitar 2 baris, 60 px).
        const tinggiField = await field.evaluate((el) => el.getBoundingClientRect().height);
        testInfo.annotations.push({
          type: 'tinggi-field-alasan',
          description: String(tinggiField),
        });
        expect(tinggiField, 'kolom alasan melewati batas tinggi').toBeLessThanOrEqual(62);
        await dalamViewport(page, galat, 'galat permintaan');
        await dalamViewport(page, field, 'field alasan');
        await dalamViewport(page, tombol.last(), 'tombol konfirmasi');
        // Galat berada di dalam kotak badan yang terlihat, bukan terpotong oleh scroll-nya.
        const [g, b] = await Promise.all([
          galat.boundingBox(),
          dialog.getByTestId('dialog-body').boundingBox(),
        ]);
        expect(g!.y, 'galat di atas badan').toBeGreaterThanOrEqual(b!.y - 0.5);
        expect(g!.y + g!.height, 'galat di bawah badan').toBeLessThanOrEqual(
          b!.y + b!.height + 0.5,
        );
      });
    }

    // Kolom alasan wajib berada di wilayah tetap (di luar badan): terlihat bersama judul, tombol tutup
    // dan semua tombol aksi tanpa scroll sedikit pun, sementara hanya penjelasan dampak yang di-scroll.
    for (const kasus of KASUS.filter((k) => k.alasan !== undefined)) {
      test(`${kasus.nama}: kolom alasan, judul dan semua tombol terlihat tanpa scroll`, async ({
        page,
      }) => {
        await stub(page, kasus.peran);
        await page.setViewportSize(vp);
        await page.goto(`${kasus.path}?peran=${kasus.peran}`);
        const dialog = await kasus.buka(page);
        await expect(dialog).toBeVisible();

        const badan = dialog.getByTestId('dialog-body');
        const kontrol = dialog.getByTestId('dialog-controls');
        const field = dialog.getByLabel(kasus.alasan!, { exact: true });
        await expect(field).toBeVisible();

        // Field ada di wilayah tetap, bukan di badan yang di-scroll.
        await expect(kontrol.getByLabel(kasus.alasan!, { exact: true })).toHaveCount(1);
        await expect(badan.getByLabel(kasus.alasan!, { exact: true })).toHaveCount(0);

        // Tanpa scroll: badan masih di posisi paling atas, namun semuanya sudah di dalam viewport.
        expect(await badan.evaluate((el) => el.scrollTop)).toBe(0);
        await dalamViewport(page, dialog.getByRole('heading').first(), 'judul');
        await dalamViewport(page, dialog.getByRole('button', { name: 'Tutup' }).first(), 'tutup');
        await dalamViewport(page, field, 'field alasan');
        await dalamViewport(page, kontrol, 'wilayah kontrol');
        const tombol = dialog.getByTestId('dialog-actions').getByRole('button');
        const jumlah = await tombol.count();
        expect(jumlah, 'dialog tanpa tombol aksi').toBeGreaterThan(0);
        for (let i = 0; i < jumlah; i += 1) {
          await dalamViewport(page, tombol.nth(i), `tombol aksi ${i + 1}`);
        }

        // Tombol konfirmasi dengan alasan kosong memunculkan galat; galat dan teks bantu ikut terlihat.
        await field.fill('');
        await tombol.last().click();
        await expect(field).toHaveAttribute('aria-invalid', 'true');
        await expect(kontrol.locator('[slot="errorMessage"]')).toBeVisible();
        await dalamViewport(page, kontrol, 'wilayah kontrol dengan galat');
        await dalamViewport(page, tombol.last(), 'tombol konfirmasi dengan galat');

        // Wilayah tetap dibatasi: badan masih punya sedikitnya 120 px (atau seluruh isinya bila isinya
        // memang lebih pendek, mis. dialog alasan payload), dan wilayah kontrol tidak melebihi 40%
        // tinggi viewport.
        const tinggiBadan = (await badan.boundingBox())!.height;
        const isiBadan = await badan.evaluate((el) => el.scrollHeight);
        expect(tinggiBadan, 'badan terlalu pendek').toBeGreaterThanOrEqual(
          Math.min(120, isiBadan) - 0.5,
        );
        expect(
          (await kontrol.boundingBox())!.height,
          'wilayah kontrol terlalu tinggi',
        ).toBeLessThanOrEqual(vp.height * 0.4);
        // Kontrol berada di atas baris aksi, tidak menimpanya.
        const kBox = (await kontrol.boundingBox())!;
        const aBox = (await dialog.getByTestId('dialog-actions').boundingBox())!;
        expect(kBox.y + kBox.height).toBeLessThanOrEqual(aBox.y + 0.5);

        // Badan yang meluap tetap bisa di-scroll dan tetap region berlabel yang bisa difokus.
        const meluap = await badan.evaluate((el) => el.scrollHeight - el.clientHeight > 1);
        if (meluap) {
          await expect(badan).toHaveAttribute('role', 'region');
          await expect(badan).toHaveAttribute('tabindex', '0');
          await badan.evaluate((el) => el.scrollTo({ top: el.scrollHeight }));
          expect(await badan.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
          await dalamViewport(page, field, 'field alasan setelah scroll badan');
        }
      });
    }
  });
}

test('dialog upstream pool di 1440x600: badan meluap, dapat difokus lewat papan ketik', async ({
  page,
}) => {
  await stub(page, 'platform_admin');
  await page.setViewportSize({ width: 1440, height: 600 });
  await page.goto('/upstream?peran=platform_admin');
  await page.getByRole('button', { name: /Nonaktifkan upstream pool/ }).click();
  const dialog = page.getByRole('dialog', { name: 'Nonaktifkan upstream pool?' });
  const badan = dialog.getByTestId('dialog-body');
  await expect(badan).toHaveAttribute('data-scrollable', /bottom|both|top/);
  expect(await badan.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeGreaterThan(40);
  // Region berlabel masuk urutan Tab, jadi papan ketik bisa menggulirnya.
  await badan.focus();
  await expect(badan).toBeFocused();
  await page.keyboard.press('End');
  await expect.poll(() => badan.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  // Esc tetap menutup dialog.
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
});
