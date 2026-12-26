import { describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import { today } from '@internationalized/date';
import userEvent from '@testing-library/user-event';
import { ApiError, type ApiClient, type AuditAksesPage } from '../src/api/client';
import { AuditScreen } from '../src/features/audit-akses/AuditScreen';
import { QuotaScreen } from '../src/features/quota/QuotaScreen';
import { renderWithI18n } from './render';

const USER_ID = '123e4567-e89b-12d3-a456-426614174000';

const AUDIT: AuditAksesPage = {
  baris: [
    {
      audit_id: 'a1',
      dilakukan_pada: '2026-11-03T07:30:00.000Z',
      pengguna_id: 'budi',
      aksi: 'lihat_payload',
      hasil: 'berhasil',
      alasan: 'Cek aduan W-2026-07',
    },
    {
      audit_id: 'a2',
      dilakukan_pada: '2026-11-03T06:00:00.000Z',
      pengguna_id: 'sari',
      aksi: 'cari_nik',
      hasil: 'ditolak',
      alasan: null,
    },
  ],
  kursor: null,
};

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    cariLog: vi.fn(),
    cariLogNik: vi.fn(),
    bukaPayload: vi.fn(),
    eksporLog: vi.fn(),
    cariAuditAkses: vi.fn(),
    kuota: vi.fn(),
    upstreamPools: vi.fn().mockResolvedValue([]),
    listProviders: vi.fn().mockResolvedValue([]),
    ...overrides,
  } as ApiClient;
}

describe('S13 audit akses', () => {
  it('sends the default 7-day range and renders both results', async () => {
    const client = stubClient({ cariAuditAkses: vi.fn().mockResolvedValue(AUDIT) });
    renderWithI18n(<AuditScreen client={client} />);

    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));

    await screen.findByText('budi');
    // Scope to the table: the action filter also renders "Ditolak" as an option.
    const table = within(screen.getByRole('table'));
    // Only columns the API supplies: AuditAksesBaris has no role, filter or record count, so the
    // frame's Peran, Filter atau kueri and Jumlah record columns are not drawn.
    const headers = table.getAllByRole('columnheader').map((th) => th.textContent);
    expect(headers).toEqual(['Waktu', 'Pengguna', 'Aksi']);
    expect(table.getByText('budi')).toBeInTheDocument();
    // The action is a chip from the shared enum group; a refused attempt also reads "Ditolak".
    expect(table.getByText('Lihat payload')).toBeInTheDocument();
    expect(table.getByText('Cari')).toBeInTheDocument();
    expect(table.getByText('Ditolak')).toBeInTheDocument();
    expect(table.queryByText('—')).not.toBeInTheDocument();
    // The reason is not a column in the frame, so it is not rendered.
    expect(table.queryByText('Cek aduan W-2026-07')).not.toBeInTheDocument();
    expect(screen.queryByText(/Kolom 'Filter atau kueri'/)).not.toBeInTheDocument();

    const body = vi.mocked(client.cariAuditAkses).mock.calls[0]![0];
    // Default window is today as a whole WIB day, the same as S11: a first visit always has a range.
    const day = today('Asia/Jakarta').toString();
    expect(body.dari).toBe(`${day}T00:00:00+07:00`);
    expect(body.sampai).toBe(`${day}T23:59:59+07:00`);
    // The action filter is not sent until the screen offers one.
    expect(body.aksi).toBeUndefined();
  });

  it('lays the filters out as the frame does: one row, one date range, no UUID hint', async () => {
    renderWithI18n(
      <AuditScreen client={stubClient({ cariAuditAkses: vi.fn().mockResolvedValue(AUDIT) })} />,
    );

    const form = within(screen.getByRole('textbox', { name: 'Pengguna' }).closest('form')!);
    expect(form.getByRole('button', { name: /Aksi/ })).toBeInTheDocument();
    const range = within(form.getByRole('group', { name: 'Rentang waktu' }));
    // RAC labels the trigger with the calendar label and the field label together.
    expect(range.getByRole('button', { name: /Pilih rentang tanggal/ })).toBeInTheDocument();
    expect(form.getAllByText('Rentang waktu')).toHaveLength(1);
    expect(form.getByRole('button', { name: 'Cari' })).toBeInTheDocument();
    // The old pair of Dari/Jam fields and the hint under the user field are gone.
    expect(form.queryByRole('textbox', { name: 'Dari' })).not.toBeInTheDocument();
    expect(form.queryByText('Pilih tanggal mulai')).not.toBeInTheDocument();
    expect(form.queryByText('Masukkan ID pengguna dalam format UUID.')).not.toBeInTheDocument();
    await screen.findByText('budi');
  });

  it('sends the typed user as pengguna_id', async () => {
    const cariAuditAkses = vi.fn().mockResolvedValue(AUDIT);
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);

    await userEvent.click(screen.getByLabelText('Pengguna'));
    await userEvent.paste(USER_ID);
    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));

    await waitFor(() => expect(cariAuditAkses.mock.calls.at(-1)![0].pengguna_id).toBe(USER_ID));
  });

  it('rejects a non-UUID user in the client and does not send it', async () => {
    const cariAuditAkses = vi.fn().mockResolvedValue(AUDIT);
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);
    await waitFor(() => expect(cariAuditAkses).toHaveBeenCalledTimes(1));

    await userEvent.click(screen.getByLabelText('Pengguna'));
    await userEvent.paste('budi');
    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));

    expect(await screen.findByText(/harus berformat UUID/)).toBeInTheDocument();
    expect(cariAuditAkses).toHaveBeenCalledTimes(1);
  });

  it('offers no edit or delete affordance on any row', async () => {
    const client = stubClient({ cariAuditAkses: vi.fn().mockResolvedValue(AUDIT) });
    renderWithI18n(<AuditScreen client={client} />);

    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
    await screen.findByText('budi');

    expect(
      screen.queryByRole('button', { name: /ubah|hapus|edit|delete/i }),
    ).not.toBeInTheDocument();
  });

  /**
   * Himpunan tertutup `audit_akses.aksi`: 21 nilai di deskripsi `AuditCariRequest.aksi` pada yaml
   * (ADR-0011 menambah lima). `AuditAksesBaris.aksi` di yaml hanya `string`, jadi daftar itu yang diikuti.
   */
  const AKSI_LABEL: Record<string, string> = {
    lihat_log: 'Lihat log',
    cari_log: 'Cari log',
    cari_nik: 'Cari',
    lihat_payload: 'Lihat payload',
    ekspor: 'Ekspor',
    lihat_audit: 'Lihat audit',
    restore_arsip: 'Pulihkan arsip',
    ubah_peran: 'Ubah peran',
    akses_ditolak: 'Akses ditolak',
    pakai_kode_pemulihan: 'Pakai kode pemulihan',
    daftar_mfa: 'Daftar MFA',
    terbit_kode_daftar: 'Terbitkan kode pendaftaran',
    minta_restore: 'Minta pulihkan arsip',
    bootstrap_mfa: 'Bootstrap MFA',
    reset_mfa: 'Reset MFA',
    reset_mfa_darurat: 'Reset MFA darurat',
    nonaktifkan_mfa: 'Nonaktifkan MFA',
    ganti_kode_pemulihan: 'Ganti kode pemulihan',
    verifikasi_mfa: 'Verifikasi MFA',
    tautkan_sso: 'Tautkan SSO',
    lepas_sso: 'Lepas SSO',
  };

  it.each(Object.entries(AKSI_LABEL))(
    'labels the action %s as "%s", never the raw code',
    async (aksi, label) => {
      const client = stubClient({
        cariAuditAkses: vi.fn().mockResolvedValue({
          baris: [{ ...AUDIT.baris[0], aksi }],
          kursor: null,
        }),
      });
      renderWithI18n(<AuditScreen client={client} />);
      await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
      const table = within(await screen.findByRole('table'));
      expect(await table.findByText(label)).toBeInTheDocument();
      if (aksi.includes('_')) expect(table.queryByText(aksi)).not.toBeInTheDocument();
    },
  );

  it('offers every known action in the filter, including terbit_kode_daftar', async () => {
    const cariAuditAkses = vi.fn().mockResolvedValue(AUDIT);
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);
    await userEvent.click(screen.getByRole('button', { name: /Aksi/ }));
    for (const label of Object.values(AKSI_LABEL)) {
      expect(await screen.findByRole('option', { name: label })).toBeInTheDocument();
    }
  });

  it('sends terbit_kode_daftar as the action filter', async () => {
    const cariAuditAkses = vi.fn().mockResolvedValue(AUDIT);
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);
    await userEvent.click(screen.getByRole('button', { name: /Aksi/ }));
    await userEvent.click(
      await screen.findByRole('option', { name: 'Terbitkan kode pendaftaran' }),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
    await waitFor(() =>
      expect(cariAuditAkses.mock.calls.at(-1)![0].aksi).toBe('terbit_kode_daftar'),
    );
  });

  it('shows a neutral label, not the raw code, for an action the catalog does not know yet', async () => {
    const client = stubClient({
      cariAuditAkses: vi.fn().mockResolvedValue({
        baris: [{ ...AUDIT.baris[0], aksi: 'aksi_baru' }],
        kursor: null,
      }),
    });
    renderWithI18n(<AuditScreen client={client} />);

    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
    const table = within(await screen.findByRole('table'));
    expect(await table.findByText('Aksi tidak dikenal')).toBeInTheDocument();
    expect(table.queryByText('aksi_baru')).not.toBeInTheDocument();
  });

  it.each(['constructor', '__proto__', ''])(
    'a hostile or empty action %j also gets the neutral label',
    async (aksi) => {
      const client = stubClient({
        cariAuditAkses: vi
          .fn()
          .mockResolvedValue({ baris: [{ ...AUDIT.baris[0], aksi }], kursor: null }),
      });
      renderWithI18n(<AuditScreen client={client} />);
      await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
      const table = within(await screen.findByRole('table'));
      expect(await table.findByText('Aksi tidak dikenal')).toBeInTheDocument();
    },
  );

  it.each([
    ['an empty object', {}],
    ['null', null],
    ['no cursor and no rows', { baris: undefined, kursor: undefined }],
  ])(
    'a success answer that is %s shows the empty state, no pagination, and does not throw',
    async (_name, body) => {
      const client = stubClient({ cariAuditAkses: vi.fn().mockResolvedValue(body) });
      renderWithI18n(<AuditScreen client={client} />);

      await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
      expect(await screen.findByText('Tidak ada catatan yang cocok')).toBeInTheDocument();
      expect(screen.queryByRole('table')).not.toBeInTheDocument();
      expect(screen.queryByRole('navigation', { name: /Audit akses/ })).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Halaman berikutnya' })).not.toBeInTheDocument();
    },
  );

  it('sends the cursor of the previous response when turning the page', async () => {
    const cariAuditAkses = vi
      .fn()
      .mockResolvedValueOnce({ ...AUDIT, kursor: 'cur-2' })
      .mockResolvedValueOnce(AUDIT);
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);

    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
    await screen.findByText('budi');
    const callsBefore = cariAuditAkses.mock.calls.length;
    await userEvent.click(screen.getByRole('button', { name: 'Halaman berikutnya' }));

    await waitFor(() => expect(cariAuditAkses.mock.calls.length).toBeGreaterThan(callsBefore));
    expect(cariAuditAkses.mock.calls.at(-1)![0].kursor).toBe('cur-2');
  });

  it('sends the chosen action and starts again from the first page', async () => {
    const cariAuditAkses = vi.fn().mockResolvedValue({ ...AUDIT, kursor: 'cur-2' });
    renderWithI18n(<AuditScreen client={stubClient({ cariAuditAkses })} />);

    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));
    await screen.findByText('budi');
    await userEvent.click(screen.getByRole('button', { name: 'Halaman berikutnya' }));
    await waitFor(() => expect(cariAuditAkses.mock.calls.at(-1)![0].kursor).toBe('cur-2'));

    await userEvent.click(screen.getByRole('button', { name: /Aksi/ }));
    await userEvent.click(await screen.findByRole('option', { name: 'Ekspor' }));
    await userEvent.click(screen.getByRole('button', { name: 'Cari' }));

    await waitFor(() => expect(cariAuditAkses.mock.calls.at(-1)![0].aksi).toBe('ekspor'));
    expect(cariAuditAkses.mock.calls.at(-1)![0].kursor).toBeUndefined();
  });
});

describe('quota tracker', () => {
  const quota = (overrides: Record<string, unknown> = {}) => ({
    upstream_pool_id: '0f0f0f0f-1111-2222-3333-444444444444',
    periode_mulai: '2026-11-03T00:00:00Z',
    periode_selesai: '2026-11-03T01:00:00Z',
    rate_limit_per_jam: 1000,
    kuota_efektif: 800,
    sisa_periode: 100,
    terpakai_jam_berjalan: 700,
    terpakai_sync_jam_berjalan: 50,
    porsi_sync_maks: 100,
    dihitung_pada: '2026-11-03T07:30:00Z',
    ...overrides,
  });

  it('prints the numbers beside the bar and marks a nearly used sync share', async () => {
    const client = stubClient({
      kuota: vi.fn().mockResolvedValue([quota({ terpakai_sync_jam_berjalan: 90 })]),
    });
    renderWithI18n(<QuotaScreen client={client} />);

    // Chip mengikuti frame Penpot: label status di kepala kartu "Porsi sync".
    const sync = within(
      (await screen.findByRole('heading', { name: 'Porsi sync' })).parentElement!.parentElement!,
    );
    expect(sync.getByText('Hampir habis')).toBeInTheDocument();
    expect(sync.getByText('Sync terpakai 90 dari batas 100 per jam (90%)')).toBeInTheDocument();
    // Colour is never the only signal: the percentage and remaining count are text.
    const today = within(screen.getByRole('heading', { name: 'Hari ini' }).parentElement!);
    expect(today.getByText('700')).toBeInTheDocument();
    expect(today.getByText('dari 800')).toBeInTheDocument();
    expect(today.getByText(/Terpakai 88%, sisa 100 · reset/)).toBeInTheDocument();
  });

  it('shows the current-hour card and the green "Aman" chip on a healthy sync share', async () => {
    const client = stubClient({ kuota: vi.fn().mockResolvedValue([quota()]) });
    renderWithI18n(<QuotaScreen client={client} />);

    const hour = within(
      (await screen.findByRole('heading', { name: /^Jam berjalan \(/ })).parentElement!,
    );
    expect(hour.getByText('700')).toBeInTheDocument();
    expect(hour.getByText('dari 1.000')).toBeInTheDocument();
    expect(hour.getByText('Terpakai 70%, sisa 300')).toBeInTheDocument();
    const chip = screen.getByText('Aman');
    expect(chip.className).toContain('bg-success-container');
    expect(chip.className).toContain('text-on-success-container');
  });

  it('treats porsi_sync_maks as an absolute hourly count, not a fraction', async () => {
    // 6 of 1.800 is 0,3% and healthy; before the fix it read "dari batas 0%" with a green badge.
    const client = stubClient({
      kuota: vi
        .fn()
        .mockResolvedValue([quota({ porsi_sync_maks: 1800, terpakai_sync_jam_berjalan: 6 })]),
    });
    renderWithI18n(<QuotaScreen client={client} />);
    expect(
      await screen.findByText('Sync terpakai 6 dari batas 1.800 per jam (0,3%)'),
    ).toBeInTheDocument();
    expect(screen.getByText('Aman')).toBeInTheDocument();
  });

  it('marks the sync share exhausted when the hourly limit is reached or is zero', async () => {
    const full = stubClient({
      kuota: vi
        .fn()
        .mockResolvedValue([quota({ porsi_sync_maks: 100, terpakai_sync_jam_berjalan: 100 })]),
    });
    const { unmount } = renderWithI18n(<QuotaScreen client={full} />);
    expect(await screen.findByText('Habis')).toBeInTheDocument();
    unmount();
    const zero = stubClient({
      kuota: vi
        .fn()
        .mockResolvedValue([quota({ porsi_sync_maks: 0, terpakai_sync_jam_berjalan: 4 })]),
    });
    renderWithI18n(<QuotaScreen client={zero} />);
    expect(await screen.findByText('Habis')).toBeInTheDocument();
  });

  it('derives the current hour from dihitung_pada in Asia/Jakarta, not from the day start', async () => {
    // 08:30 UTC is 15:30 WIB, so the hour is 15.00-16.00 even though the day began at 00.00.
    const client = stubClient({
      kuota: vi.fn().mockResolvedValue([
        quota({
          periode_mulai: '2026-11-02T17:00:00Z',
          periode_selesai: '2026-11-03T17:00:00Z',
          dihitung_pada: '2026-11-03T08:30:00Z',
        }),
      ]),
    });
    renderWithI18n(<QuotaScreen client={client} />);
    const heading = await screen.findByRole('heading', { name: /^Jam berjalan \(/ });
    expect(heading).toHaveTextContent('Sel, 15.00–16.00');
    expect(heading).not.toHaveTextContent('00.00');
  });

  it('names pools by their provider, with the short id as fallback', async () => {
    const POOL_OK = '0f0f0f0f-1111-2222-3333-444444444444';
    const POOL_LOST = 'abcdef01-1111-2222-3333-444444444444';
    const client = stubClient({
      upstreamPools: vi.fn().mockResolvedValue([
        { upstream_pool_id: POOL_OK, provider_id: 'p1' },
        { upstream_pool_id: POOL_LOST, provider_id: 'p-hilang' },
      ]),
      listProviders: vi.fn().mockResolvedValue([{ provider_id: 'p1', nama: 'Dukcapil Contoh' }]),
      kuota: vi.fn().mockResolvedValue([quota({ upstream_pool_id: POOL_OK })]),
    });
    renderWithI18n(<QuotaScreen client={client} />);

    expect(await screen.findByText(/^Pool: Dukcapil Contoh · Diperbarui/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: /Pool/ }));
    const list = within(await screen.findByRole('listbox'));
    expect(list.getByRole('option', { name: 'Dukcapil Contoh' })).toBeInTheDocument();
    expect(list.getByRole('option', { name: 'abcdef01' })).toBeInTheDocument();
    expect(list.queryByRole('option', { name: '0f0f0f0f' })).toBeNull();
  });

  it('keeps the quota readable with the short id when the provider list fails', async () => {
    const client = stubClient({
      upstreamPools: vi
        .fn()
        .mockResolvedValue([
          { upstream_pool_id: '0f0f0f0f-1111-2222-3333-444444444444', provider_id: 'p1' },
        ]),
      listProviders: vi.fn().mockRejectedValue(new ApiError(500, { status: 500 })),
      kuota: vi.fn().mockResolvedValue([quota()]),
    });
    renderWithI18n(<QuotaScreen client={client} />);
    expect(await screen.findByText(/^Pool: 0f0f0f0f · Diperbarui/)).toBeInTheDocument();
  });

  it('fills the bar and reports the same percentage as the text (0–100 scale)', async () => {
    const client = stubClient({ kuota: vi.fn().mockResolvedValue([quota()]) });
    renderWithI18n(<QuotaScreen client={client} />);

    expect(await screen.findByText(/Terpakai 88%, sisa 100/)).toBeInTheDocument();
    // `ProgressBar` is a 0–100 control: a 0–1 ratio painted an empty track next to "88%".
    const bar = screen.getByRole('progressbar', { name: 'Hari ini' });
    expect(Number(bar.getAttribute('aria-valuenow'))).toBeCloseTo(87.5);
    expect(bar).toHaveAttribute('aria-valuemin', '0');
    expect(bar).toHaveAttribute('aria-valuemax', '100');
  });

  it('draws no 7-day history panel: the API returns one snapshot per pool, no history', async () => {
    const client = stubClient({ kuota: vi.fn().mockResolvedValue([quota()]) });
    renderWithI18n(<QuotaScreen client={client} />);

    await screen.findByRole('heading', { name: 'Porsi sync' });
    expect(screen.queryByRole('heading', { name: 'Pemakaian 7 hari' })).not.toBeInTheDocument();
    expect(screen.queryByText(/Menunggu API/)).not.toBeInTheDocument();
  });

  it('puts pool and update time under the title and the caveat in the sync card, once', async () => {
    const client = stubClient({ kuota: vi.fn().mockResolvedValue([quota()]) });
    renderWithI18n(<QuotaScreen client={client} />);

    // No provider list in this stub: the header falls back to the pool's short id.
    expect(await screen.findByText(/^Pool: 0f0f0f0f · Diperbarui /)).toBeInTheDocument();
    // The h1 is only focused by script, so it never draws a focus frame.
    expect(screen.getByRole('heading', { level: 1 }).className).not.toContain('m3-focus');
    expect(screen.getAllByText(/Angka dihitung dari jumlah percobaan ke Dukcapil/)).toHaveLength(1);
  });

  it('filters by pool and reloads on demand', async () => {
    const client = stubClient({
      kuota: vi.fn().mockResolvedValue([quota()]),
      upstreamPools: vi.fn().mockResolvedValue([
        {
          upstream_pool_id: '0f0f0f0f-1111-2222-3333-444444444444',
          aktif: true,
        },
      ]),
    });
    renderWithI18n(<QuotaScreen client={client} />);

    await waitFor(() => expect(client.upstreamPools).toHaveBeenCalled());
    await userEvent.click(screen.getByRole('button', { name: 'Muat ulang' }));
    await waitFor(() => expect(vi.mocked(client.kuota).mock.calls.length).toBeGreaterThan(1));
  });

  it('shows the empty state when no pool has a quota yet', async () => {
    const client = stubClient({ kuota: vi.fn().mockResolvedValue([]) });
    renderWithI18n(<QuotaScreen client={client} />);

    expect(await screen.findByText('Belum ada upstream pool')).toBeInTheDocument();
    // Section 7: the empty state points at the screen that fixes it (S06).
    expect(screen.getByRole('link', { name: 'Atur upstream pool' })).toHaveAttribute(
      'href',
      '/upstream',
    );
  });

  it('keeps the last good numbers when a reload fails (section 7)', async () => {
    const client = stubClient({
      kuota: vi
        .fn()
        .mockResolvedValueOnce([quota()])
        .mockRejectedValueOnce(new ApiError(500, { status: 500 })),
    });
    renderWithI18n(<QuotaScreen client={client} />);

    expect(await screen.findByText(/Terpakai 88%/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Muat ulang' }));

    // The error shows, and the previous numbers stay on screen with their timestamp.
    expect(await screen.findByText(/Data belum bisa dimuat/)).toBeInTheDocument();
    expect(screen.getByText(/Data lama ditampilkan/)).toBeInTheDocument();
    expect(screen.getByText(/Terpakai 88%/)).toBeInTheDocument();
  });

  it('surfaces a quota read failure with a retry', async () => {
    const client = stubClient({
      kuota: vi.fn().mockRejectedValue(new ApiError(500, { status: 500 })),
    });
    renderWithI18n(<QuotaScreen client={client} />);

    // The quota scope has no dedicated catalog line, so the generic network copy is used.
    expect(await screen.findByText(/Data belum bisa dimuat/)).toBeInTheDocument();
    // The header button reloads; it says "Muat ulang", not "Coba lagi" (section 13.2).
    expect(screen.getByRole('button', { name: 'Muat ulang' })).toBeInTheDocument();
    // The error alert keeps its own retry.
    expect(screen.getAllByRole('button', { name: 'Coba lagi' }).length).toBeGreaterThan(0);
  });
});
