import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Suspense, type ReactNode } from 'react';
import { api, ApiError, type AllowlistEntry, type ApiClient } from '../src/api/client';
import { ScreenForPath } from '../src/app/routes';
import { AllowlistScreen } from '../src/features/allowlist/AllowlistScreen';
import { RoleProvider, type AdminRole } from '../src/features/common/RoleContext';
import type { i18n } from 'i18next';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { renderWithI18n } from './render';
import { galatItem } from './galat-helper';

/** Webhook domain allowlist (PA only). Synthetic domains only. */
const user = userEvent.setup({ delay: null });

const ROWS: AllowlistEntry[] = [
  { domain: 'mpm.example.go.id', aktif: true },
  { domain: 'lama.example.go.id', aktif: false },
];

function stubClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    listWebhookAllowlist: vi.fn().mockResolvedValue(ROWS),
    putWebhookAllowlistEntry: vi.fn().mockResolvedValue({ domain: 'x', aktif: true }),
    deleteWebhookAllowlistEntry: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ApiClient;
}

let en: i18n;

beforeAll(async () => {
  en = createI18n({ throwOnMissingKey: true });
  await loadLanguage(en, 'en');
});

function asRole(role: AdminRole | null, ui: ReactNode, lng: 'id' | 'en' = 'id') {
  return renderWithI18n(<RoleProvider current={role}>{ui}</RoleProvider>, {
    ...(lng === 'en' ? { instance: en } : {}),
  });
}

async function typeDomain(text: string) {
  const field = screen.getByLabelText('Domain');
  await user.clear(field);
  if (text) {
    await user.click(field);
    await user.paste(text);
  }
}

describe('role gate', () => {
  it.each(['operator', 'auditor', 'client_owner'] as const)(
    'shows 403 to %s and makes no API call',
    (role) => {
      const client = stubClient();
      asRole(role, <AllowlistScreen client={client} />);
      expect(
        screen.getByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
      ).toBeInTheDocument();
      expect(client.listWebhookAllowlist).not.toHaveBeenCalled();
      expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
      expect(client.deleteWebhookAllowlistEntry).not.toHaveBeenCalled();
    },
  );

  it('sends the request while the role is unknown (null) and lets the API be the guard', async () => {
    // `peranShell` yields null when the session carries no recognised admin role. The screen then
    // behaves like the other admin screens (handoff spec section 18.1): no client-side verdict, and
    // the server answers 403 for a caller that may not read the list.
    const client = stubClient();
    asRole(null, <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    expect(client.listWebhookAllowlist).toHaveBeenCalledTimes(1);
  });

  it('loads the list for platform_admin', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    expect(client.listWebhookAllowlist).toHaveBeenCalledTimes(1);
  });
});

describe('list states', () => {
  it('shows loading first', () => {
    const client = stubClient({ listWebhookAllowlist: vi.fn(() => new Promise<never>(() => {})) });
    asRole('platform_admin', <AllowlistScreen client={client} />);
    expect(screen.getByText('Memuat…')).toBeInTheDocument();
  });

  it('lists domain and status from the API, nothing else', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />);
    const table = within(await screen.findByRole('table'));
    expect(table.getAllByRole('columnheader').map((th) => th.textContent)).toEqual([
      'Domain',
      'Status',
      'Aksi',
    ]);
    const rows = table.getAllByRole('row').slice(1);
    expect(within(rows[0]!).getByText('mpm.example.go.id')).toBeInTheDocument();
    expect(within(rows[0]!).getByText('Aktif')).toBeInTheDocument();
    expect(within(rows[1]!).getByText('lama.example.go.id')).toBeInTheDocument();
    expect(within(rows[1]!).getByText('Nonaktif')).toBeInTheDocument();
  });

  it('says that only exact host names match', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />);
    expect(await screen.findByText(/subdomain tidak ikut/)).toBeInTheDocument();
  });

  it('shows the empty state and still offers the add form', async () => {
    asRole(
      'platform_admin',
      <AllowlistScreen
        client={stubClient({ listWebhookAllowlist: vi.fn().mockResolvedValue([]) })}
      />,
    );
    expect(await screen.findByRole('heading', { name: 'Belum ada domain' })).toBeVisible();
    expect(screen.getByLabelText('Domain')).toBeInTheDocument();
    expect(screen.queryByRole('table')).toBeNull();
  });

  it('shows the error state with a retry that reloads', async () => {
    const listWebhookAllowlist = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(500, { code: 'galat_server' }))
      .mockResolvedValueOnce(ROWS);
    asRole('platform_admin', <AllowlistScreen client={stubClient({ listWebhookAllowlist })} />);
    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByRole('table')).toBeInTheDocument();
    expect(listWebhookAllowlist).toHaveBeenCalledTimes(2);
  });
});

describe('add domain', () => {
  it('trims and lowercases, saves active, then reloads', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    await typeDomain('  Baru.Example.GO.id ');
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    await waitFor(() =>
      expect(client.putWebhookAllowlistEntry).toHaveBeenCalledWith('baru.example.go.id', {
        aktif: true,
      }),
    );
    expect(await screen.findByText('Domain baru.example.go.id ditambahkan.')).toBeInTheDocument();
    await waitFor(() => expect(client.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    expect(screen.getByLabelText('Domain')).toHaveValue('');
  });

  it.each([
    ['empty', ''],
    ['an IPv4 address', '203.0.113.10'],
    ['a URL', 'https://mpm.example.go.id'],
    ['a path', 'mpm.example.go.id/hook'],
    ['a port', 'mpm.example.go.id:8443'],
    ['a space inside', 'mpm example.go.id'],
    ['an underscore', 'mpm_x.example.go.id'],
    ['over 253 characters', `${'a'.repeat(251)}.id`],
    ['a single dot', '.'],
    ['two dots, which a URL path would normalise away', '..'],
    ['a leading dot', '.example.go.id'],
    ['a trailing dot', 'example.go.id.'],
    ['an empty label', 'example..go.id'],
  ])('refuses %s locally without calling the API', async (_label, text) => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    await typeDomain(text);
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    expect(await screen.findByText(/Tulis nama domain saja/)).toBeInTheDocument();
    expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
  });

  it.each([
    ['exactly 253 characters, the server limit', `${'a'.repeat(250)}.id`],
    // The server parses with Ipv4Addr, which rejects leading zeros, so both sides treat this as a
    // plain host name and accept it. Pinned so a change on either side is noticed.
    ['a dotted number with a leading zero (not an IPv4 address to the server)', '01.2.3.4'],
  ])('accepts %s', async (_label, text) => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    await typeDomain(text);
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    await waitFor(() =>
      expect(client.putWebhookAllowlistEntry).toHaveBeenCalledWith(text, { aktif: true }),
    );
  });

  it.each([
    [
      'the list failed to load',
      () => vi.fn().mockRejectedValue(new ApiError(500, { code: 'galat_server' })),
      async () => screen.findByRole('button', { name: 'Coba lagi' }),
    ],
    [
      'the list is still loading',
      () => vi.fn(() => new Promise<never>(() => {})),
      async () => screen.findByText('Memuat…'),
    ],
  ])('disables the add form while %s, and makes no PUT', async (_label, makeList, ready) => {
    const client = stubClient({ listWebhookAllowlist: makeList() });
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await ready();
    expect(screen.getByLabelText('Domain')).toBeDisabled();
    const tambah = screen.getByRole('button', { name: 'Tambah domain' });
    expect(tambah).toBeDisabled();
    await user.click(tambah);
    expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
  });

  it('enables the add form once the list has loaded', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />);
    await screen.findByRole('table');
    expect(screen.getByLabelText('Domain')).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Tambah domain' })).toBeEnabled();
  });

  it('disables the add form again during the reload that follows an add', async () => {
    let selesai: (rows: AllowlistEntry[]) => void = () => {};
    const listWebhookAllowlist = vi
      .fn()
      .mockResolvedValueOnce(ROWS)
      .mockImplementationOnce(() => new Promise<AllowlistEntry[]>((r) => (selesai = r)));
    asRole('platform_admin', <AllowlistScreen client={stubClient({ listWebhookAllowlist })} />);
    await screen.findByRole('table');
    await typeDomain('baru.example.go.id');
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    await waitFor(() => expect(screen.getByLabelText('Domain')).toBeDisabled());
    selesai(ROWS);
    await waitFor(() => expect(screen.getByLabelText('Domain')).toBeEnabled());
  });

  it('refuses a domain that is already listed, so a loaded list never lets an add silently reactivate it', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await screen.findByRole('table');
    await typeDomain('LAMA.example.go.id');
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    expect(await screen.findByText(/sudah ada di daftar/)).toBeInTheDocument();
    expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
  });

  it.each([
    ['bare name (what admin/allowlist.rs sends)', 'domain'],
    ['JSON pointer', '/domain'],
  ])(
    'shows a server 422 on the domain field, field as %s, keeping the input',
    async (_label, field) => {
      const putWebhookAllowlistEntry = vi.fn().mockRejectedValue(
        new ApiError(422, {
          code: 'validation_error',
          errors: [galatItem(field, 'format')],
        }),
      );
      asRole(
        'platform_admin',
        <AllowlistScreen client={stubClient({ putWebhookAllowlistEntry })} />,
      );
      await screen.findByRole('table');
      await typeDomain('baru.example.go.id');
      await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
      const input = screen.getByLabelText('Domain');
      expect(await screen.findByText(/Tulis nama domain saja/)).toBeInTheDocument();
      expect(input).toBeInvalid();
      expect(input).toHaveValue('baru.example.go.id');
    },
  );

  it('shows any other failure as an alert, not on the field', async () => {
    const putWebhookAllowlistEntry = vi
      .fn()
      .mockRejectedValue(new ApiError(500, { code: 'galat_server' }));
    asRole('platform_admin', <AllowlistScreen client={stubClient({ putWebhookAllowlistEntry })} />);
    await screen.findByRole('table');
    await typeDomain('baru.example.go.id');
    await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
    expect(await screen.findByRole('alert')).toBeInTheDocument();
    expect(screen.getByLabelText('Domain')).not.toBeInvalid();
  });
});

describe('activate, deactivate and delete', () => {
  it('activates an inactive domain at once, with no dialog', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await user.click(
      await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
    );
    await waitFor(() =>
      expect(client.putWebhookAllowlistEntry).toHaveBeenCalledWith('lama.example.go.id', {
        aktif: true,
      }),
    );
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(await screen.findByText('Domain lama.example.go.id diaktifkan.')).toBeInTheDocument();
  });

  it('asks before deactivating and states the final, non-retried failure', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await user.click(
      await screen.findByRole('button', { name: 'Nonaktifkan domain mpm.example.go.id' }),
    );
    const dialog = await screen.findByRole('dialog', {
      name: 'Nonaktifkan domain mpm.example.go.id?',
    });
    expect(within(dialog).getByText(/domain_tidak_diizinkan/)).toBeInTheDocument();
    expect(within(dialog).getByText(/final dan tidak dikirim ulang/)).toBeInTheDocument();
    // No reason field: the contract carries none (the server writes the audit text itself).
    expect(within(dialog).queryByRole('textbox')).toBeNull();
    expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan domain' }));
    await waitFor(() =>
      expect(client.putWebhookAllowlistEntry).toHaveBeenCalledWith('mpm.example.go.id', {
        aktif: false,
      }),
    );
    expect(await screen.findByText('Domain mpm.example.go.id dinonaktifkan.')).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('cancelling the deactivate dialog makes no call', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await user.click(
      await screen.findByRole('button', { name: 'Nonaktifkan domain mpm.example.go.id' }),
    );
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(client.putWebhookAllowlistEntry).not.toHaveBeenCalled();
  });

  it('asks before deleting, states the consequence, then deletes and reloads', async () => {
    const client = stubClient();
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await user.click(await screen.findByRole('button', { name: 'Hapus domain mpm.example.go.id' }));
    const dialog = await screen.findByRole('dialog', { name: 'Hapus domain mpm.example.go.id?' });
    expect(within(dialog).getByText(/domain_tidak_diizinkan/)).toBeInTheDocument();
    expect(within(dialog).getByText(/final dan tidak dikirim ulang/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: 'Hapus domain' }));
    await waitFor(() =>
      expect(client.deleteWebhookAllowlistEntry).toHaveBeenCalledWith('mpm.example.go.id'),
    );
    expect(await screen.findByText('Domain mpm.example.go.id dihapus.')).toBeInTheDocument();
    await waitFor(() => expect(client.listWebhookAllowlist).toHaveBeenCalledTimes(2));
  });

  it.each([
    [
      'deactivate',
      'Nonaktifkan domain mpm.example.go.id',
      'Nonaktifkan domain',
      'putWebhookAllowlistEntry',
    ],
    ['delete', 'Hapus domain mpm.example.go.id', 'Hapus domain', 'deleteWebhookAllowlistEntry'],
  ] as const)(
    'keeps the %s dialog open and shows the failure',
    async (_l, rowButton, confirm, method) => {
      const client = stubClient({
        [method]: vi.fn().mockRejectedValue(new ApiError(500, { code: 'galat_server' })),
      });
      asRole('platform_admin', <AllowlistScreen client={client} />);
      await user.click(await screen.findByRole('button', { name: rowButton }));
      const dialog = await screen.findByRole('dialog');
      await user.click(within(dialog).getByRole('button', { name: confirm }));
      expect(await within(dialog).findByRole('alert')).toBeInTheDocument();
      expect(screen.getByRole('dialog')).toBeInTheDocument();
    },
  );

  it('shows an activation failure as an alert above the table', async () => {
    const putWebhookAllowlistEntry = vi
      .fn()
      .mockRejectedValue(new ApiError(500, { code: 'galat_server' }));
    asRole('platform_admin', <AllowlistScreen client={stubClient({ putWebhookAllowlistEntry })} />);
    await user.click(
      await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
    );
    expect(await screen.findByRole('alert')).toBeInTheDocument();
  });
});

describe('format message', () => {
  it.each([
    ['id', /tanpa bagian kosong di antara titik, dan tanpa titik di awal atau akhir/],
    ['en', /no empty part between dots, and no leading or trailing dot/],
  ] as const)('says why an empty label or edge dot is refused (%s)', async (lng, pattern) => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />, lng);
    await screen.findByRole('table');
    await user.type(screen.getByLabelText('Domain'), 'a..b');
    await user.click(
      screen.getByRole('button', { name: lng === 'id' ? 'Tambah domain' : 'Add domain' }),
    );
    expect(await screen.findByText(pattern)).toBeInTheDocument();
  });
});

describe('dialog copy', () => {
  it('words the delete consequence for an inactive domain as what is already true', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />);
    await user.click(
      await screen.findByRole('button', { name: 'Hapus domain lama.example.go.id' }),
    );
    const dialog = await screen.findByRole('dialog', { name: 'Hapus domain lama.example.go.id?' });
    expect(within(dialog).getByText(/sudah nonaktif/)).toBeInTheDocument();
    expect(
      within(dialog).getByText(/sudah gagal dengan kelas domain_tidak_diizinkan/),
    ).toBeVisible();
    // The active-domain sentence ("will fail") would be wrong here: deliveries already fail.
    expect(within(dialog).queryByText(/akan gagal dengan kelas/)).toBeNull();
  });

  it('keeps the active-domain consequence for deleting an active domain', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />);
    await user.click(await screen.findByRole('button', { name: 'Hapus domain mpm.example.go.id' }));
    const dialog = await screen.findByRole('dialog');
    expect(
      within(dialog).getByText(/akan gagal dengan kelas domain_tidak_diizinkan/),
    ).toBeVisible();
  });

  it('words the inactive delete consequence in English too', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />, 'en');
    await user.click(
      await screen.findByRole('button', { name: 'Delete domain lama.example.go.id' }),
    );
    const dialog = await screen.findByRole('dialog');
    expect(within(dialog).getByText(/already inactive/)).toBeVisible();
    expect(within(dialog).queryByText(/will fail with class/)).toBeNull();
  });

  it.each([
    ['id', 'Nonaktifkan domain mpm.example.go.id'],
    ['en', 'Deactivate domain mpm.example.go.id'],
  ] as const)(
    'the deactivate dialog (%s) promises nothing about turning webhooks off',
    async (lng, rowButton) => {
      asRole('platform_admin', <AllowlistScreen client={stubClient()} />, lng);
      await user.click(await screen.findByRole('button', { name: rowButton }));
      const dialog = await screen.findByRole('dialog');
      // Only the save-with-webhook-enabled refusal is stated; turning a webhook off is not mentioned.
      expect(dialog.textContent).toMatch(
        lng === 'id' ? /dengan webhook aktif ditolak/ : /with the webhook enabled is rejected/,
      );
      expect(dialog.textContent).not.toMatch(/dimatikan|dinonaktifkan|turn(ed)? off|disabled/i);
    },
  );
});

describe('focus and reloads', () => {
  function deferredList() {
    let selesai: (rows: AllowlistEntry[]) => void = () => {};
    const listWebhookAllowlist = vi
      .fn()
      .mockResolvedValueOnce(ROWS)
      .mockImplementationOnce(() => new Promise<AllowlistEntry[]>((r) => (selesai = r)));
    return { listWebhookAllowlist, resolve: (rows: AllowlistEntry[]) => selesai(rows) };
  }

  it('keeps the table, without the loading line, during the reload after a row action', async () => {
    const list = deferredList();
    asRole(
      'platform_admin',
      <AllowlistScreen client={stubClient({ listWebhookAllowlist: list.listWebhookAllowlist })} />,
    );
    await user.click(
      await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
    );
    await waitFor(() => expect(list.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    expect(screen.getByRole('table')).toBeInTheDocument();
    expect(screen.queryByText('Memuat…')).toBeNull();
    list.resolve([ROWS[0]!, { domain: 'lama.example.go.id', aktif: true }]);
    await waitFor(() =>
      expect(
        screen.getByRole('button', { name: 'Nonaktifkan domain lama.example.go.id' }),
      ).toBeEnabled(),
    );
  });

  it('shows the loading line again when a retry follows a failed load', async () => {
    let selesai: (rows: AllowlistEntry[]) => void = () => {};
    const listWebhookAllowlist = vi
      .fn()
      .mockResolvedValueOnce(ROWS)
      .mockRejectedValueOnce(new ApiError(500, { code: 'galat_server' }))
      .mockImplementationOnce(() => new Promise<AllowlistEntry[]>((r) => (selesai = r)));
    asRole('platform_admin', <AllowlistScreen client={stubClient({ listWebhookAllowlist })} />);
    await user.click(
      await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
    );
    // The reload failed: the stale rows must not stay on screen next to the error.
    await user.click(await screen.findByRole('button', { name: 'Coba lagi' }));
    expect(await screen.findByText('Memuat…')).toBeInTheDocument();
    expect(screen.queryByRole('table')).toBeNull();
    selesai(ROWS);
    expect(await screen.findByRole('table')).toBeInTheDocument();
  });

  it('disables every row action during a reload, so a ghost row cannot recreate or mislabel a domain', async () => {
    const list = deferredList();
    const client = stubClient({ listWebhookAllowlist: list.listWebhookAllowlist });
    asRole('platform_admin', <AllowlistScreen client={client} />);
    await user.click(
      await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
    );
    await waitFor(() => expect(list.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    const names = [
      'Nonaktifkan domain mpm.example.go.id',
      'Hapus domain mpm.example.go.id',
      'Hapus domain lama.example.go.id',
    ];
    for (const name of names) expect(screen.getByRole('button', { name })).toBeDisabled();
    // The ghost row of `lama` still says inactive: its button must not be pressable either.
    const ghost = screen.getByRole('button', { name: 'Aktifkan domain lama.example.go.id' });
    expect(ghost).toBeDisabled();
    await user.click(screen.getByRole('button', { name: 'Hapus domain lama.example.go.id' }));
    await user.click(ghost);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(client.putWebhookAllowlistEntry).toHaveBeenCalledTimes(1);
    expect(client.deleteWebhookAllowlistEntry).not.toHaveBeenCalled();

    list.resolve([ROWS[0]!, { domain: 'lama.example.go.id', aktif: true }]);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Hapus domain mpm.example.go.id' })).toBeEnabled(),
    );
    expect(
      screen.getByRole('button', { name: 'Nonaktifkan domain lama.example.go.id' }),
    ).toBeEnabled();
  });

  it('does not drop focus to the body after a deactivate, once the list is back', async () => {
    const list = deferredList();
    asRole(
      'platform_admin',
      <AllowlistScreen client={stubClient({ listWebhookAllowlist: list.listWebhookAllowlist })} />,
    );
    const trigger = await screen.findByRole('button', {
      name: 'Nonaktifkan domain mpm.example.go.id',
    });
    await user.click(trigger);
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Nonaktifkan domain' }));
    await waitFor(() => expect(list.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    list.resolve([{ domain: 'mpm.example.go.id', aktif: false }, ROWS[1]!]);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    const after = await screen.findByRole('button', { name: 'Aktifkan domain mpm.example.go.id' });
    const title = screen.getByRole('heading', { level: 1, name: 'Allowlist webhook' });
    // Never the body: the row button when it survives the reload, the page title when it does not.
    await waitFor(() => expect([after, title]).toContain(document.activeElement));
  });

  it('moves focus to the page title when a deleted row took its own trigger with it', async () => {
    const list = deferredList();
    asRole(
      'platform_admin',
      <AllowlistScreen client={stubClient({ listWebhookAllowlist: list.listWebhookAllowlist })} />,
    );
    await user.click(await screen.findByRole('button', { name: 'Hapus domain mpm.example.go.id' }));
    const dialog = await screen.findByRole('dialog');
    await user.click(within(dialog).getByRole('button', { name: 'Hapus domain' }));
    await waitFor(() => expect(list.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    list.resolve([ROWS[1]!]);
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: 'Hapus domain mpm.example.go.id' })).toBeNull(),
    );
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole('heading', { level: 1, name: 'Allowlist webhook' }),
      ),
    );
  });
});

describe('a dialog closed while its request is in flight', () => {
  function deferred() {
    let resolve: () => void = () => {};
    let reject: (e: unknown) => void = () => {};
    const promise = new Promise<void>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    return { promise, resolve: () => resolve(), reject: (e: unknown) => reject(e) };
  }

  async function openDelete(domain: string) {
    await user.click(await screen.findByRole('button', { name: `Hapus domain ${domain}` }));
    return screen.findByRole('dialog', { name: `Hapus domain ${domain}?` });
  }

  it('does not show a late failure in the next dialog, and reports it above the table instead', async () => {
    const slow = deferred();
    const client = stubClient({
      deleteWebhookAllowlistEntry: vi.fn().mockReturnValueOnce(slow.promise),
    });
    asRole('platform_admin', <AllowlistScreen client={client} />);
    const first = await openDelete('mpm.example.go.id');
    await user.click(within(first).getByRole('button', { name: 'Hapus domain' }));
    await user.click(within(first).getByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    const second = await openDelete('lama.example.go.id');
    // The previous request must not leave this dialog's confirm button stuck on "busy".
    expect(within(second).getByRole('button', { name: 'Hapus domain' })).toBeEnabled();
    slow.reject(new ApiError(500, { code: 'galat_server' }));
    // The open modal hides the page behind it from the accessibility tree, hence `hidden: true`.
    await waitFor(() => expect(screen.getAllByRole('alert', { hidden: true })).toHaveLength(1));
    expect(within(screen.getByRole('dialog')).queryByRole('alert')).toBeNull();
    expect(
      screen.getByRole('dialog', { name: 'Hapus domain lama.example.go.id?' }),
    ).toBeInTheDocument();
  });

  it('does not close the next dialog on a late success, but still reloads and notifies', async () => {
    const slow = deferred();
    const client = stubClient({
      deleteWebhookAllowlistEntry: vi.fn().mockReturnValueOnce(slow.promise),
    });
    asRole('platform_admin', <AllowlistScreen client={client} />);
    const first = await openDelete('mpm.example.go.id');
    await user.click(within(first).getByRole('button', { name: 'Hapus domain' }));
    await user.click(within(first).getByRole('button', { name: 'Batal' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    await openDelete('lama.example.go.id');
    slow.resolve();
    expect(await screen.findByText('Domain mpm.example.go.id dihapus.')).toBeInTheDocument();
    await waitFor(() => expect(client.listWebhookAllowlist).toHaveBeenCalledTimes(2));
    expect(
      screen.getByRole('dialog', { name: 'Hapus domain lama.example.go.id?' }),
    ).toBeInTheDocument();
  });
});

describe('row failure', () => {
  it.each(['add', 'deactivate', 'delete'] as const)(
    'is cleared by a later successful %s',
    async (via) => {
      const putWebhookAllowlistEntry = vi
        .fn()
        .mockRejectedValueOnce(new ApiError(500, { code: 'galat_server' }))
        .mockResolvedValue({ domain: 'x', aktif: true });
      asRole(
        'platform_admin',
        <AllowlistScreen client={stubClient({ putWebhookAllowlistEntry })} />,
      );
      await user.click(
        await screen.findByRole('button', { name: 'Aktifkan domain lama.example.go.id' }),
      );
      expect(await screen.findByText(/Permintaan belum berhasil/)).toBeInTheDocument();

      if (via === 'add') {
        await typeDomain('baru.example.go.id');
        await user.click(screen.getByRole('button', { name: 'Tambah domain' }));
      } else if (via === 'deactivate') {
        await user.click(
          screen.getByRole('button', { name: 'Nonaktifkan domain mpm.example.go.id' }),
        );
        await user.click(
          within(await screen.findByRole('dialog')).getByRole('button', {
            name: 'Nonaktifkan domain',
          }),
        );
      } else {
        await user.click(screen.getByRole('button', { name: 'Hapus domain mpm.example.go.id' }));
        await user.click(
          within(await screen.findByRole('dialog')).getByRole('button', { name: 'Hapus domain' }),
        );
      }
      // The snackbar is an alert too, so look for the failure text itself.
      await waitFor(() => expect(screen.queryByText(/Permintaan belum berhasil/)).toBeNull());
      expect(
        screen.getByText(
          {
            add: 'Domain baru.example.go.id ditambahkan.',
            deactivate: 'Domain mpm.example.go.id dinonaktifkan.',
            delete: 'Domain mpm.example.go.id dihapus.',
          }[via],
        ),
      ).toBeInTheDocument();
    },
  );
});

describe('English copy', () => {
  it('renders the title and the delete consequence in English', async () => {
    asRole('platform_admin', <AllowlistScreen client={stubClient()} />, 'en');
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Webhook allowlist' }),
    ).toBeVisible();
    await user.click(
      await screen.findByRole('button', { name: 'Delete domain mpm.example.go.id' }),
    );
    const dialog = await screen.findByRole('dialog', { name: 'Delete domain mpm.example.go.id?' });
    expect(within(dialog).getByText(/domain_tidak_diizinkan/)).toBeInTheDocument();
    expect(within(dialog).getByText(/final and are not retried/)).toBeInTheDocument();
  });
});

describe('route /webhook-allowlist', () => {
  afterEach(() => vi.restoreAllMocks());

  it('renders the screen for platform_admin', async () => {
    vi.spyOn(api, 'listWebhookAllowlist').mockResolvedValue(ROWS);
    asRole(
      'platform_admin',
      <Suspense fallback={null}>
        <ScreenForPath pathname="/webhook-allowlist" />
      </Suspense>,
    );
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Allowlist webhook' }),
    ).toBeVisible();
  });

  it('renders 403 and makes no API call for an operator', async () => {
    const list = vi.spyOn(api, 'listWebhookAllowlist').mockResolvedValue(ROWS);
    asRole(
      'operator',
      <Suspense fallback={null}>
        <ScreenForPath pathname="/webhook-allowlist" />
      </Suspense>,
    );
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Akses tidak diizinkan' }),
    ).toBeInTheDocument();
    expect(list).not.toHaveBeenCalled();
  });
});
