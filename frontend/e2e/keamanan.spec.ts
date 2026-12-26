import { readFileSync } from 'node:fs';
import { expect, sampaiPemulihan, stubKeamanan, stubSegar, picuStepUp, test } from './fixtures';

/**
 * Perilaku halaman Keamanan akun dan step-up di browser sungguhan (Chromium), backend dijawab stub.
 * Yang tidak bisa dibuktikan vitest: unduhan berkas dan kembalinya fokus.
 */

test('kode pemulihan diunduh sebagai .txt dan Selesai terkunci sampai kotak dicentang', async ({
  page,
  cspViolations,
}) => {
  await stubKeamanan(page, { aktif: false });
  await page.goto('/keamanan');
  await sampaiPemulihan(page);
  const selesai = page.getByRole('button', { name: 'Selesai' });
  await expect(selesai).toBeDisabled();

  const [unduhan] = await Promise.all([
    page.waitForEvent('download', { timeout: 5_000 }),
    page.getByRole('button', { name: 'Unduh .txt' }).click(),
  ]);
  expect(unduhan.suggestedFilename()).toBe('kode-pemulihan-poolrouter.txt');
  expect(await unduhan.failure(), 'unduhan tidak boleh gagal').toBeNull();
  const jalur = await unduhan.path();
  const isi = readFileSync(jalur, 'utf8');
  expect(isi).toContain('CONTOHPM00');
  expect(isi).toContain('CONTOHPM09');

  // Input aslinya tersembunyi secara visual; yang diklik pengguna adalah labelnya.
  await page.getByText('Saya sudah menyimpan kode ini').click();
  await expect(selesai).toBeEnabled();
  await selesai.click();
  await expect(page.getByText('CONTOHPM00')).toHaveCount(0);
  expect(cspViolations).toEqual([]);
});

test('step-up: 403 mfa_diperlukan membuka dialog kode, lalu menyimpan sekali', async ({ page }) => {
  const stub = await stubSegar(page);
  await page.goto('/secret?peran=platform_admin');
  await picuStepUp(page);
  const dialog = page.getByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
  await dialog.locator('input[autocomplete="one-time-code"]').fill('123456');
  await dialog.getByRole('button', { name: 'Verifikasi dan lanjutkan' }).click();
  await expect(dialog).toHaveCount(0);
  expect(stub.put()).toBe(2);
});

test('dialog nonaktifkan: Batal mengembalikan fokus ke pemicunya', async ({ page }) => {
  await stubKeamanan(page, { aktif: true });
  await page.goto('/keamanan');
  const pemicu = page.getByRole('button', { name: 'Nonaktifkan' });
  await pemicu.click();
  await page.getByRole('button', { name: 'Batal' }).click();
  await expect(page.getByRole('alertdialog')).toHaveCount(0);
  await expect(pemicu).toBeFocused();
});

test('menu akun membuka /keamanan dari avatar', async ({ page }) => {
  await stubKeamanan(page, { aktif: false });
  await page.goto('/kuota?peran=operator');
  await page
    .getByRole('button', { name: /^Menu akun/ })
    .first()
    .click();
  await page.getByRole('menuitem', { name: 'Keamanan akun' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Keamanan akun' })).toBeVisible();
  await expect(page).toHaveURL(/\/keamanan$/);
});
