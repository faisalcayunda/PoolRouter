import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import type { Browser, Locator, Page } from '@playwright/test';
import { OUT_DIR, TMP_DIR } from '../../playwright.video.config';
import { tungguAnimasiSelesai } from '../fixtures';

const UKURAN = { width: 1440, height: 900 };

export interface Rekaman {
  page: Page;
  /** Closes the context and stores the WebM as OUT_DIR/<nama>.webm. */
  selesai: () => Promise<string>;
}

/** New recorded context (1440x900). `sesi` is a storageState file; omit it for a logged-out start. */
export async function mulaiRekaman(
  browser: Browser,
  nama: string,
  sesi?: string,
): Promise<Rekaman> {
  mkdirSync(OUT_DIR, { recursive: true });
  const context = await browser.newContext({
    viewport: UKURAN,
    storageState: sesi,
    recordVideo: { dir: join(TMP_DIR, 'raw', nama), size: UKURAN },
  });
  const page = await context.newPage();
  // Keep the caption across full page loads.
  await page.addInitScript(() => {
    const pasang = () => {
      const teks = sessionStorage.getItem('__caption');
      if (!teks || document.getElementById('__caption')) return;
      const bar = document.createElement('div');
      bar.id = '__caption';
      bar.textContent = teks;
      const s = bar.style;
      s.setProperty('position', 'fixed');
      s.setProperty('left', '0');
      s.setProperty('right', '0');
      s.setProperty('bottom', '0');
      s.setProperty('z-index', '2147483647');
      s.setProperty('padding', '14px 24px');
      s.setProperty('background', 'rgba(20,24,31,0.92)');
      s.setProperty('color', 'white');
      s.setProperty('font', '600 20px/1.3 system-ui, sans-serif');
      s.setProperty('text-align', 'center');
      s.setProperty('pointer-events', 'none');
      document.documentElement.appendChild(bar);
    };
    document.addEventListener('DOMContentLoaded', pasang);
  });
  return {
    page,
    selesai: async () => {
      const video = page.video();
      await context.close();
      const tujuan = join(OUT_DIR, `${nama}.webm`);
      await video!.saveAs(tujuan);
      await video!.delete();
      return tujuan;
    },
  };
}

/** Bottom caption bar (Indonesian), updated in place. */
export async function caption(page: Page, teks: string): Promise<void> {
  await page.evaluate((t) => {
    sessionStorage.setItem('__caption', t);
    let bar = document.getElementById('__caption');
    if (!bar) {
      bar = document.createElement('div');
      bar.id = '__caption';
      const s = bar.style;
      s.setProperty('position', 'fixed');
      s.setProperty('left', '0');
      s.setProperty('right', '0');
      s.setProperty('bottom', '0');
      s.setProperty('z-index', '2147483647');
      s.setProperty('padding', '14px 24px');
      s.setProperty('background', 'rgba(20,24,31,0.92)');
      s.setProperty('color', 'white');
      s.setProperty('font', '600 20px/1.3 system-ui, sans-serif');
      s.setProperty('text-align', 'center');
      s.setProperty('pointer-events', 'none');
      document.documentElement.appendChild(bar);
    }
    bar.textContent = t;
  }, teks);
}

/** Pause so the viewer can read the result; waits for finite animations first. */
export async function jeda(page: Page, ms = 1500): Promise<void> {
  await tungguAnimasiSelesai(page);
  await page.waitForTimeout(ms);
}

/** Types visibly, character by character (never used for secrets). */
export async function ketik(field: Locator, teks: string): Promise<void> {
  await field.click();
  await field.pressSequentially(teks, { delay: 60 });
}
