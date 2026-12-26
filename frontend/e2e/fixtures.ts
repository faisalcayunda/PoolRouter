import { test as base, expect, type Page } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

/**
 * CSP listener (ADR-0003 section 3.5, scope 1).
 *
 * `securitypolicyviolation` fires on `document`; it does not bubble, so the
 * listener is registered in an init script before any app script runs. A
 * violation is collected with its directive and blocked URI, and every test
 * fails at the end if the page produced one — a silent workaround (inline
 * style, data: image, @import) must not slip through as a passing smoke test.
 */
export interface CspViolation {
  directive: string;
  blockedURI: string;
  source: string;
}

declare global {
  interface Window {
    __cspViolations: CspViolation[];
  }
}

export const test = base.extend<{ cspViolations: CspViolation[] }>({
  cspViolations: async ({ page }, use) => {
    await page.addInitScript(() => {
      window.__cspViolations = [];
      document.addEventListener('securitypolicyviolation', (event) => {
        window.__cspViolations.push({
          directive: event.effectiveDirective || event.violatedDirective,
          blockedURI: event.blockedURI,
          source: event.sourceFile ? `${event.sourceFile}:${event.lineNumber}` : '',
        });
      });
    });
    const violations: CspViolation[] = [];
    await use(violations);
    const fromPage = await page.evaluate(() => window.__cspViolations ?? []);
    violations.push(...fromPage);
    expect(violations, 'pelanggaran CSP tidak boleh terjadi').toEqual([]);
  },
});

export { expect };

/** Fails the test with the axe violations, listing selector and rule id. */
export async function expectNoAxeViolations(page: Page) {
  // Contrast is judged on the settled screen.
  await tungguAnimasiSelesai(page);
  const results = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
    .analyze();
  expect(
    results.violations.map((v) => ({
      id: v.id,
      impact: v.impact,
      nodes: v.nodes.map((n) => n.target),
    })),
  ).toEqual([]);
}

/** Wait for finite entrance animations (sign-in sheet, dialogs) to end. Infinite ones (spinners,
 * skeletons) are skipped so the wait cannot hang. */
export async function tungguAnimasiSelesai(page: Page) {
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((a) => a.effect?.getComputedTiming().iterations !== Infinity)
        .map((a) => a.finished.catch(() => undefined)),
    ),
  );
}

export interface StubSesiOpsi {
  /** Peran yang dikembalikan GET /auth/me. */
  peran?: string;
  /** Sisa waktu idle (ms) dihitung dari saat request dijawab; default jauh di luar jendela peringatan. */
  idleMs?: number;
  /** Sisa waktu batas absolut (ms); default 8 jam. */
  absolutMs?: number;
}

/**
 * Stub identitas dan status sesi. AppRoot memanggil `GET /auth/me` dan `GET /auth/sesi` sebelum
 * menampilkan shell, jadi stub catch-all untuk semua path admin yang menjawab dengan data log akan
 * menjatuhkan halaman ke layar login. Panggil SETELAH route catch-all didaftarkan: route yang
 * didaftarkan belakangan dicocokkan lebih dulu.
 */
export async function stubSesi(page: Page, opsi: StubSesiOpsi = {}): Promise<void> {
  const { peran = 'auditor', idleMs = 25 * 60_000, absolutMs = 8 * 3_600_000 } = opsi;
  const json = (body: unknown) => ({
    status: 200,
    headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
    body: JSON.stringify(body),
  });
  await page.route('**/admin/v1/auth/me', (route) =>
    route.fulfill(
      json({
        pengguna_id: '00000000-0000-4000-8000-000000000001',
        username: 'a',
        peran: [peran],
        mfa: { aktif: false, sisa_kode_pemulihan: 0 },
        metode_login: 'password',
        sso: { tertaut: false },
      }),
    ),
  );
  await page.route('**/admin/v1/auth/sesi', (route) => {
    const sekarang = Date.now();
    return route.fulfill(
      json({
        idle_berakhir_pada: new Date(sekarang + Math.min(idleMs, absolutMs)).toISOString(),
        absolut_berakhir_pada: new Date(sekarang + absolutMs).toISOString(),
        waktu_server: new Date(sekarang).toISOString(),
      }),
    );
  });
}

const JSON_HEADERS = { 'content-type': 'application/json', 'cache-control': 'no-store' };
const PROBLEM_HEADERS = { 'content-type': 'application/problem+json', 'cache-control': 'no-store' };

/** Nilai sintetis yang jelas palsu; bukan rahasia atau kode nyata. */
export const MFA_RAHASIA = 'CONTOHSECRETSINTETISBUKANASLI234';
export const MFA_KODE_PEMULIHAN = Array.from(
  { length: 10 },
  (_, i) => `CONTOHPM${String(i).padStart(2, '0')}`,
);

/**
 * Layar masuk: `/login` memeriksa sesi dulu (401 berarti tampilkan form) dan membaca metode login.
 * Stub ini membuat keduanya deterministik tanpa backend.
 */
export async function stubTanpaSesi(page: Page, password = 'semua'): Promise<void> {
  await page.route('**/admin/v1/auth/sesi', (route) =>
    route.fulfill({
      status: 401,
      headers: PROBLEM_HEADERS,
      body: JSON.stringify({ status: 401, code: 'unauthenticated' }),
    }),
  );
  await page.route('**/admin/v1/auth/metode', (route) =>
    route.fulfill({
      status: 200,
      headers: JSON_HEADERS,
      body: JSON.stringify({ sso: false, password }),
    }),
  );
}

export interface StubKeamananOpsi {
  aktif?: boolean;
  sisa?: number;
  peran?: string;
}

/**
 * Halaman /keamanan: identitas dengan keadaan MFA yang diminta dan semua panggilan MFA mandiri.
 * Jam dibekukan di 3 Nov 2026 supaya "Aktif sejak" dan batas pendaftaran tidak berubah.
 */
export async function stubKeamanan(page: Page, opsi: StubKeamananOpsi = {}): Promise<void> {
  const { aktif = false, sisa = 8, peran = 'operator' } = opsi;
  await page.clock.setFixedTime(new Date('2026-11-03T09:00:00.000Z'));
  await stubSesi(page, { peran });
  const json = (body: unknown) => ({
    status: 200,
    headers: JSON_HEADERS,
    body: JSON.stringify(body),
  });
  await page.route('**/admin/v1/auth/me', (route) =>
    route.fulfill(
      json({
        pengguna_id: '00000000-0000-4000-8000-000000000001',
        username: 'pengguna.contoh',
        peran: [peran],
        mfa: aktif
          ? { aktif: true, dikonfirmasi_at: '2026-11-03T02:00:00Z', sisa_kode_pemulihan: sisa }
          : { aktif: false, sisa_kode_pemulihan: 0 },
        metode_login: 'password',
        sso: { tertaut: false },
      }),
    ),
  );
  await page.route('**/admin/v1/auth/me/mfa/daftar', (route) =>
    route.fulfill(
      json({
        otpauth_uri: `otpauth://totp/PoolRouter:pengguna.contoh?secret=${MFA_RAHASIA}&issuer=PoolRouter`,
        rahasia_base32: MFA_RAHASIA,
        kedaluwarsa_at: '2026-11-03T09:10:00Z',
      }),
    ),
  );
  await page.route('**/admin/v1/auth/me/mfa/daftar/konfirmasi', (route) =>
    route.fulfill(json({ kode_pemulihan: MFA_KODE_PEMULIHAN })),
  );
  await page.route('**/admin/v1/auth/me/mfa/kode-pemulihan', (route) =>
    route.fulfill(json({ kode_pemulihan: MFA_KODE_PEMULIHAN })),
  );
  await page.route('**/admin/v1/auth/me/mfa/nonaktifkan', (route) =>
    route.fulfill({ status: 204, headers: { 'cache-control': 'no-store' } }),
  );
  await page.route('**/admin/v1/auth/me/mfa/verifikasi', (route) =>
    route.fulfill({ status: 204, headers: { 'cache-control': 'no-store' } }),
  );
}

/** Dari /keamanan (MFA mati) sampai langkah kata sandi. */
export async function sampaiSandi(page: Page): Promise<void> {
  await page.getByRole('button', { name: /^(Aktifkan|Turn on)$/ }).click();
  await page.locator('input[type="password"]').waitFor();
}

/** Dari /keamanan (MFA mati) sampai layar QR. */
export async function sampaiQr(page: Page): Promise<void> {
  await sampaiSandi(page);
  await page.locator('input[type="password"]').fill('sandi-contoh-palsu');
  await page.locator('form button[type="submit"]').click();
  await page.getByRole('img').first().waitFor();
}

/** Dari layar QR sampai kode pemulihan. */
export async function sampaiPemulihan(page: Page): Promise<void> {
  await sampaiQr(page);
  await page.locator('input[autocomplete="one-time-code"]').fill('123456');
  await page.locator('form button[type="submit"]').click();
  await page.getByRole('checkbox').waitFor();
}

/**
 * Dialog step-up di /secret: PUT pertama dijawab 403 `mfa_diperlukan`, jawaban berikutnya 204.
 * Mengembalikan jumlah PUT yang terlihat, supaya tes bisa memastikan "ulangi sekali".
 */
export async function stubSegar(page: Page): Promise<{ put: () => number }> {
  let put = 0;
  await stubKeamanan(page, { aktif: true, peran: 'platform_admin' });
  await page.route('**/admin/v1/secrets', (route) =>
    route.fulfill(json_([{ nama: 'USER_ID', tersamar: true, dipakai_oleh_provider_count: 1 }])),
  );
  await page.route('**/admin/v1/providers', (route) => route.fulfill(json_([])));
  await page.route('**/admin/v1/secrets/*', (route) => {
    if (route.request().method() !== 'PUT') return route.fallback();
    put += 1;
    if (put === 1) {
      return route.fulfill({
        status: 403,
        headers: PROBLEM_HEADERS,
        body: JSON.stringify({ status: 403, code: 'mfa_required' }),
      });
    }
    return route.fulfill({ status: 204, headers: { 'cache-control': 'no-store' } });
  });
  return { put: () => put };
}

function json_(body: unknown) {
  return { status: 200, headers: JSON_HEADERS, body: JSON.stringify(body) };
}

/** Buka dialog "Tambah secret", isi, simpan: memicu 403 `mfa_diperlukan` dari `stubSegar`. */
export async function picuStepUp(page: Page): Promise<void> {
  await page.getByRole('button', { name: /^(Tambah secret|Add secret)$/ }).click();
  const dialog = page.getByRole('dialog');
  await dialog.locator('input[type="text"]').fill('KUNCI_CONTOH');
  await dialog.locator('input[type="password"]').fill('nilai-contoh-palsu');
  await dialog.getByRole('button').last().click();
  await page.getByRole('dialog', { name: /Verifikasi ulang|Verify again/ }).waitFor();
}
