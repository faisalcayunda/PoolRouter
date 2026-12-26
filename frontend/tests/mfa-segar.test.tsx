import { useEffect, useState } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError, type ApiClient } from '../src/api/client';
import { createApiClient } from '../src/api/client';
import { OPERASI_MFA_SEGAR, useMfaSegar } from '../src/features/auth/useMfaSegar';
import { SecretScreen } from '../src/features/secret/SecretScreen';
import { RoleProvider } from '../src/features/common/RoleContext';
import { renderWithI18n } from './render';

const user = userEvent.setup({ delay: null });
const PERLU = () => new ApiError(403, { status: 403, code: 'mfa_required' });

/** Harness: calls one operation of the wrapped client from a button and prints the outcome. */
function Harness({ client, operasi }: { client: ApiClient; operasi: string }) {
  const { client: dibungkus, dialogMfa } = useMfaSegar(client);
  const [hasil, setHasil] = useState('belum');
  return (
    <div>
      <button
        type="button"
        onClick={() => {
          void (dibungkus as unknown as Record<string, () => Promise<unknown>>)[operasi]!()
            .then((v) => setHasil(`ok:${String(v)}`))
            .catch((e: unknown) => setHasil(`galat:${e instanceof ApiError ? e.code : 'lain'}`));
        }}
      >
        jalankan
      </button>
      <output>{hasil}</output>
      {dialogMfa}
    </div>
  );
}

function stubKlien(
  operasi: string,
  op: ReturnType<typeof vi.fn>,
  verif = vi.fn().mockResolvedValue(undefined),
) {
  return { [operasi]: op, verifikasiMfaSesi: verif } as unknown as ApiClient;
}

async function isiKode(kode: string) {
  const dialog = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
  await user.type(within(dialog).getByRole('textbox', { name: 'Kode authenticator' }), kode);
  await user.click(within(dialog).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));
  return dialog;
}

afterEach(() => vi.restoreAllMocks());

describe('useMfaSegar', () => {
  it.each(OPERASI_MFA_SEGAR.filter((o) => o !== 'aktifkanCredential'))(
    '%s: catches mfa_diperlukan, verifies once, then repeats the request once',
    async (operasi) => {
      const op = vi.fn().mockRejectedValueOnce(PERLU()).mockResolvedValue('selesai');
      const verif = vi.fn().mockResolvedValue(undefined);
      renderWithI18n(<Harness client={stubKlien(operasi, op, verif)} operasi={operasi} />);
      await user.click(screen.getByRole('button', { name: 'jalankan' }));
      await isiKode('123456');
      expect(verif).toHaveBeenCalledWith({ kode: '123456' });
      await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('ok:selesai'));
      expect(op).toHaveBeenCalledTimes(2);
      expect(screen.queryByRole('dialog')).toBeNull();
    },
  );

  it('a recovery code goes under kode_pemulihan', async () => {
    const op = vi.fn().mockRejectedValueOnce(PERLU()).mockResolvedValue('x');
    const verif = vi.fn().mockResolvedValue(undefined);
    renderWithI18n(<Harness client={stubKlien('putSecret', op, verif)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Pakai kode pemulihan' }));
    await user.type(within(dialog).getByRole('textbox', { name: 'Kode pemulihan' }), 'contoh-pm00');
    await user.click(within(dialog).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));
    expect(verif).toHaveBeenCalledWith({ kode_pemulihan: 'CONTOHPM00' });
  });

  it('never retries more than once: a second mfa_diperlukan reaches the caller', async () => {
    const op = vi.fn().mockRejectedValue(PERLU());
    renderWithI18n(<Harness client={stubKlien('putSecret', op)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    await isiKode('123456');
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('galat:mfa_required'));
    expect(op).toHaveBeenCalledTimes(2);
    // No second dialog is opened for the failed repeat.
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it.each([
    ['401', new ApiError(401, { status: 401, code: 'unauthenticated' })],
    ['other 403', new ApiError(403, { status: 403, code: 'forbidden' })],
    ['422', new ApiError(422, { status: 422, code: 'validation_error' })],
    ['503', new ApiError(503, { status: 503, code: 'service_unavailable' })],
    ['network failure', new TypeError('failed to fetch')],
  ])('%s: no dialog and no retry', async (_nama, galat) => {
    const op = vi.fn().mockRejectedValue(galat);
    const verif = vi.fn();
    renderWithI18n(<Harness client={stubKlien('putSecret', op, verif)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/^galat:/));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(op).toHaveBeenCalledTimes(1);
    expect(verif).not.toHaveBeenCalled();
  });

  it('does not touch operations outside the list', async () => {
    const op = vi.fn().mockRejectedValue(PERLU());
    renderWithI18n(<Harness client={stubKlien('listSecrets', op)} operasi="listSecrets" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('galat:mfa_required'));
    expect(op).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('cancelling the dialog surfaces the original 403 and does not repeat the request', async () => {
    const op = vi.fn().mockRejectedValue(PERLU());
    renderWithI18n(<Harness client={stubKlien('putSecret', op)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    await user.click(await screen.findByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('galat:mfa_required'));
    expect(op).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('a wrong code keeps the dialog open with an error and does not repeat the request', async () => {
    const op = vi.fn().mockRejectedValue(PERLU());
    const verif = vi
      .fn()
      .mockRejectedValue(new ApiError(403, { status: 403, code: 'reauthentication_failed' }));
    renderWithI18n(<Harness client={stubKlien('putSecret', op, verif)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    const dialog = await isiKode('000000');
    expect(await within(dialog).findByRole('alert')).toHaveTextContent(
      'Kode salah atau sudah dipakai',
    );
    expect(op).toHaveBeenCalledTimes(1);
  });

  it('two simultaneous 403s share one dialog and each repeats once', async () => {
    function Dua({ client }: { client: ApiClient }) {
      const { client: c, dialogMfa } = useMfaSegar(client);
      return (
        <div>
          <button
            type="button"
            onClick={() => void Promise.all([c.putSecret('A', 'x'), c.deleteSecret('B')])}
          >
            dua
          </button>
          {dialogMfa}
        </div>
      );
    }
    const putSecret = vi.fn().mockRejectedValueOnce(PERLU()).mockResolvedValue(undefined);
    const deleteSecret = vi.fn().mockRejectedValueOnce(PERLU()).mockResolvedValue(undefined);
    const verif = vi.fn().mockResolvedValue(undefined);
    renderWithI18n(
      <Dua
        client={{ putSecret, deleteSecret, verifikasiMfaSesi: verif } as unknown as ApiClient}
      />,
    );
    await user.click(screen.getByRole('button', { name: 'dua' }));
    await waitFor(() => expect(screen.getAllByRole('dialog')).toHaveLength(1));
    await isiKode('123456');
    await waitFor(() => expect(putSecret).toHaveBeenCalledTimes(2));
    expect(deleteSecret).toHaveBeenCalledTimes(2);
    expect(verif).toHaveBeenCalledTimes(1);
  });
});

describe('useMfaSegar wired into a screen', () => {
  it('SecretScreen: a 403 mfa_diperlukan on save opens the step-up dialog, then saves once', async () => {
    const putSecret = vi.fn().mockRejectedValueOnce(PERLU()).mockResolvedValue(undefined);
    const verif = vi.fn().mockResolvedValue(undefined);
    const client = {
      listSecrets: vi.fn().mockResolvedValue([]),
      listProviders: vi.fn().mockResolvedValue([]),
      putSecret,
      verifikasiMfaSesi: verif,
    } as unknown as ApiClient;
    renderWithI18n(
      <RoleProvider current="platform_admin">
        <SecretScreen client={client} />
      </RoleProvider>,
    );
    await user.click(await screen.findByRole('button', { name: /Tambah secret/ }));
    const form = await screen.findByRole('dialog');
    await user.type(within(form).getByLabelText(/Nama/), 'kunci_contoh');
    await user.type(within(form).getByLabelText(/Nilai/), 'nilai-contoh-palsu');
    await user.click(within(form).getByRole('button', { name: 'Simpan secret' }));
    const stepUp = await screen.findByRole('dialog', { name: 'Verifikasi ulang dengan kode MFA' });
    await user.type(within(stepUp).getByRole('textbox', { name: 'Kode authenticator' }), '123456');
    await user.click(within(stepUp).getByRole('button', { name: 'Verifikasi dan lanjutkan' }));
    await waitFor(() => expect(putSecret).toHaveBeenCalledTimes(2));
    expect(verif).toHaveBeenCalledTimes(1);
  });
});

describe('useMfaSegar: nama operasi dan pembungkusan ganda', () => {
  it.each(OPERASI_MFA_SEGAR.filter((o) => o !== 'aktifkanCredential'))(
    '%s exists as a function on the real client (a rename would fail here)',
    (operasi) => {
      const asli = createApiClient({ origin: 'http://localhost' }) as unknown as Record<
        string,
        unknown
      >;
      expect(typeof asli[operasi]).toBe('function');
    },
  );

  /** A screen that wraps the client and hands the wrapped one to a child that wraps it again (NikSearch -> PayloadDialog). */
  function Bersarang({ client }: { client: ApiClient }) {
    const luar = useMfaSegar(client);
    return (
      <div>
        {luar.dialogMfa}
        <Anak client={luar.client} />
      </div>
    );
  }
  function Anak({ client }: { client: ApiClient }) {
    const dalam = useMfaSegar(client);
    const [hasil, setHasil] = useState('belum');
    return (
      <div>
        <button
          type="button"
          onClick={() => {
            void dalam.client
              .bukaPayload({} as never)
              .then(() => setHasil('ok'))
              .catch((e: unknown) => setHasil(`galat:${e instanceof ApiError ? e.code : 'lain'}`));
          }}
        >
          buka
        </button>
        <output>{hasil}</output>
        {dalam.dialogMfa}
      </div>
    );
  }

  /** Counts every distinct dialog element that ever appeared, not only those on screen at the end. */
  function hitungDialog(): { jumlah: () => number; stop: () => void } {
    const lihat = new Set<Element>();
    const catat = () => document.querySelectorAll('[role="dialog"]').forEach((el) => lihat.add(el));
    const mo = new MutationObserver(catat);
    mo.observe(document.body, { childList: true, subtree: true });
    return { jumlah: () => lihat.size, stop: () => mo.disconnect() };
  }

  it('cancel on a nested wrapped client opens exactly one dialog, sends once and surfaces the 403', async () => {
    const bukaPayload = vi.fn().mockRejectedValue(PERLU());
    const verif = vi.fn();
    renderWithI18n(
      <Bersarang client={{ bukaPayload, verifikasiMfaSesi: verif } as unknown as ApiClient} />,
    );
    const dialog = hitungDialog();
    await user.click(screen.getByRole('button', { name: 'buka' }));
    await user.click(await screen.findByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('galat:mfa_required'));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    dialog.stop();
    expect(dialog.jumlah()).toBe(1);
    expect(bukaPayload).toHaveBeenCalledTimes(1);
    expect(verif).not.toHaveBeenCalled();
  });

  it('verify then a second 403 on a nested client retries once, opens one dialog and surfaces the error', async () => {
    const bukaPayload = vi.fn().mockRejectedValue(PERLU());
    const verif = vi.fn().mockResolvedValue(undefined);
    renderWithI18n(
      <Bersarang client={{ bukaPayload, verifikasiMfaSesi: verif } as unknown as ApiClient} />,
    );
    const dialog = hitungDialog();
    await user.click(screen.getByRole('button', { name: 'buka' }));
    await isiKode('123456');
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('galat:mfa_required'));
    dialog.stop();
    expect(dialog.jumlah()).toBe(1);
    expect(bukaPayload).toHaveBeenCalledTimes(2);
    expect(verif).toHaveBeenCalledTimes(1);
  });

  it('wrapping an already wrapped client returns it unchanged', () => {
    const lihat = vi.fn();
    function Dua({ client }: { client: ApiClient }) {
      const luar = useMfaSegar(client).client;
      const dalam = useMfaSegar(luar).client;
      useEffect(() => lihat(luar, dalam, client), [luar, dalam, client]);
      return null;
    }
    renderWithI18n(<Dua client={{ bukaPayload: vi.fn() } as unknown as ApiClient} />);
    const [luar, dalam, asli] = lihat.mock.calls[0] as [ApiClient, ApiClient, ApiClient];
    expect(dalam).toBe(luar);
    expect(luar).not.toBe(asli);
  });

  it('a 409 on the step-up verification says to reload, since nothing refreshes there', async () => {
    const op = vi.fn().mockRejectedValue(PERLU());
    const verif = vi
      .fn()
      .mockRejectedValue(new ApiError(409, { status: 409, code: 'mfa_state_conflict' }));
    renderWithI18n(<Harness client={stubKlien('putSecret', op, verif)} operasi="putSecret" />);
    await user.click(screen.getByRole('button', { name: 'jalankan' }));
    const dialog = await isiKode('123456');
    const alert = await within(dialog).findByRole('alert');
    expect(alert).toHaveTextContent(/Muat ulang halaman/);
    expect(alert).not.toHaveTextContent(/sudah diperbarui/);
  });
});
