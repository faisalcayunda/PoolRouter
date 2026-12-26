import { test, expect } from '@playwright/test';
import { caption, jeda, ketik, mulaiRekaman } from './bantu';
import { SESI } from './setup';

/**
 * One recorded walkthrough per main flow of the admin console. Data is synthetic ("Contoh ...").
 * The TOTP flow only shows the settings page; it never enrolls.
 */
test.describe.configure({ mode: 'serial' });

test('01-login-dashboard', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '01-login-dashboard');
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Masuk ke akun' })).toBeVisible();
  await caption(page, 'Langkah 1: buka konsol PoolRouter, halaman masuk tampil');
  await jeda(page, 2000);
  await caption(page, 'Langkah 2: isi nama pengguna');
  await ketik(
    page.getByLabel('Nama pengguna'),
    process.env.POOLROUTER_BOOTSTRAP_ADMIN_USERNAME ?? '',
  );
  await caption(page, 'Langkah 3: isi kata sandi (tersamar)');
  await page.getByLabel('Kata sandi').fill(process.env.POOLROUTER_BOOTSTRAP_ADMIN_PASSWORD ?? '');
  await jeda(page, 1500);
  await caption(page, 'Langkah 4: tekan Masuk');
  await page.getByRole('button', { name: 'Masuk' }).click();
  await expect(page.getByRole('navigation').first()).toBeVisible();
  await caption(page, 'Berhasil masuk: menu navigasi ada di sisi kiri');
  await jeda(page, 2500);
  await caption(page, 'Langkah 5: buka Dashboard monitoring');
  await page.getByRole('link', { name: 'Dashboard', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Dashboard monitoring' })).toBeVisible();
  await jeda(page, 3000);
  await caption(page, 'Langkah 6: ganti jendela waktu menjadi 24 jam');
  await page.getByRole('radio', { name: '24 jam' }).check({ force: true });
  await jeda(page, 3000);
  await selesai();
});

// Names are unique on the server and accounts cannot be deleted: bump PANDUAN_SUFIKS for each re-run.
const SUFIKS = process.env.PANDUAN_SUFIKS ?? '01';
const PENGGUNA_CONTOH = `contoh-operator-${SUFIKS}`;
const CLIENT_CONTOH = `Contoh Client ${SUFIKS}`;

test('02-manajemen-pengguna', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '02-manajemen-pengguna', SESI.admin);
  await page.goto('/pengguna');
  await expect(page.getByRole('heading', { name: 'Pengguna dan peran' })).toBeVisible();
  await caption(page, 'Langkah 1: daftar pengguna admin dan perannya');
  await jeda(page, 2500);

  await caption(page, 'Langkah 2: tekan Tambah pengguna');
  await page.getByRole('button', { name: 'Tambah pengguna' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await caption(page, 'Langkah 3: isi username (nama contoh sintetis)');
  await ketik(dialog.getByLabel('Username'), PENGGUNA_CONTOH);
  await caption(page, 'Langkah 4: isi alasan, dicatat di audit');
  await ketik(dialog.getByLabel('Alasan'), 'Contoh panduan: akun operator sintetis');
  await jeda(page, 1500);
  await caption(page, 'Langkah 5: tekan Buat pengguna');
  await dialog.getByRole('button', { name: 'Buat pengguna' }).click();
  await expect(
    page.getByTestId('dialog-body').getByText('Kata sandi sementara', { exact: true }),
  ).toBeVisible();
  await caption(page, 'Kata sandi sementara hanya tampil sekali; pengguna wajib menggantinya');
  await jeda(page, 3000);
  await page.getByRole('alertdialog').getByRole('button', { name: 'Sudah saya simpan' }).click();

  await caption(page, 'Langkah 6: konsol membuka detail pengguna yang baru dibuat');
  await expect(page.getByRole('heading', { name: PENGGUNA_CONTOH })).toBeVisible();
  await caption(page, 'Detail pengguna: belum punya peran');
  await jeda(page, 2000);

  await caption(page, 'Langkah 7: beri peran Operator');
  await page.getByRole('button', { name: 'Beri peran' }).first().click();
  const beri = page.getByRole('dialog');
  await beri.getByRole('button', { name: /Peran/ }).first().click();
  await page.getByRole('option', { name: 'Operator' }).click();
  await ketik(beri.getByLabel('Alasan'), 'Contoh panduan: peran operator');
  await jeda(page, 1200);
  await beri.getByRole('button', { name: 'Beri peran' }).click();
  await expect(page.getByText(/Diberikan/)).toBeVisible();
  await caption(page, 'Peran Operator sudah diberikan');
  await jeda(page, 2500);

  await caption(page, 'Langkah 8: nonaktifkan akun');
  await page.getByRole('button', { name: 'Nonaktifkan akun' }).click();
  const non = page.getByRole('alertdialog');
  await ketik(non.getByLabel('Alasan'), 'Contoh panduan: akun sintetis selesai dipakai');
  await jeda(page, 1200);
  await non.getByRole('button', { name: 'Nonaktifkan akun' }).click();
  await expect(page.getByRole('button', { name: 'Aktifkan akun', exact: true })).toBeVisible();
  await caption(page, 'Akun nonaktif: tidak bisa masuk lagi');
  await jeda(page, 3000);
  await selesai();
});

test('03-client-kredensial', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '03-client-kredensial', SESI.admin);
  await page.goto('/client');
  await expect(page.getByRole('heading', { name: 'Client dan kredensial' })).toBeVisible();
  await caption(page, 'Langkah 1: daftar client, aplikasi yang memanggil PoolRouter');
  await jeda(page, 2500);

  await caption(page, 'Langkah 2: tekan Tambah client');
  await page.getByRole('button', { name: 'Tambah client' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await caption(page, 'Langkah 3: isi nama client (nama contoh sintetis)');
  await ketik(dialog.getByLabel('Nama client'), CLIENT_CONTOH);
  await jeda(page, 1200);
  await caption(page, 'Langkah 4: tekan Simpan client');
  await dialog.getByRole('button', { name: 'Simpan client' }).click();
  const baris = page.getByRole('row', { name: new RegExp(CLIENT_CONTOH) });
  await expect(baris).toBeVisible();
  await caption(page, 'Client baru muncul di daftar');
  await jeda(page, 2500);

  await caption(page, 'Langkah 5: buat kredensial untuk client ini');
  await baris.getByRole('link', { name: /Buat kredensial/ }).click();
  await expect(page.getByRole('heading', { name: /Kredensial/ }).first()).toBeVisible();
  await jeda(page, 2000);
  await page.getByRole('button', { name: 'Buat kredensial' }).first().click();
  const buat = page.getByRole('dialog');
  await expect(buat).toBeVisible();
  await caption(page, 'Pilih jenis kredensial dan masa berlaku, lalu buat');
  await jeda(page, 2500);
  await buat.getByRole('button', { name: 'Buat kredensial' }).click();
  await expect(page.getByRole('alertdialog')).toBeVisible();
  await caption(page, 'Secret hanya tampil sekali; simpan sebelum menutup dialog');
  await jeda(page, 3500);
  await page.getByRole('alertdialog').getByRole('button').last().click();
  await expect(page.getByRole('button', { name: /^Cabut kredensial/ })).toBeVisible();
  await caption(page, 'Kredensial aktif tercatat di tabel');
  await jeda(page, 2500);

  await caption(page, 'Langkah 6: cabut kredensial');
  await page.getByRole('button', { name: /^Cabut kredensial/ }).click();
  const cabut = page.getByRole('dialog', { name: 'Cabut kredensial?' });
  await expect(cabut).toBeVisible();
  await ketik(cabut.getByLabel('Alasan'), 'Contoh panduan: kredensial sintetis dicabut');
  await jeda(page, 1500);
  await cabut.getByRole('button', { name: 'Cabut kredensial', exact: true }).click();
  await expect(page.getByText(/Dicabut/).first()).toBeVisible();
  await caption(page, 'Kredensial berstatus dicabut');
  await jeda(page, 2500);

  await caption(page, 'Langkah 7: kembali ke daftar, nonaktifkan client contoh');
  await page.goto('/client');
  await page.getByRole('link', { name: `Kelola client ${CLIENT_CONTOH}` }).click();
  await expect(page.getByRole('heading', { name: CLIENT_CONTOH })).toBeVisible();
  await jeda(page, 2000);
  await page.getByRole('button', { name: 'Nonaktifkan client' }).click();
  const non = page.getByRole('dialog', { name: 'Nonaktifkan client?' });
  await expect(non).toBeVisible();
  await ketik(non.getByLabel('Alasan'), 'Contoh panduan: client sintetis selesai dipakai');
  await jeda(page, 1500);
  await non.getByRole('button', { name: 'Nonaktifkan client', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Aktifkan client', exact: true })).toBeVisible();
  await caption(page, 'Client nonaktif: request barunya ditolak');
  await jeda(page, 3000);
  await selesai();
});

test('04-pool-provider-endpoint', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '04-pool-provider-endpoint', SESI.admin);
  // Read-only tour of the seeded configuration; nothing is saved.
  const layar = [
    {
      rute: '/provider',
      judul: 'Provider',
      teks: 'Langkah 1: provider, API pihak ketiga yang dipanggil PoolRouter',
      tautan: /^Ubah provider/,
      detail: 'Detail provider: alamat, metode, dan versi (tidak diubah)',
    },
    {
      rute: '/upstream',
      judul: 'Upstream pool',
      teks: 'Langkah 2: upstream pool, kuota harian per provider',
      tautan: /^Ubah upstream pool/,
      detail: 'Detail upstream pool: kuota, rate limit, dan porsi sync (tidak diubah)',
    },
    {
      rute: '/downstream',
      judul: 'Downstream pool',
      teks: 'Langkah 3: downstream pool, terkait satu upstream pool',
      tautan: /^Buka downstream pool/,
      detail: 'Detail downstream pool: TTL antrean dan upstream terkait (tidak diubah)',
    },
    {
      rute: '/endpoint',
      judul: 'Endpoint',
      teks: 'Langkah 4: endpoint menghubungkan provider ke downstream pool',
      tautan: /^Ubah endpoint/,
      detail: 'Detail endpoint: parameter dan kontrak metadata (tidak diubah)',
    },
  ];
  for (const l of layar) {
    await page.goto(l.rute);
    await expect(page.getByRole('heading', { name: l.judul, exact: true, level: 1 })).toBeVisible();
    await caption(page, l.teks);
    await jeda(page, 3000);
    await page.getByRole('link', { name: l.tautan }).first().click();
    await expect(page.getByRole('heading', { level: 1 })).not.toHaveText(l.judul);
    await caption(page, l.detail);
    await jeda(page, 3500);
  }
  await page.goto('/endpoint');
  await caption(page, 'Selesai: konfigurasi hanya dilihat, tidak ada yang diubah');
  await jeda(page, 2500);
  await selesai();
});

test('05-audit-akses', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '05-audit-akses', SESI.auditor);
  await page.goto('/audit');
  await expect(page.getByRole('heading', { name: 'Audit akses', level: 1 })).toBeVisible();
  await caption(page, 'Langkah 1: audit akses, catatan hanya bisa dibaca (akun auditor)');
  await jeda(page, 3000);
  await caption(page, 'Langkah 2: buka filter Aksi');
  await page.getByRole('button', { name: /Aksi/ }).first().click();
  await jeda(page, 2000);
  await page.getByRole('option', { name: 'Ubah peran' }).click();
  await caption(page, 'Langkah 3: pilih aksi "Ubah peran", lalu tekan Cari');
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Cari' }).click();
  await expect(page.getByRole('row').nth(1)).toBeVisible();
  await jeda(page, 3000);
  await caption(page, 'Langkah 4: saring juga per pengguna, pakai ID dari baris pertama');
  const idPengguna = (
    await page.getByRole('row').nth(1).getByRole('cell').nth(1).innerText()
  ).trim();
  await ketik(page.getByRole('textbox', { name: 'Pengguna' }), idPengguna);
  await jeda(page, 1200);
  await page.getByRole('button', { name: 'Cari' }).click();
  await jeda(page, 3500);
  await caption(page, 'Langkah 5: lihat pilihan rentang waktu di kalender');
  await page.getByRole('button', { name: /Pilih rentang tanggal/ }).click();
  await jeda(page, 3000);
  await page.keyboard.press('Escape');
  await caption(page, 'Langkah 6: kosongkan filter, kembali ke semua catatan');
  await page.getByRole('textbox', { name: 'Pengguna' }).clear();
  await page.getByRole('button', { name: /Aksi/ }).first().click();
  await page.getByRole('option', { name: 'Semua' }).click();
  await jeda(page, 1500);
  await page.getByRole('button', { name: 'Cari' }).click();
  await jeda(page, 3500);
  await selesai();
});

test('06-pengaturan-totp', async ({ browser }) => {
  const { page, selesai } = await mulaiRekaman(browser, '06-pengaturan-totp', SESI.admin);
  await page.goto('/keamanan');
  await expect(page.getByRole('heading', { name: 'Keamanan akun', level: 1 })).toBeVisible();
  await caption(page, 'Langkah 1: halaman Keamanan akun (menu akun di dasar sidebar)');
  await jeda(page, 3000);
  await caption(page, 'Langkah 2: verifikasi dua langkah (TOTP) berstatus Nonaktif');
  await page.getByRole('heading', { name: /Verifikasi dua langkah/ }).scrollIntoViewIfNeeded();
  await jeda(page, 3500);
  await caption(page, 'Tombol Aktifkan memulai pendaftaran; video ini tidak mendaftarkan TOTP');
  await jeda(page, 3500);
  await caption(page, 'Langkah 3: di bawahnya ada pengaturan Ganti kata sandi');
  await page.getByRole('heading', { name: 'Ganti kata sandi' }).scrollIntoViewIfNeeded();
  await jeda(page, 3500);
  await selesai();
});
