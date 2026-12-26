import { expect, sampaiSandi, stubKeamanan, stubSesi, test } from './fixtures';
import type { Page } from '@playwright/test';

/**
 * Target sentuh dan pengenal panjang (DESIGN.md, Layout, "Touch targets"). Konteks dengan
 * `isMobile` + `hasTouch` membuat Chromium melaporkan `(pointer: coarse)`, jadi aturan 44 px aktif.
 * Data sintetis; peran lewat seam `?peran=`.
 */
test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

const CLIENT_ID = '00000000-0000-4000-8000-0000000000e0';
const CLIENT = {
  client_id: CLIENT_ID,
  nama: 'Aplikasi Contoh A',
  aktif: true,
  limiter_penolakan_burst: 20,
  limiter_penolakan_isi_ulang_per_detik: 1,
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

const ALLOWLIST = [
  { domain: 'mpm.example.go.id', aktif: true },
  { domain: 'lama.example.go.id', aktif: false },
];

const DASHBOARD = {
  dihitung_pada: '2026-11-03T08:59:30Z',
  upstream_pools: [
    {
      upstream_pool_id: '00000000-0000-4000-8000-0000000000b1',
      nama: 'dukcapil-utama',
      percobaan: 1234,
      galat: [{ error_class: 'timeout', jumlah: 17 }],
      antrean: { queued: 41, dispatched: 5, in_flight: 2 },
      umur_tertua_detik: 96.4,
      keadaan: 'tertutup',
      rute_dipilih: 120,
    },
  ],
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
];

async function stub(page: Page, peran: string): Promise<void> {
  await page.route('**/admin/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname.replace('/admin/v1', '');
    const json = (body: unknown) =>
      route.fulfill({
        status: 200,
        headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
        body: JSON.stringify(body),
      });
    if (path.startsWith('/auditor/audit-akses')) return json(AUDIT_PAGE);
    if (path.startsWith('/webhook-allowlist')) return json(ALLOWLIST);
    if (path.startsWith('/dashboard')) return json(DASHBOARD);
    if (path.startsWith('/alert/ambang')) return json(AMBANG);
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
    return json([]);
  });
  await stubSesi(page, { peran });
}

/** Tinggi kotak setiap kontrol yang terlihat, kecuali tautan di dalam teks. */
async function kontrolPendek(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(
      document.querySelectorAll<HTMLElement>(
        'button, [role="button"], [role="tab"], input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]), a.m3-hit',
      ),
    )
      .filter((el) => el.offsetParent !== null || getComputedStyle(el).position === 'fixed')
      .filter((el) => {
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && r.height < 43.5;
      })
      .map(
        (el) =>
          `${el.tagName.toLowerCase()} "${(el.getAttribute('aria-label') ?? el.textContent ?? '').trim().slice(0, 30)}" ${Math.round(el.getBoundingClientRect().height)}px`,
      ),
  );
}

test('pointer: coarse mengaktifkan aturan 44 px', async ({ page }) => {
  await stub(page, 'platform_admin');
  await page.goto('/client?peran=platform_admin');
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(true);
});

for (const [path, peran] of [
  ['/client', 'platform_admin'],
  ['/audit', 'auditor'],
  ['/webhook-allowlist', 'platform_admin'],
  ['/dashboard', 'platform_admin'],
  ['/alert', 'platform_admin'],
  ['/alert', 'operator'],
  ['/keamanan', 'operator'],
] as const) {
  test(`${path} (${peran}): setiap kontrol mencapai 44 px pada penunjuk kasar`, async ({
    page,
  }) => {
    await stub(page, peran);
    await page.goto(`${path}?peran=${peran}`);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    if (path === '/webhook-allowlist') {
      // Tanpa baris, sapuan hanya melihat keadaan kosong dan tombol aksi tabel tidak terukur.
      await expect(
        page.getByRole('button', { name: 'Hapus domain mpm.example.go.id' }),
      ).toBeVisible();
    }
    if (path === '/dashboard') {
      await expect(page.getByRole('table')).toBeVisible();
    }
    if (path === '/alert') {
      await expect(page.getByRole('table')).toBeVisible();
    }
    await page.evaluate(() => document.fonts.ready);
    expect(await kontrolPendek(page)).toEqual([]);
  });
}

test('keamanan akun: QR, kode, dialog nonaktifkan dan kode pemulihan mencapai 44 px', async ({
  page,
}) => {
  await stubKeamanan(page, { aktif: false });
  await page.goto('/keamanan');
  await sampaiSandi(page);
  await page.evaluate(() => document.fonts.ready);
  expect(await kontrolPendek(page), 'langkah kata sandi').toEqual([]);
  await page.locator('input[type="password"]').fill('sandi-contoh-palsu');
  await page.locator('form button[type="submit"]').click();
  await page.getByRole('img').first().waitFor();
  expect(await kontrolPendek(page), 'langkah QR dan kode').toEqual([]);
  await page.locator('input[autocomplete="one-time-code"]').fill('123456');
  await page.locator('form button[type="submit"]').click();
  await page.getByRole('checkbox').waitFor();
  expect(await kontrolPendek(page), 'kode pemulihan').toEqual([]);
  const kotak = await page.getByRole('checkbox').locator('xpath=ancestor::label').boundingBox();
  expect(kotak?.height ?? 0).toBeGreaterThanOrEqual(43.5);

  await page.unrouteAll();
  await stubKeamanan(page, { aktif: true });
  await page.goto('/keamanan');
  await page.getByRole('button', { name: 'Nonaktifkan' }).click();
  await expect(page.getByRole('alertdialog')).toBeVisible();
  expect(await kontrolPendek(page), 'dialog nonaktifkan').toEqual([]);
});

test('dialog ubah ambang alert: setiap kontrol mencapai 44 px pada penunjuk kasar', async ({
  page,
}) => {
  await stub(page, 'platform_admin');
  await page.goto('/alert?peran=platform_admin');
  await page
    .getByRole('button', { name: 'Ubah ambang Peringatan bila kuota terpakai mencapai' })
    .click();
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  expect(await kontrolPendek(page)).toEqual([]);
});

test('saklar webhook mencapai 44 px pada penunjuk kasar', async ({ page }) => {
  await stub(page, 'platform_admin');
  await page.goto(`/client/${CLIENT_ID}/webhook?peran=platform_admin`);
  const saklar = page.getByRole('switch', { name: 'Kirim webhook ke alamat ini' });
  await expect(saklar).toBeChecked();
  await page.evaluate(() => document.fonts.ready);
  // Input-nya tersembunyi secara visual; yang disentuh adalah label pembungkusnya.
  const kotak = await page.locator('label:has(input[role="switch"])').boundingBox();
  expect(kotak?.height ?? 0).toBeGreaterThanOrEqual(43.5);
});

test('ID 36 karakter di audit terlipat di batas segmen, bukan di tengah segmen', async ({
  page,
}) => {
  await stub(page, 'auditor');
  await page.goto('/audit?peran=auditor');
  const id = page.getByText('8f1c2d4e-0000-4000-8000-000000000001', { exact: false }).first();
  await expect(id).toBeVisible();
  const baris = await id.evaluate((el) => {
    const node = el as HTMLElement;
    const text = node.textContent ?? '';
    const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    const lines: { top: number; chars: string }[] = [];
    let offset = 0;
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const t = n as Text;
      for (let i = 0; i < t.length; i += 1) {
        const range = document.createRange();
        range.setStart(t, i);
        range.setEnd(t, i + 1);
        const rect = range.getClientRects()[0];
        if (!rect) continue;
        const top = Math.round(rect.top);
        const last = lines[lines.length - 1];
        if (last && Math.abs(last.top - top) <= 4) last.chars += t.data[i];
        else lines.push({ top, chars: t.data[i]! });
      }
      offset += t.length;
    }
    return { lines: lines.map((l) => l.chars), total: text.length, offset };
  });
  expect(baris.lines.join('')).toBe('8f1c2d4e-0000-4000-8000-000000000001');
  // Setiap baris selain yang terakhir berakhir tepat sesudah tanda hubung.
  for (const line of baris.lines.slice(0, -1)) {
    expect(line.endsWith('-'), `baris "${line}" patah di tengah segmen`).toBe(true);
  }
  const luap = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(luap).toBeLessThanOrEqual(0);
});
