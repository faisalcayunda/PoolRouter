import { expect } from '@playwright/test';
import type { Page } from '@playwright/test';

/**
 * Terminal-style page for the client-side steps of the walkthrough videos. The commands typed on screen
 * are shown only; the specs execute the real HTTP calls themselves and print the real response here.
 */
const TERMINAL_URL = '/__terminal';
const TERMINAL_HTML = `<!doctype html><html lang="id"><head><meta charset="utf-8"><title>Terminal klien</title>
<style>
  html,body{margin:0;height:100%;background:rgb(15,20,25);color:rgb(216,222,233);}
  #bar{height:44px;line-height:44px;padding:0 20px;background:rgb(28,35,43);color:rgb(154,167,180);font:600 16px system-ui,sans-serif;}
  #t{box-sizing:border-box;height:calc(100% - 44px - 56px);padding:18px 28px;overflow:hidden;font:17px/1.45 ui-monospace,Menlo,monospace;white-space:pre-wrap;word-break:break-all;}
  .prompt{color:rgb(143,188,187)}.cmd{color:rgb(235,203,139)}.ok{color:rgb(163,190,140)}.err{color:rgb(191,97,106)}.dim{color:rgb(123,135,148)}.out{color:rgb(229,233,240)}
</style></head><body><div id="bar">Aplikasi klien (terminal)</div><div id="t"></div></body></html>`;

export async function pasangTerminal(page: Page): Promise<void> {
  await page.route(`**${TERMINAL_URL}`, (route) =>
    route.fulfill({ contentType: 'text/html', body: TERMINAL_HTML }),
  );
  await page.goto(TERMINAL_URL);
  await expect(page.locator('#t')).toBeVisible();
}

/** Clears the terminal; the next command starts at the top. */
export async function bersihkan(page: Page): Promise<void> {
  await page.evaluate(() => {
    document.getElementById('t')!.innerHTML = '';
  });
}

/** Types a shell command with a visible typing effect (done inside the page, so slowMo does not slow it). */
export async function perintah(page: Page, teks: string): Promise<void> {
  await page.evaluate(async (t) => {
    const el = document.getElementById('t')!;
    const baris = document.createElement('div');
    const p = document.createElement('span');
    p.className = 'prompt';
    p.textContent = '$ ';
    const c = document.createElement('span');
    c.className = 'cmd';
    baris.append(p, c);
    el.append(baris);
    for (const ch of t) {
      c.textContent += ch;
      el.scrollTop = el.scrollHeight;
      await new Promise((r) => setTimeout(r, ch === '\n' ? 120 : 14));
    }
  }, teks);
}

export async function keluaran(page: Page, teks: string, kelas = 'out'): Promise<void> {
  await page.evaluate(
    ([t, k]) => {
      const el = document.getElementById('t')!;
      const baris = document.createElement('div');
      baris.className = k;
      baris.textContent = t;
      el.append(baris);
      el.scrollTop = el.scrollHeight;
    },
    [teks, kelas] as const,
  );
}

export function samarkanToken(nilai: unknown): unknown {
  if (Array.isArray(nilai)) return nilai.map(samarkanToken);
  if (nilai && typeof nilai === 'object') {
    return Object.fromEntries(
      Object.entries(nilai).map(([k, v]) => [
        k,
        k === 'access_token' && typeof v === 'string'
          ? `${v.slice(0, 12)}...(disamarkan)`
          : samarkanToken(v),
      ]),
    );
  }
  return nilai;
}

/** Shows the real response: status line (green for 2xx) and pretty-printed JSON with the token masked. */
export async function tampilkanRespons(
  page: Page,
  status: number,
  statusText: string,
  teks: string,
): Promise<unknown> {
  let json: unknown;
  try {
    json = JSON.parse(teks);
  } catch {
    json = undefined;
  }
  await keluaran(page, `HTTP ${status} ${statusText}`.trim(), status < 300 ? 'ok' : 'err');
  await keluaran(page, json === undefined ? teks : JSON.stringify(samarkanToken(json), null, 2));
  return json;
}
