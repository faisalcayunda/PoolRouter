import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { chromium } from '@playwright/test';
import { BASE_URL, TMP_DIR } from '../../playwright.video.config';

/** Logs in once per account (outside any recording) and keeps the session files in TMP_DIR. */
export const SESI = {
  admin: join(TMP_DIR, 'sesi-admin.json'),
  auditor: join(TMP_DIR, 'sesi-admin-auditor.json'),
};

async function masuk(username: string, sandi: string, berkas: string): Promise<void> {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  await page.goto(BASE_URL + '/');
  await page.getByLabel('Nama pengguna').fill(username);
  await page.getByLabel('Kata sandi').fill(sandi);
  await page.getByRole('button', { name: 'Masuk' }).click();
  await page.getByRole('navigation').first().waitFor();
  await page.context().storageState({ path: berkas });
  await browser.close();
}

export default async function globalSetup(): Promise<void> {
  const env = process.env;
  const admin = env.POOLROUTER_BOOTSTRAP_ADMIN_USERNAME;
  const sandiAdmin = env.POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD;
  const sandiSeed = env.POOLROUTER_SEED_PASSWORD;
  if (!admin || !sandiAdmin || !sandiSeed) {
    throw new Error('Muat dev.env dulu: kredensial admin dan seed harus ada di environment.');
  }
  mkdirSync(TMP_DIR, { recursive: true });
  await masuk(admin, sandiAdmin, SESI.admin);
  await masuk('seed-admin-auditor', sandiSeed, SESI.auditor);
}
