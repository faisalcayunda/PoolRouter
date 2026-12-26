import { readFileSync } from 'node:fs';
import { expect, test, request as apiRequest } from '@playwright/test';
import type { Page } from '@playwright/test';
import { caption, jeda, ketik, mulaiRekaman } from './bantu';

/**
 * 07: one walkthrough from an empty configuration to a client application calling the downstream API.
 * Console steps are recorded as they are; the client steps are drawn on a terminal-style page, and every
 * command there is also executed for real (Playwright request context), so the response on screen is real.
 *
 * Needs the local smoke stack plus:
 *  - the TLS front for the mock Dukcapil (https://mock-tls:8443, signed by a throwaway dev CA); the CA
 *    certificate (public, not a secret) is read from ALUR_CA_PEM,
 *  - the downstream API published on the host (ALUR_API_URL, default http://127.0.0.1:18081).
 * Names are unique on the server and cannot be deleted: bump ALUR_SUFIKS for each re-run.
 */
test.describe.configure({ mode: 'serial' });

const SUFIKS = process.env.ALUR_SUFIKS ? ` ${process.env.ALUR_SUFIKS}` : '';
const NAMA = {
  secret: `VIDEO_API_KEY${(process.env.ALUR_SUFIKS ?? '').replace(/\W/g, '')}`,
  provider: `Video Provider Dukcapil${SUFIKS}`,
  downstream: `Video Downstream${SUFIKS}`,
  endpoint: `Video Endpoint Verifikasi${SUFIKS}`,
  client: `Video Client Aplikasi${SUFIKS}`,
};
const API_URL = process.env.ALUR_API_URL ?? 'http://127.0.0.1:18081';
const CA_PEM = process.env.ALUR_CA_PEM ?? '/private/tmp/smoke/tls/ca.pem';
// Synthetic only. The mock Dukcapil answers every request; the NIK never leaves the local stack.
const NIK_SINTETIS = '0000000000000001';
const NAMA_SINTETIS = 'Budi Santoso';

const TEMPLATE_BODY = `{"NIK":"{{input.NIK}}","NAMA_LGKP":"{{input.NAMA_LGKP}}","api_key":"{{secret.${NAMA.secret}}}"}`;
const SKEMA_RESPONS =
  '{"parser":"status_skor","literal":[{"teks":"Sesuai","status":"sesuai"},{"teks":"Tidak Sesuai","status":"tidak_sesuai"}],"parameter_output":[{"nama":"NAMA_LGKP"}]}';

const TERMINAL_URL = '/__terminal';
const TERMINAL_HTML = `<!doctype html><html lang="id"><head><meta charset="utf-8"><title>Terminal klien</title>
<style>
  html,body{margin:0;height:100%;background:rgb(15,20,25);color:rgb(216,222,233);}
  #bar{height:44px;line-height:44px;padding:0 20px;background:rgb(28,35,43);color:rgb(154,167,180);font:600 16px system-ui,sans-serif;}
  #t{box-sizing:border-box;height:calc(100% - 44px - 56px);padding:18px 28px;overflow:hidden;font:17px/1.45 ui-monospace,Menlo,monospace;white-space:pre-wrap;word-break:break-all;}
  .prompt{color:rgb(143,188,187)}.cmd{color:rgb(235,203,139)}.ok{color:rgb(163,190,140)}.err{color:rgb(191,97,106)}.dim{color:rgb(123,135,148)}.out{color:rgb(229,233,240)}
</style></head><body><div id="bar">Aplikasi klien (terminal)</div><div id="t"></div></body></html>`;

async function pasangTerminal(page: Page): Promise<void> {
  await page.route(`**${TERMINAL_URL}`, (route) =>
    route.fulfill({ contentType: 'text/html', body: TERMINAL_HTML }),
  );
  await page.goto(TERMINAL_URL);
  await expect(page.locator('#t')).toBeVisible();
}

/** Clears the terminal; the next command starts at the top. */
async function bersihkan(page: Page): Promise<void> {
  await page.evaluate(() => {
    document.getElementById('t')!.innerHTML = '';
  });
}

/** Types a shell command with a visible typing effect (done inside the page, so slowMo does not slow it). */
async function perintah(page: Page, teks: string): Promise<void> {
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

async function keluaran(page: Page, teks: string, kelas = 'out'): Promise<void> {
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

function samarkanToken(nilai: unknown): unknown {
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
async function tampilkanRespons(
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

test('07-alur-lengkap-upstream-sampai-api', async ({ browser }) => {
  test.setTimeout(540_000);
  const { page, selesai } = await mulaiRekaman(browser, '07-alur-lengkap-upstream-sampai-api');

  // Step 1: login
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Masuk ke akun' })).toBeVisible();
  await caption(
    page,
    'Langkah 1: masuk ke konsol sebagai platform admin, konfigurasi masih kosong',
  );
  await jeda(page, 2000);
  await ketik(
    page.getByLabel('Nama pengguna'),
    process.env.POOLROUTER_BOOTSTRAP_ADMIN_USERNAME ?? '',
  );
  await page.getByLabel('Kata sandi').fill(process.env.POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD ?? '');
  await jeda(page, 1200);
  await page.getByRole('button', { name: 'Masuk' }).click();
  await expect(page.getByRole('navigation').first()).toBeVisible();
  await caption(
    page,
    'Berhasil masuk: urutan kerja berikutnya secret, provider, pool, endpoint, client',
  );
  await jeda(page, 2000);

  // Step 2: secret
  await page.goto('/secret');
  await caption(
    page,
    'Langkah 2: buat secret yang dibutuhkan provider (nilainya tidak bisa dilihat lagi)',
  );
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Tambah secret' }).first().click();
  const dSecret = page.getByRole('dialog');
  await expect(dSecret).toBeVisible();
  await ketik(dSecret.getByLabel('Nama'), NAMA.secret);
  await dSecret.getByLabel('Nilai').fill('nilai-sintetis-video');
  await jeda(page, 1200);
  await dSecret.getByRole('button', { name: 'Simpan secret' }).click();
  await expect(page.getByRole('row', { name: new RegExp(NAMA.secret) })).toBeVisible();
  await caption(page, 'Secret tersimpan: nilainya selalu tampil "Tersamar"');
  await jeda(page, 2500);

  // Step 3: provider
  await page.goto('/provider/baru');
  await expect(page.getByRole('tab', { name: 'Umum' })).toBeVisible();
  await caption(page, 'Langkah 3: buat provider yang mengarah ke Dukcapil (mock lokal, lewat TLS)');
  await jeda(page, 1500);
  await ketik(page.getByLabel('Nama provider'), NAMA.provider);
  await page.getByLabel('Alamat endpoint (URL)').fill('https://mock-tls:8443/p/video');
  await jeda(page, 1000);
  await caption(page, 'Kepercayaan TLS: CA kustom, karena mock Dukcapil memakai sertifikat CA dev');
  await page.getByRole('button', { name: 'Sertifikat sistem' }).click();
  await page.getByRole('option', { name: 'CA kustom' }).click();
  await page.getByLabel('Sertifikat CA kustom (PEM)').fill(readFileSync(CA_PEM, 'utf8').trim());
  await jeda(page, 2000);

  await caption(page, 'Tab Parameter: elemen yang dikirim client, NIK dan NAMA_LGKP');
  await page.getByRole('tab', { name: 'Parameter' }).click();
  for (const p of [
    { nama: 'NIK', regex: '^\\d{16}$' },
    { nama: 'NAMA_LGKP', regex: null },
  ]) {
    await page.getByRole('button', { name: 'Tambah parameter' }).first().click();
    const dP = page.getByRole('dialog');
    await expect(dP).toBeVisible();
    await ketik(dP.getByLabel('Nama parameter'), p.nama);
    if (p.regex) {
      await dP.getByRole('button', { name: 'Tanpa rule' }).click();
      await page.getByRole('option', { name: 'Regex' }).click();
      await dP.getByLabel('Pola regex').fill(p.regex);
    }
    await jeda(page, 800);
    await dP.getByRole('button', { name: 'Simpan parameter' }).click();
    await expect(dP).toBeHidden();
  }
  await jeda(page, 1800);

  await caption(
    page,
    'Tab Template: body request ke provider, memakai input client dan secret tadi',
  );
  await page.getByRole('tab', { name: 'Template' }).click();
  await page.getByLabel('Template body (JSON)').fill(TEMPLATE_BODY);
  await jeda(page, 3000);

  await caption(page, 'Tab Respons: cara membaca jawaban Dukcapil (Sesuai atau Tidak Sesuai)');
  await page.getByRole('tab', { name: 'Respons' }).click();
  await page.getByLabel('Skema respons (JSON format)').fill(SKEMA_RESPONS);
  await jeda(page, 2500);

  await caption(page, 'Simpan provider');
  await page.getByRole('button', { name: /^Simpan (provider|perubahan)$/ }).click();
  await expect(page.getByText(/tersimpan sebagai versi/)).toBeVisible();
  await caption(page, 'Provider tersimpan sebagai versi 1');
  await jeda(page, 2500);

  // Step 4: upstream pool
  await page.goto('/upstream/baru');
  await expect(page.getByRole('tab', { name: 'Kuota dan laju' })).toBeVisible();
  await caption(page, 'Langkah 4: upstream pool, kuota dan laju per provider');
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Pilih provider' }).click();
  await page.getByRole('option', { name: NAMA.provider, exact: true }).click();
  await page.getByLabel('Kuota harian (request)').fill('500');
  await page.getByLabel('Rate limit per jam (request)').fill('1000');
  await page.getByLabel('Porsi maksimal sync (%)').fill('50');
  await jeda(page, 2000);
  await caption(page, 'Tab Anti-pola: konkurensi dan jeda acak antar-pengiriman (async)');
  await page.getByRole('tab', { name: 'Anti-pola' }).click();
  await page.getByLabel('Ambang konkurensi (request)').fill('5');
  await page.getByLabel('Jeda minimum (ms)').fill('100');
  await page.getByLabel('Jeda maksimum (ms)').fill('500');
  await jeda(page, 2000);
  await page.getByRole('button', { name: 'Simpan', exact: true }).click();
  await expect(page.getByText('Upstream pool disimpan.')).toBeVisible();
  await caption(page, 'Upstream pool tersimpan');
  await jeda(page, 2500);

  // Step 5: downstream pool
  await page.goto('/downstream/baru');
  await caption(
    page,
    'Langkah 5: downstream pool, antrean yang dipakai endpoint, terkait ke upstream pool',
  );
  await jeda(page, 1500);
  await ketik(page.getByLabel('Nama', { exact: true }), NAMA.downstream);
  await page.getByRole('button', { name: 'Pilih upstream pool' }).click();
  await page.getByRole('option', { name: new RegExp(NAMA.provider) }).click();
  await jeda(page, 2000);
  await page.getByRole('button', { name: 'Simpan downstream pool' }).click();
  await expect(page.getByText(/Downstream pool .* disimpan/)).toBeVisible();
  await caption(page, 'Downstream pool tersimpan');
  await jeda(page, 2500);

  // Step 6: endpoint
  await page.goto('/endpoint/baru');
  await caption(page, 'Langkah 6: endpoint menghubungkan provider ke downstream pool');
  await jeda(page, 1500);
  await ketik(page.getByLabel('Nama endpoint'), NAMA.endpoint);
  await page.getByRole('button', { name: 'Pilih…' }).first().click();
  await page.getByRole('option', { name: NAMA.provider, exact: true }).click();
  await page.getByRole('button', { name: 'Pilih…' }).first().click();
  await page.getByRole('option', { name: NAMA.downstream, exact: true }).click();
  await jeda(page, 2500);
  await page.getByRole('button', { name: 'Simpan endpoint' }).click();
  await expect(page.getByText(/Endpoint tersimpan sebagai versi/)).toBeVisible();
  await expect(page).toHaveURL(/\/endpoint\/[0-9a-f-]{36}$/);
  const endpointId = page.url().split('/').pop()!;
  await caption(page, 'Endpoint tersimpan; ID-nya dipakai client di path API');
  await jeda(page, 2500);

  // Step 7: client + endpoint assignment
  await page.goto('/client');
  await caption(page, 'Langkah 7: daftarkan client, aplikasi yang akan memanggil PoolRouter');
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Tambah client' }).click();
  const dClient = page.getByRole('dialog');
  await expect(dClient).toBeVisible();
  await ketik(dClient.getByLabel('Nama client'), NAMA.client);
  await jeda(page, 1200);
  await dClient.getByRole('button', { name: 'Simpan client' }).click();
  await expect(page.getByRole('row', { name: new RegExp(NAMA.client) })).toBeVisible();
  await jeda(page, 2000);
  await page.getByRole('link', { name: `Kelola client ${NAMA.client}` }).click();
  await expect(page.getByRole('heading', { name: NAMA.client })).toBeVisible();
  await caption(
    page,
    'Tugaskan endpoint ke client: client hanya bisa memanggil endpoint yang dicentang',
  );
  const panel = page.getByRole('list', { name: /endpoint/i });
  await panel.getByRole('checkbox', { name: new RegExp(NAMA.endpoint) }).check({ force: true });
  await jeda(page, 2000);
  await page.getByRole('button', { name: 'Simpan endpoint' }).click();
  await expect(page.getByText(/Belum disimpan/)).toBeHidden();
  await caption(page, 'Endpoint tersimpan di client');
  await jeda(page, 2500);
  const urlClient = page.url();

  // Step 8: credential
  await caption(page, 'Langkah 8: buat kredensial OAuth2 client credentials');
  await page.getByRole('link', { name: 'Kredensial', exact: true }).click();
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Buat kredensial' }).first().click();
  const dKred = page.getByRole('dialog');
  await expect(dKred).toBeVisible();
  await jeda(page, 2000);
  await dKred.getByRole('button', { name: 'Buat kredensial' }).click();
  const dOnce = page.getByRole('alertdialog');
  await expect(dOnce).toBeVisible();
  const clientId = await dOnce.getByLabel('Client ID').inputValue();
  const clientSecret = await dOnce.getByLabel('Client secret').inputValue();
  expect(clientId).toMatch(/^[0-9a-f-]{36}$/);
  expect(clientSecret.length).toBeGreaterThan(10);
  await caption(
    page,
    'Client ID dan secret hanya tampil sekali (nilai ini milik client sintetis lokal)',
  );
  await jeda(page, 4500);
  await dOnce.getByRole('button', { name: 'Sudah saya simpan' }).click();
  await caption(page, 'Kredensial aktif; sekarang sisi aplikasi klien');
  await jeda(page, 2000);

  // Step 9: the client calls the API (terminal view, real HTTP calls)
  await pasangTerminal(page);
  const api = await apiRequest.newContext({ baseURL: API_URL });
  const bearer: Record<string, string> = {};
  try {
    await caption(page, 'Langkah 9: aplikasi klien memanggil API downstream PoolRouter');
    await perintah(
      page,
      `export POOLROUTER_URL=${API_URL}\nexport ENDPOINT_ID=${endpointId}\nexport CLIENT_ID=${clientId}\nexport CLIENT_SECRET=********`,
    );
    await jeda(page, 2500);

    // 9a token
    await bersihkan(page);
    await caption(page, 'Langkah 9a: ambil token (OAuth2 client credentials)');
    await perintah(
      page,
      'curl -X POST $POOLROUTER_URL/v1/oauth/token \\\n  -d grant_type=client_credentials \\\n  -d client_id="$CLIENT_ID" \\\n  -d client_secret="$CLIENT_SECRET"',
    );
    const tok = await api.post('/v1/oauth/token', {
      form: { grant_type: 'client_credentials', client_id: clientId, client_secret: clientSecret },
    });
    const tokJson = (await tampilkanRespons(
      page,
      tok.status(),
      tok.statusText(),
      await tok.text(),
    )) as { access_token?: string };
    expect(tok.status()).toBe(200);
    bearer.Authorization = `Bearer ${tokJson.access_token!}`;
    await caption(page, 'Token bearer berlaku 900 detik; dipakai di header Authorization');
    await jeda(page, 4500);

    // 9b sync
    const body = { input: { NAMA_LGKP: NAMA_SINTETIS, NIK: NIK_SINTETIS }, metadata: {} };
    await bersihkan(page);
    await caption(page, 'Langkah 9b: panggilan sync, jawaban langsung dari provider');
    await perintah(
      page,
      `curl -X POST $POOLROUTER_URL/v1/endpoints/$ENDPOINT_ID/sync \\\n  -H "Authorization: Bearer $ACCESS_TOKEN" \\\n  -H "Content-Type: application/json" \\\n  -d '${JSON.stringify(body)}'`,
    );
    const syn = await api.post(`/v1/endpoints/${endpointId}/sync`, { headers: bearer, data: body });
    await tampilkanRespons(page, syn.status(), syn.statusText(), await syn.text());
    expect(syn.status()).toBe(200);
    await caption(
      page,
      'Sync berhasil: status "match" per elemen di `result`, tanpa NIK di response',
    );
    await jeda(page, 5000);

    // 9c async + polling
    const kunci = crypto.randomUUID();
    await bersihkan(page);
    await caption(
      page,
      'Langkah 9c: panggilan async, diterima dulu (202) lalu diproses di antrean',
    );
    await perintah(
      page,
      `curl -X POST $POOLROUTER_URL/v1/endpoints/$ENDPOINT_ID/async \\\n  -H "Authorization: Bearer $ACCESS_TOKEN" \\\n  -H "Idempotency-Key: ${kunci}" \\\n  -H "Content-Type: application/json" \\\n  -d '${JSON.stringify(body)}'`,
    );
    const asy = await api.post(`/v1/endpoints/${endpointId}/async`, {
      headers: { ...bearer, 'Idempotency-Key': kunci },
      data: body,
    });
    const asyJson = (await tampilkanRespons(
      page,
      asy.status(),
      asy.statusText(),
      await asy.text(),
    )) as { queue_id?: string };
    expect(asy.status()).toBe(202);
    await caption(page, 'Async diterima: simpan queue_id, lalu cek statusnya (polling)');
    await jeda(page, 3500);

    await bersihkan(page);
    await caption(
      page,
      'Polling status request sampai status terminal (done, failed, expired, cancelled)',
    );
    await perintah(
      page,
      'curl $POOLROUTER_URL/v1/requests/$QUEUE_ID \\\n  -H "Authorization: Bearer $ACCESS_TOKEN"',
    );
    const terminal = new Set(['done', 'failed', 'expired', 'cancelled']);
    let akhir: { status?: string } = {};
    let hasil: { status: number; statusText: string; teks: string } | undefined;
    for (let i = 1; i <= 30; i++) {
      const r = await api.get(`/v1/requests/${asyJson.queue_id}`, { headers: bearer });
      hasil = { status: r.status(), statusText: r.statusText(), teks: await r.text() };
      akhir = JSON.parse(hasil.teks) as { status?: string };
      if (akhir.status && terminal.has(akhir.status)) break;
      await keluaran(page, `poll #${i}: HTTP ${r.status()}, status=${akhir.status ?? '?'}`, 'dim');
      await page.waitForTimeout(2000);
    }
    await tampilkanRespons(page, hasil!.status, hasil!.statusText, hasil!.teks);
    expect(akhir.status).toBe('done');
    await caption(page, 'Request async selesai: status "done" beserta hasilnya');
    await jeda(page, 6000);
  } finally {
    await api.dispose();
  }

  // Cleanup, still on camera: revoke the credential and deactivate the synthetic client.
  await page.goto(urlClient);
  await expect(page.getByRole('heading', { name: NAMA.client })).toBeVisible();
  await caption(
    page,
    'Langkah 10: bersih-bersih, cabut kredensial lalu nonaktifkan client sintetis',
  );
  await page.getByRole('link', { name: 'Kredensial', exact: true }).click();
  await jeda(page, 1500);
  await page.getByRole('button', { name: /^Cabut kredensial/ }).click();
  const cabut = page.getByRole('dialog', { name: 'Cabut kredensial?' });
  await expect(cabut).toBeVisible();
  await ketik(cabut.getByLabel('Alasan'), 'Video alur lengkap: kredensial sintetis dicabut');
  await jeda(page, 1200);
  await cabut.getByRole('button', { name: 'Cabut kredensial', exact: true }).click();
  await expect(page.getByText(/Dicabut/).first()).toBeVisible();
  await jeda(page, 2000);
  await page.goto(urlClient);
  await expect(page.getByRole('heading', { name: NAMA.client })).toBeVisible();
  await page.getByRole('button', { name: 'Nonaktifkan client' }).click();
  const non = page.getByRole('dialog', { name: 'Nonaktifkan client?' });
  await expect(non).toBeVisible();
  await ketik(non.getByLabel('Alasan'), 'Video alur lengkap: client sintetis selesai dipakai');
  await jeda(page, 1200);
  await non.getByRole('button', { name: 'Nonaktifkan client', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Aktifkan client', exact: true })).toBeVisible();
  await caption(
    page,
    'Selesai: dari konfigurasi kosong sampai aplikasi klien berhasil memanggil API',
  );
  await jeda(page, 3500);
  await selesai();
});
