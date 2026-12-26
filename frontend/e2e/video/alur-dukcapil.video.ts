import { expect, test, request as apiRequest } from '@playwright/test';
import { caption, jeda, ketik, mulaiRekaman } from './bantu';
import { bersihkan, keluaran, pasangTerminal, perintah, tampilkanRespons } from './terminal';

/**
 * 08: setting up PoolRouter for Dukcapil "Verify By Elemen", from admin login until a client application
 * consumes the API. The provider mirrors the real Dukcapil request (GET with a JSON body); the base URL
 * points at the local mock behind the TLS front (https://mock-tls:8443), with the real path shape.
 *
 * Needs the local smoke stack and the downstream API published on the host (ALUR_API_URL, default
 * http://127.0.0.1:18081). Names are unique on the server and cannot be deleted: bump ALUR_SUFIKS for
 * each re-run (default: a timestamp).
 *
 * Only the elements the client sends in this demo (NIK, NAMA_LGKP) are templated as {{input.*}}: the
 * runtime fails a render when a referenced input is missing, so the other optional Dukcapil elements stay
 * literal empty strings.
 */
test.describe.configure({ mode: 'serial' });

const SUFIKS_MENTAH =
  process.env.ALUR_SUFIKS ?? new Date().toISOString().slice(5, 16).replace(/\D/g, '');
const SUFIKS = ` ${SUFIKS_MENTAH}`;
const SUFIKS_SECRET = SUFIKS_MENTAH.replace(/\W/g, '');
const NAMA = {
  secretUser: `DUKCAPIL_USER_ID_${SUFIKS_SECRET}`,
  secretSandi: `DUKCAPIL_PASSWORD_${SUFIKS_SECRET}`,
  provider: `Dukcapil Verify By Elemen${SUFIKS}`,
  upstream: `Dukcapil Verify By Elemen${SUFIKS}`,
  downstream: `Antrean Dukcapil${SUFIKS}`,
  endpoint: `Verifikasi NIK Dukcapil${SUFIKS}`,
  client: `Aplikasi Contoh${SUFIKS}`,
};
const API_URL = process.env.ALUR_API_URL ?? 'http://127.0.0.1:18081';
// Synthetic only. The mock answers every request; nothing leaves the local stack. The account id is a placeholder.
const BASE_URL_PROVIDER =
  'https://mock-tls:8443/p/dukcapil/dukcapil/get_json/000000000000000/CALL_VERIFY_BY_ELEMEN';
const NIK_SINTETIS = '0000000000000001';
const NAMA_SINTETIS = 'Budi Santoso';

const TEMPLATE_BODY = JSON.stringify(
  {
    USER_ID: `{{secret.${NAMA.secretUser}}}`,
    PASSWORD: `{{secret.${NAMA.secretSandi}}}`,
    IP_USER: '192.0.2.10',
    TRESHOLD: '80',
    NIK: '{{input.NIK}}',
    NO_KK: '',
    NAMA_LGKP: '{{input.NAMA_LGKP}}',
    JENIS_KLMIN: '',
    TMPT_LHR: '',
    TGL_LHR: '',
    AGAMA: '',
    STATUS_KAWIN: '',
    JENIS_PKRJN: '',
    ALAMAT: '',
    PROP_NAME: '',
    NO_PROP: '',
    KAB_NAME: '',
    NO_KAB: '',
    KEC_NAME: '',
    NO_KEC: '',
    KEL_NAME: '',
    NO_KEL: '',
    NO_RT: ' ',
    NO_RW: ' ',
    // The runtime only resolves system.kode_transaksi (the console validator accepts any system.* key).
    transactionId: '{{system.kode_transaksi}}',
  },
  null,
  2,
);
const SKEMA_RESPONS =
  '{"parser":"status_skor","literal":[{"teks":"Sesuai","status":"sesuai"},{"teks":"Tidak Sesuai","status":"tidak_sesuai"}],"parameter_output":[{"nama":"NAMA_LGKP"}]}';

test('08-dukcapil-full-step', async ({ browser }) => {
  test.setTimeout(720_000);
  const { page, selesai } = await mulaiRekaman(browser, '08-dukcapil-full-step');

  // Step 1: login
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Masuk ke akun' })).toBeVisible();
  await caption(
    page,
    'Langkah 1: masuk ke konsol sebagai platform admin untuk menyiapkan Dukcapil Verify By Elemen',
  );
  await jeda(page, 2500);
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
    'Urutan kerja: secret, provider, upstream pool, downstream pool, endpoint, client, kredensial',
  );
  await jeda(page, 2500);

  // Step 2: secrets
  await page.goto('/secret');
  await caption(
    page,
    'Langkah 2: simpan kredensial Dukcapil sebagai secret (nilai di sini sintetis dan tidak bisa dilihat lagi)',
  );
  await jeda(page, 2000);
  for (const s of [
    { nama: NAMA.secretUser, nilai: 'contoh-user' },
    { nama: NAMA.secretSandi, nilai: 'Zr7!qK2m-contoh-sandi-9xT' },
  ]) {
    await page.getByRole('button', { name: 'Tambah secret' }).first().click();
    const d = page.getByRole('dialog');
    await expect(d).toBeVisible();
    await ketik(d.getByLabel('Nama'), s.nama);
    await d.getByLabel('Nilai').fill(s.nilai);
    await jeda(page, 1200);
    await d.getByRole('button', { name: 'Simpan secret' }).click();
    await expect(page.getByRole('row', { name: new RegExp(s.nama) })).toBeVisible();
    await jeda(page, 1500);
  }
  await caption(page, 'Dua secret tersimpan: nilainya selalu tampil "Tersamar"');
  await jeda(page, 3000);

  // Step 3: provider
  await page.goto('/provider/baru');
  await expect(page.getByRole('tab', { name: 'Umum' })).toBeVisible();
  await caption(page, 'Langkah 3: buat provider "Dukcapil Verify By Elemen"');
  await jeda(page, 1800);
  await ketik(page.getByLabel('Nama provider'), NAMA.provider);
  await caption(
    page,
    'Alamat provider: di sini mock lokal lewat TLS; di produksi diisi alamat relay bastion Dukcapil',
  );
  await page.getByLabel('Alamat endpoint (URL)').fill(BASE_URL_PROVIDER);
  await jeda(page, 4500);

  await caption(page, 'Metode GET: Dukcapil menerima body JSON pada request GET');
  const metode = page.locator('[data-field="metode"]').getByRole('button');
  await metode.click();
  await page.getByRole('option', { name: 'GET', exact: true }).click();
  await expect(metode).toContainText('GET');
  await jeda(page, 2500);

  await caption(
    page,
    'Kepercayaan TLS "Tanpa verifikasi": kemungkinan besar dibutuhkan untuk relay bastion di produksi',
  );
  const tls = page.locator('[data-field="tls_trust"]').getByRole('button');
  await tls.click();
  await page.getByRole('option', { name: 'Tanpa verifikasi (tidak aman)' }).click();
  await expect(page.getByText('Sertifikat server tidak diperiksa')).toBeVisible();
  await jeda(page, 5000);

  await caption(page, 'Tab Parameter: NIK wajib 16 digit, NAMA_LGKP elemen yang dikirim client');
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
  await caption(
    page,
    'Elemen lain (TGL_LHR, ALAMAT, dan seterusnya) ditambah sebagai parameter bila client mengirimnya',
  );
  await jeda(page, 3500);

  await caption(
    page,
    'Tab Template: body persis bentuk Dukcapil, kredensial dari secret, NIK dan nama dari input client',
  );
  await page.getByRole('tab', { name: 'Template' }).click();
  const editor = page.getByLabel('Template body (JSON)');
  await editor.fill(TEMPLATE_BODY);
  await jeda(page, 3500);
  const kotak = await editor.boundingBox();
  if (kotak) {
    await page.mouse.move(kotak.x + kotak.width / 2, kotak.y + kotak.height / 2);
    for (let i = 0; i < 4; i++) {
      await page.mouse.wheel(0, 260);
      await jeda(page, 1500);
    }
  }
  await caption(
    page,
    'Elemen opsional yang tidak dikirim client tetap string kosong; NO_RT dan NO_RW satu spasi; transactionId diisi sistem',
  );
  await jeda(page, 4000);

  await caption(page, 'Tab Respons: Sesuai atau Tidak Sesuai dibaca per elemen');
  await page.getByRole('tab', { name: 'Respons' }).click();
  await page.getByLabel('Skema respons (JSON format)').fill(SKEMA_RESPONS);
  await jeda(page, 3000);

  await caption(page, 'Simpan provider');
  await page.getByRole('button', { name: /^Simpan (provider|perubahan)$/ }).click();
  await expect(page.getByText(/tersimpan sebagai versi/)).toBeVisible();
  await caption(page, 'Provider tersimpan sebagai versi 1');
  await jeda(page, 3000);

  // Step 4: upstream pool
  await page.goto('/upstream/baru');
  await expect(page.getByRole('tab', { name: 'Kuota dan laju' })).toBeVisible();
  await caption(page, 'Langkah 4: upstream pool, kuota dan laju panggilan ke Dukcapil');
  await jeda(page, 1800);
  await page.getByRole('button', { name: 'Pilih provider' }).click();
  await page.getByRole('option', { name: NAMA.provider, exact: true }).click();
  await page.getByLabel('Kuota harian (request)').fill('1000');
  await page.getByLabel('Rate limit per jam (request)').fill('200');
  await page.getByLabel('Porsi maksimal sync (%)').fill('50');
  await jeda(page, 2500);
  await caption(page, 'Tab Anti-pola: konkurensi dan jeda acak antar-pengiriman (async)');
  await page.getByRole('tab', { name: 'Anti-pola' }).click();
  await page.getByLabel('Ambang konkurensi (request)').fill('5');
  await page.getByLabel('Jeda minimum (ms)').fill('100');
  await page.getByLabel('Jeda maksimum (ms)').fill('500');
  await jeda(page, 2500);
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
  await jeda(page, 1800);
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
  await caption(
    page,
    'Langkah 6: endpoint "Verifikasi NIK Dukcapil" menghubungkan provider ke antrean',
  );
  await jeda(page, 1800);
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
  await jeda(page, 3000);

  // Step 7: client + endpoint assignment
  await page.goto('/client');
  await caption(
    page,
    'Langkah 7: daftarkan client "Aplikasi Contoh", aplikasi yang akan memanggil API',
  );
  await jeda(page, 1800);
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
  await jeda(page, 1800);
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
  await jeda(page, 5000);
  await dOnce.getByRole('button', { name: 'Sudah saya simpan' }).click();
  await caption(page, 'Kredensial aktif; sekarang sisi aplikasi klien');
  await jeda(page, 2500);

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
    await caption(page, 'Langkah 9b: panggilan sync, verifikasi NIK dan nama, jawaban langsung');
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
    await jeda(page, 5500);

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
    await jeda(page, 6500);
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
  await jeda(page, 1800);
  await page.getByRole('button', { name: /^Cabut kredensial/ }).click();
  const cabut = page.getByRole('dialog', { name: 'Cabut kredensial?' });
  await expect(cabut).toBeVisible();
  await ketik(cabut.getByLabel('Alasan'), 'Video Dukcapil: kredensial sintetis dicabut');
  await jeda(page, 1200);
  await cabut.getByRole('button', { name: 'Cabut kredensial', exact: true }).click();
  await expect(page.getByText(/Dicabut/).first()).toBeVisible();
  await jeda(page, 2000);
  await page.goto(urlClient);
  await expect(page.getByRole('heading', { name: NAMA.client })).toBeVisible();
  await page.getByRole('button', { name: 'Nonaktifkan client' }).click();
  const non = page.getByRole('dialog', { name: 'Nonaktifkan client?' });
  await expect(non).toBeVisible();
  await ketik(non.getByLabel('Alasan'), 'Video Dukcapil: client sintetis selesai dipakai');
  await jeda(page, 1200);
  await non.getByRole('button', { name: 'Nonaktifkan client', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Aktifkan client', exact: true })).toBeVisible();
  await caption(
    page,
    'Selesai: dari konfigurasi kosong sampai aplikasi klien berhasil memanggil API Dukcapil',
  );
  await jeda(page, 3500);
  await selesai();
});
