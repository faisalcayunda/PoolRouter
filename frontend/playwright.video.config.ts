import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { defineConfig } from '@playwright/test';

/**
 * Walkthrough recordings of the admin console (not part of the test suite).
 *
 * Runs against an already running stack (default http://127.0.0.1:8080), so there is no webServer.
 * The regular `playwright.config.ts` only matches `*.spec.ts` / `*.test.ts`; these files end in
 * `.video.ts` and are picked up only through this config:
 *
 *   set -a; . ~/.poolrouter-dev/dev.env; set +a
 *   pnpm exec playwright test -c playwright.video.config.ts [-g "01-"]
 *
 * Credentials come from the environment (POOLROUTER_BOOTSTRAP_ADMIN_USERNAME / _PASSWORD,
 * POOLROUTER_SEED_PASSWORD). Videos and session files stay outside the repo (PANDUAN_VIDEO_TMP,
 * PANDUAN_VIDEO_OUT).
 */
export const BASE_URL = process.env.PANDUAN_BASE_URL ?? 'http://127.0.0.1:8080';
export const TMP_DIR = process.env.PANDUAN_VIDEO_TMP ?? join(tmpdir(), 'poolrouter-video-tmp');
export const OUT_DIR =
  process.env.PANDUAN_VIDEO_OUT ?? join(homedir(), 'poolrouter-video', 'konsol');

export default defineConfig({
  testDir: './e2e/video',
  testMatch: '**/*.video.ts',
  globalSetup: './e2e/video/setup.ts',
  outputDir: join(TMP_DIR, 'results'),
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 240_000,
  reporter: 'list',
  expect: { timeout: 10_000 },
  use: {
    baseURL: BASE_URL,
    actionTimeout: 15_000,
    viewport: { width: 1440, height: 900 },
    launchOptions: { slowMo: 400 },
  },
});
