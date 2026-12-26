import { describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {
  ApiError,
  type ApiClient,
  type UpstreamPool,
  type UpstreamPoolSecretDaftar,
} from '../src/api/client';
import { RoleProvider } from '../src/features/common/RoleContext';
import { UpstreamFormScreen } from '../src/features/pool/UpstreamFormScreen';
import { renderWithI18n } from './render';

/** Secret per akun (ADR-0014 D2): nama dan versi saja, nilai write-only, step-up MFA. */
const user = userEvent.setup({ delay: null });
const UP_ID = '00000000-0000-4000-8000-0000000000b1';
const NILAI = 'nilai-rahasia-uji-123';

const POOL = {
  upstream_pool_id: UP_ID,
  nama: 'akun-uji-1',
  provider_id: '00000000-0000-4000-8000-0000000000a1',
  aktif: true,
  ambang_berdampingan: 4,
  batas_percobaan: 3,
  jeda_min: 200,
  jeda_maks: 800,
  jendela_kuota: 'bergulir_24j',
  kuota_harian: 500,
  margin_kuota: 0.05,
  porsi_sync: 0.1,
  rate_limit_per_jam: 60,
  reset_kuota_jam: 0,
  reset_kuota_zona: 'Asia/Jakarta',
  retry_backoff_base_detik: 2,
  retry_backoff_cap_detik: 60,
  retry_min_per_jam: 10,
  retry_rasio: 0.5,
} as unknown as UpstreamPool;

const DAFTAR: UpstreamPoolSecretDaftar = {
  dirujuk_template: ['GMAPS_KEY', 'USER_ID'],
  ditimpa: [{ nama_secret: 'GMAPS_KEY', secret_versi: 3, diubah_at: '2026-11-03T07:30:00.000Z' }],
};

const mfaDiperlukan = () => new ApiError(403, { status: 403, code: 'mfa_required' });

function stub(overrides: Partial<ApiClient> = {}) {
  return {
    listProviders: vi.fn().mockResolvedValue([]),
    getUpstreamPool: vi.fn().mockResolvedValue(POOL),
    updateUpstreamPool: vi.fn(),
    getUpstreamPoolKesehatan: vi.fn().mockResolvedValue({
      keadaan: 'tertutup',
      alasan: null,
      gagal_beruntun: 0,
      sampai: null,
    }),
    listUpstreamPoolSecrets: vi.fn().mockResolvedValue(DAFTAR),
    putUpstreamPoolSecret: vi.fn().mockResolvedValue(undefined),
    deleteUpstreamPoolSecret: vi.fn().mockResolvedValue(undefined),
    verifikasiMfaSesi: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

async function openTab(client: ApiClient) {
  renderWithI18n(
    <RoleProvider current="platform_admin">
      <UpstreamFormScreen client={client} poolId={UP_ID} />
    </RoleProvider>,
  );
  await screen.findByRole('heading', { name: 'Upstream pool · akun-uji-1' });
  await user.click(screen.getByRole('tab', { name: 'Secret akun' }));
  return within(await screen.findByRole('table'));
}

describe('tab Secret akun', () => {
  it('lists template names and overrides with versions, never a value', async () => {
    const table = await openTab(stub());
    const gmaps = within(table.getByRole('row', { name: /GMAPS_KEY/ }));
    expect(gmaps.getByText('Override akun')).toBeVisible();
    expect(gmaps.getByText(/^Versi 3, diubah /)).toBeVisible();
    expect(gmaps.getByRole('button', { name: 'Hapus override secret GMAPS_KEY' })).toBeVisible();
    const userId = within(table.getByRole('row', { name: /USER_ID/ }));
    expect(userId.getByText('Nilai global')).toBeVisible();
    // Only an overridden name can be removed; every name can be replaced.
    expect(userId.queryByRole('button', { name: /Hapus override/ })).toBeNull();
    expect(userId.getByRole('button', { name: 'Ganti nilai secret USER_ID' })).toBeVisible();
    expect(screen.getAllByText('Tersamar').length).toBeGreaterThan(0);
  });

  it('writes a value masked, never echoes it, and does not save the pool', async () => {
    const client = stub();
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Ganti secret USER_ID untuk akun ini',
    });
    const field = within(dialog).getByLabelText('Nilai baru');
    expect(field).toHaveAttribute('type', 'password');
    await user.click(field);
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));
    await waitFor(() =>
      expect(client.putUpstreamPoolSecret).toHaveBeenCalledWith(UP_ID, 'USER_ID', NILAI),
    );
    expect(await screen.findByText('Override USER_ID tersimpan untuk akun ini.')).toBeVisible();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(document.body.textContent).not.toContain(NILAI);
    expect(client.updateUpstreamPool).not.toHaveBeenCalled();
    // The list is read again, and the health label is read fresh when the first tab comes back,
    // because the server resets the account state on every override change.
    expect(client.listUpstreamPoolSecrets).toHaveBeenCalledTimes(2);
    await user.click(screen.getByRole('tab', { name: 'Kuota dan laju' }));
    await waitFor(() => expect(client.getUpstreamPoolKesehatan).toHaveBeenCalledTimes(2));
  });

  it('refuses an empty value without calling the API', async () => {
    const client = stub();
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));
    expect(await within(dialog).findByText('Nilai wajib diisi.')).toBeVisible();
    expect(client.putUpstreamPoolSecret).not.toHaveBeenCalled();
  });

  it('asks for a fresh MFA code on 403 mfa_required, then repeats the write once', async () => {
    const put = vi.fn().mockRejectedValueOnce(mfaDiperlukan()).mockResolvedValue(undefined);
    const verifikasiMfaSesi = vi.fn().mockResolvedValue(undefined);
    const client = stub({ putUpstreamPoolSecret: put, verifikasiMfaSesi });
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog', { name: /Ganti secret/ });
    await user.click(within(dialog).getByLabelText('Nilai baru'));
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));
    const step = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.type(within(step).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(step).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(2));
    expect(verifikasiMfaSesi).toHaveBeenCalledWith({ kode: '123456' });
    expect(client.updateUpstreamPool).not.toHaveBeenCalled();
    expect(await screen.findByText('Override USER_ID tersimpan untuk akun ini.')).toBeVisible();
  });

  it('shows a 422 tidak_ada as a gone global secret', async () => {
    const put = vi.fn().mockRejectedValue(
      new ApiError(422, {
        status: 422,
        code: 'validation_error',
        errors: [{ loc: ['nama'], type: 'does_not_exist', msg: 'nama: does_not_exist' }],
      }),
    );
    const table = await openTab(stub({ putUpstreamPoolSecret: put }));
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nilai baru'));
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));
    expect(
      await within(dialog).findByText(
        'Secret global dengan nama ini sudah tidak ada. Muat ulang daftar.',
      ),
    ).toBeVisible();
  });

  it('removes an override after confirmation', async () => {
    const client = stub();
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Hapus override secret GMAPS_KEY' }));
    const dialog = await screen.findByRole('dialog', { name: 'Hapus override GMAPS_KEY?' });
    await user.click(within(dialog).getByRole('button', { name: 'Hapus override' }));
    await waitFor(() =>
      expect(client.deleteUpstreamPoolSecret).toHaveBeenCalledWith(UP_ID, 'GMAPS_KEY'),
    );
    expect(
      await screen.findByText('Override GMAPS_KEY dihapus. Akun memakai nilai global.'),
    ).toBeVisible();
  });

  it('has no secret tab on a new account', async () => {
    renderWithI18n(
      <RoleProvider current="platform_admin">
        <UpstreamFormScreen client={stub()} />
      </RoleProvider>,
    );
    await screen.findByRole('heading', { name: 'Tambah upstream pool' });
    expect(screen.queryByRole('tab', { name: 'Secret akun' })).toBeNull();
  });

  it('pressing Enter in "Nilai baru" writes the override and never saves the pool', async () => {
    const client = stub();
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nilai baru'));
    await user.paste(NILAI);
    await user.keyboard('{Enter}');
    await waitFor(() =>
      expect(client.putUpstreamPoolSecret).toHaveBeenCalledWith(UP_ID, 'USER_ID', NILAI),
    );
    expect(client.updateUpstreamPool).not.toHaveBeenCalled();
  });

  it('keeps the table mounted while the list reloads after a write', async () => {
    let lepas: (v: UpstreamPoolSecretDaftar) => void = () => undefined;
    const list = vi
      .fn()
      .mockResolvedValueOnce(DAFTAR)
      .mockReturnValueOnce(
        new Promise<UpstreamPoolSecretDaftar>((resolve) => {
          lepas = resolve;
        }),
      );
    const client = stub({ listUpstreamPoolSecrets: list });
    const table = await openTab(client);
    await user.click(table.getByRole('button', { name: 'Ganti nilai secret USER_ID' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByLabelText('Nilai baru'));
    await user.paste(NILAI);
    await user.click(within(dialog).getByRole('button', { name: 'Simpan' }));
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    // The reload is still pending: the table is there and no loading state replaced it.
    expect(screen.getByRole('table')).toBeVisible();
    expect(screen.queryByRole('status')).toBeNull();
    lepas(DAFTAR);
    await waitFor(() => expect(screen.getByRole('table')).toBeVisible());
  });
});
