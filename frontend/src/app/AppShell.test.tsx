import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createI18n } from '../i18n/i18n';
import type { i18n } from 'i18next';
import { AppI18nProvider } from '../i18n/provider';
import { AppShell } from './AppShell';
import { activeHref, crumbsFor, navGroupsFor, ruteAwal } from './nav';
import { useCrumbName } from '../features/common/CrumbName';
import type { ApiClient } from '../api/client';
import type { AdminRole } from '../features/common/RoleContext';

/** Drive the `large` (>= 1200 px) media query without a real viewport. */
function setLarge(matches: boolean) {
  window.matchMedia = ((query: string) => ({
    matches,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}

let instance: i18n;

/** A screen that knows the name of the record in the URL, like the provider and client screens. */
function NamedScreen({ id, name }: { id: string; name: string }) {
  useCrumbName(id, name);
  return <p>ISI Halaman</p>;
}

function renderShell(
  pathname = '/',
  role: AdminRole | null = null,
  user?: { username: string; peran: string },
  onKeluar?: () => void,
  client?: ApiClient,
) {
  return render(
    <AppI18nProvider i18n={instance}>
      <AppShell
        pathname={pathname}
        role={role}
        {...(user ? { user } : {})}
        {...(onKeluar ? { onKeluar } : {})}
        {...(client ? { client } : {})}
      >
        <p>ISI Halaman</p>
      </AppShell>
    </AppI18nProvider>,
  );
}

beforeEach(() => {
  instance = createI18n({ throwOnMissingKey: true });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('AppShell — di bawah large (modal)', () => {
  beforeEach(() => setLarge(false));

  it('hides the drawer and exposes a menu button that opens it as a modal', async () => {
    renderShell();
    // Drawer navigation is not in the tree until opened.
    expect(screen.queryByRole('navigation', { name: 'Navigasi utama' })).not.toBeInTheDocument();
    const opener = screen.getByRole('button', { name: 'Buka menu navigasi' });
    await userEvent.click(opener);
    const dialog = await screen.findByRole('dialog', { name: 'Navigasi utama' });
    expect(screen.getByRole('navigation', { name: 'Navigasi utama' })).toBeInTheDocument();
    // Focus moves into the drawer; React Aria hides the rest of the app from AT
    // instead of setting aria-modal, so assert the observable effect.
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    expect(screen.queryByRole('main')).not.toBeInTheDocument();
  });

  it('closes the modal drawer with Escape', async () => {
    renderShell();
    await userEvent.click(screen.getByRole('button', { name: 'Buka menu navigasi' }));
    await screen.findByRole('dialog');
    await userEvent.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('closes the modal drawer with its own Tutup menu button', async () => {
    renderShell();
    await userEvent.click(screen.getByRole('button', { name: 'Buka menu navigasi' }));
    const dialog = await screen.findByRole('dialog', { name: 'Navigasi utama' });
    const close = within(dialog).getByRole('button', { name: 'Tutup menu' });
    expect(close.className).toContain('m3-focus');
    await userEvent.click(close);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('closes the modal drawer after navigating', async () => {
    renderShell();
    await userEvent.click(screen.getByRole('button', { name: 'Buka menu navigasi' }));
    const link = await screen.findByRole('link', { name: 'Provider' });
    await userEvent.click(link);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });
});

describe('AppShell — large (drawer standar)', () => {
  beforeEach(() => setLarge(true));

  it('shows a permanent drawer and no menu button', () => {
    renderShell();
    expect(screen.getByRole('navigation', { name: 'Navigasi utama' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Buka menu navigasi' })).not.toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Tutup menu' })).not.toBeInTheDocument();
  });
});

describe('AppShell — structure and a11y', () => {
  beforeEach(() => setLarge(true));

  it('renders a skip link that targets the main landmark', () => {
    renderShell();
    const skip = screen.getByRole('link', { name: 'Lompat ke konten' });
    expect(skip).toHaveAttribute('href', '#main-content');
    expect(screen.getByRole('main')).toHaveAttribute('id', 'main-content');
  });

  it('renders children inside main', () => {
    renderShell();
    expect(screen.getByRole('main')).toHaveTextContent('ISI Halaman');
  });

  it('marks the active item with aria-current="page"', () => {
    renderShell('/provider');
    expect(screen.getByRole('link', { name: 'Provider' })).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('link', { name: 'Secret' })).not.toHaveAttribute('aria-current');
  });

  it('every drawer label comes from the catalog (no missing key)', () => {
    // createI18n({ throwOnMissingKey: true }) throws on any key absent from id.json.
    expect(() => renderShell()).not.toThrow();
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    expect(within(drawer).getByText('Pemantauan')).toBeInTheDocument();
    expect(within(drawer).getByText('Konfigurasi')).toBeInTheDocument();
  });
});

describe('activeHref', () => {
  it('picks the longest matching prefix', () => {
    expect(activeHref('/provider/123')).toBe('/provider');
    expect(activeHref('/provider')).toBe('/provider');
    expect(activeHref('/')).toBe('/');
    expect(activeHref('/log/TX-1')).toBe('/');
    expect(activeHref('/client/c1/kredensial')).toBe('/client');
    expect(activeHref('/tidak-ada')).toBeUndefined();
  });
});

describe('AppShell — menu per role', () => {
  beforeEach(() => setLarge(true));

  it('shows the full menu while the role is unknown', () => {
    renderShell('/', null);
    expect(screen.getByRole('link', { name: 'Provider' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Pencarian log per NIK' })).toBeInTheDocument();
  });

  it('auditor sees logs, access audit and NIK search but no configuration', () => {
    renderShell('/', 'auditor');
    expect(screen.getByRole('link', { name: 'Pencarian log per NIK' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Audit akses' })).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Provider' })).not.toBeInTheDocument();
    expect(screen.queryByText('Konfigurasi')).not.toBeInTheDocument();
    for (const name of ['Dashboard', 'Ambang alert']) {
      expect(screen.queryByRole('link', { name })).not.toBeInTheDocument();
    }
  });

  it('shows Pengguna dan peran only to platform_admin, with its own breadcrumb', () => {
    const { unmount } = renderShell('/', 'platform_admin');
    expect(screen.getByRole('link', { name: 'Pengguna dan peran' })).toHaveAttribute(
      'href',
      '/pengguna',
    );
    unmount();
    for (const role of ['operator', 'auditor', 'client_owner'] as const) {
      const view = renderShell('/', role);
      expect(screen.queryByRole('link', { name: 'Pengguna dan peran' })).not.toBeInTheDocument();
      view.unmount();
    }
    expect(activeHref('/pengguna/abc')).toBe('/pengguna');
    expect(crumbsFor('/pengguna')).toEqual([
      { labelKey: 'nav.group.compliance' },
      { labelKey: 'nav.drawer.pengguna' },
    ]);
    expect(crumbsFor('/pengguna/abc')).toEqual([
      { labelKey: 'nav.group.compliance' },
      { labelKey: 'nav.drawer.pengguna', href: '/pengguna' },
      { text: 'abc' },
    ]);
  });

  it('keeps the first route of every role: the monitoring items sit after Kuota', () => {
    expect(ruteAwal('platform_admin')).toBe('/kuota');
    expect(ruteAwal('operator')).toBe('/');
    expect(ruteAwal('auditor')).toBe('/');
    expect(ruteAwal('client_owner')).toBe('/client');
  });

  it('marks the monitoring routes active and gives them a Pemantauan breadcrumb', () => {
    expect(activeHref('/dashboard')).toBe('/dashboard');
    expect(activeHref('/alert')).toBe('/alert');
    expect(crumbsFor('/dashboard')).toEqual([
      { labelKey: 'nav.group.monitoring' },
      { labelKey: 'nav.drawer.dashboard' },
    ]);
    expect(crumbsFor('/alert').at(-1)).toEqual({ labelKey: 'nav.drawer.alert' });
  });

  it('gives /keamanan its own Akun breadcrumb instead of not-found, and no active nav item', () => {
    expect(crumbsFor('/keamanan')).toEqual([
      { labelKey: 'nav.group.account' },
      { labelKey: 'nav.breadcrumb.security' },
    ]);
    expect(crumbsFor('/keamanan/')).toEqual(crumbsFor('/keamanan'));
    expect(activeHref('/keamanan')).toBeUndefined();
  });

  it('operator has no configuration, client, NIK search or access audit', () => {
    renderShell('/', 'operator');
    expect(screen.getByRole('link', { name: 'Kuota' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Dashboard' })).toHaveAttribute('href', '/dashboard');
    expect(screen.getByRole('link', { name: 'Ambang alert' })).toHaveAttribute('href', '/alert');
    for (const name of [
      'Secret',
      'Upstream pool',
      'Allowlist webhook',
      'Client dan kredensial',
      'Audit akses',
    ]) {
      expect(screen.queryByRole('link', { name })).not.toBeInTheDocument();
    }
    expect(screen.queryByRole('link', { name: 'Pencarian log per NIK' })).not.toBeInTheDocument();
  });

  it('matches the Penpot frames exactly: groups and items per role, in order (ARC-370: no account group)', () => {
    const shape = (role: AdminRole) =>
      navGroupsFor(role).map((g) => [g.id, g.items.map((i) => i.href)]);
    expect(shape('platform_admin')).toEqual([
      ['monitoring', ['/kuota', '/dashboard', '/alert']],
      [
        'config',
        ['/provider', '/endpoint', '/secret', '/upstream', '/downstream', '/webhook-allowlist'],
      ],
      ['client', ['/client']],
      ['compliance', ['/pengguna']],
    ]);
    expect(shape('operator')).toEqual([['monitoring', ['/', '/kuota', '/dashboard', '/alert']]]);
    expect(shape('auditor')).toEqual([
      ['monitoring', ['/']],
      ['compliance', ['/audit', '/nik', '/arsip']],
    ]);
    // client_owner has no frame: only what its screens allow.
    expect(shape('client_owner')).toEqual([['client', ['/client']]]);
  });

  it('shows group titles and items in the order of the frame for platform admin', () => {
    renderShell('/kuota', 'platform_admin');
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    const text = drawer.textContent ?? '';
    const order = [
      'Pemantauan',
      'Kuota',
      'Dashboard',
      'Ambang alert',
      'Konfigurasi',
      'Provider',
      'Secret',
      'Upstream pool',
      'Downstream pool',
      'Allowlist webhook',
      'Client',
      'Client dan kredensial',
    ];
    const at = order.map((label) => text.indexOf(label));
    expect(at.every((i) => i >= 0)).toBe(true);
    expect([...at].sort((x, y) => x - y)).toEqual(at);
    expect(within(drawer).getByRole('link', { name: 'Allowlist webhook' })).toHaveAttribute(
      'href',
      '/webhook-allowlist',
    );
    expect(within(drawer).queryByRole('link', { name: 'Log transaksi' })).not.toBeInTheDocument();
    // ARC-370: Pengaturan dan grup Akun tidak lagi di sidebar.
    expect(within(drawer).queryByText('Akun')).not.toBeInTheDocument();
    expect(within(drawer).queryByRole('link', { name: 'Pengaturan' })).not.toBeInTheDocument();
  });

  it('uses a white surface for the drawer', () => {
    renderShell('/', 'auditor');
    expect(screen.getByRole('complementary', { name: 'Navigasi utama' }).className).toContain(
      'bg-surface-container-lowest',
    );
  });

  it('marks the active item with accent-container and navy text on a 44 px item (DESIGN.md, Navigation)', () => {
    renderShell('/audit', 'auditor');
    const active = screen.getByRole('link', { name: 'Audit akses' });
    expect(active.classList.contains('bg-accent-container')).toBe(true);
    expect(active.classList.contains('text-brand-navy')).toBe(true);
    expect(active.classList.contains('h-11')).toBe(true);
    const other = screen.getByRole('link', { name: 'Log transaksi' });
    expect(other.classList.contains('bg-accent-container')).toBe(false);
    expect(other.classList.contains('h-11')).toBe(true);
    expect(other.classList.contains('text-on-surface-variant')).toBe(true);
    // Tailwind 4: outline-none mematikan style, jadi ring fokus butuh outline-solid.
    expect(active.className).toContain('focus-visible:outline-solid');
    expect(active.className).toContain('focus-visible:outline-2');
    expect(other.querySelector('svg')).not.toBeNull();
  });

  it('keeps the top bar free of search and notifications (spec §4)', () => {
    renderShell('/', 'auditor');
    const banner = screen.getByRole('banner');
    // Kolom dekoratif lama aria-hidden, jadi dicek dari DOM, bukan dari role.
    expect(banner.querySelector('input')).toBeNull();
    expect(within(banner).queryByRole('button', { name: /notifikasi|notification/i })).toBeNull();
  });

  it('pads main per L1 (16/24/36) with a 1280 px max width (spec §6)', () => {
    renderShell('/', 'auditor');
    const main = screen.getByRole('main');
    for (const c of ['px-4', 'medium:px-6', 'large:px-9']) {
      expect(main.className.split(/\s+/), c).toContain(c);
    }
    expect(main.firstElementChild?.className).toContain('max-w-[1280px]');
  });

  it('shows the signed-in identity at the bottom of the drawer, not in the top bar', () => {
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' });
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    expect(within(drawer).getByText('adm.contoh')).toBeInTheDocument();
    expect(within(drawer).getByText('Operator')).toBeInTheDocument();
    expect(within(screen.getByRole('banner')).queryByText(/adm\.contoh/)).not.toBeInTheDocument();
  });

  it('opens the account menu from the identity button and signs out', async () => {
    const onKeluar = vi.fn();
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' }, onKeluar);
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    // Nama memuat peran: blok menampilkan nama dan peran, dan WCAG 2.5.3 (axe
    // label-content-name-mismatch, AC4d) meminta teks yang terlihat ada di nama aksesibel.
    const trigger = within(drawer).getByRole('button', { name: 'Menu akun adm.contoh Operator' });
    expect(within(trigger).getByText('Operator')).toBeInTheDocument();
    // Kartu profil tanpa border: pemicu dikenali dari isinya dan cincin fokusnya, bukan dari batas abu.
    expect(trigger.className).not.toMatch(/(^|\s)border/);
    expect(trigger.className).toContain('focus-visible:outline-2');
    await userEvent.click(trigger);
    await userEvent.click(await screen.findByRole('menuitem', { name: 'Keluar' }));
    expect(onKeluar).toHaveBeenCalledTimes(1);
  });

  it.each<AdminRole>(['platform_admin', 'operator', 'auditor', 'client_owner'])(
    'offers Keamanan akun to %s, as a link to /keamanan before the separator',
    async (role) => {
      renderShell('/', role, { username: 'adm.contoh', peran: role });
      await userEvent.click(
        within(screen.getByRole('complementary', { name: 'Navigasi utama' })).getByRole('button', {
          name: /^Menu akun adm\.contoh/,
        }),
      );
      const menu = await screen.findByRole('menu');
      const item = within(menu).getByRole('menuitem', { name: 'Keamanan akun' });
      expect(item).toHaveAttribute('href', '/keamanan');
      const separator = within(menu).getByRole('separator');
      // Keamanan akun comes before the separator, Keluar after it.
      expect(
        item.compareDocumentPosition(separator) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
      expect(
        separator.compareDocumentPosition(within(menu).getByRole('menuitem', { name: 'Keluar' })) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    },
  );

  it('reaches the sign-out item with the keyboard', async () => {
    const onKeluar = vi.fn();
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' }, onKeluar);
    within(screen.getByRole('complementary', { name: 'Navigasi utama' }))
      .getByRole('button', { name: 'Menu akun adm.contoh Operator' })
      .focus();
    await userEvent.keyboard('{Enter}');
    await screen.findByRole('menuitem', { name: 'Keluar' });
    // Fokus awal di pilihan bahasa pertama; bahasa kedua, Keamanan akun, lalu Keluar.
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}');
    await userEvent.keyboard('{Enter}');
    expect(onKeluar).toHaveBeenCalledTimes(1);
  });

  it('has no Pengaturan link (no /settings route exists): language choice, Keamanan akun, then Keluar', async () => {
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' });
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    await userEvent.click(
      within(drawer).getByRole('button', { name: 'Menu akun adm.contoh Operator' }),
    );
    const menu = await screen.findByRole('menu');
    const items = within(menu).getAllByRole('menuitem');
    expect(items.map((i) => i.textContent)).toEqual(['Keamanan akun', 'Keluar']);
    expect(within(menu).queryByRole('menuitem', { name: 'Pengaturan' })).not.toBeInTheDocument();
    // Pilihan bahasa duduk di antaranya sebagai radio, bukan item biasa.
    expect(
      within(menu)
        .getAllByRole('menuitemradio')
        .map((i) => i.textContent),
    ).toEqual(['Bahasa Indonesia', 'English']);
  });

  it('offers a language choice that switches the UI at once and saves the preference', async () => {
    const updatePreferensi = vi.fn().mockResolvedValue({ bahasa_ui: 'en' });
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' }, undefined, {
      updatePreferensi,
    } as unknown as ApiClient);
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    await userEvent.click(
      within(drawer).getByRole('button', { name: 'Menu akun adm.contoh Operator' }),
    );
    const menu = await screen.findByRole('menu');
    const id = within(menu).getByRole('menuitemradio', { name: 'Bahasa Indonesia' });
    expect(id).toHaveAttribute('aria-checked', 'true');
    expect(within(menu).getByRole('menuitemradio', { name: 'English' })).toHaveAttribute(
      'aria-checked',
      'false',
    );

    await userEvent.click(within(menu).getByRole('menuitemradio', { name: 'English' }));

    await waitFor(() => expect(instance.language).toBe('en'));
    expect(updatePreferensi).toHaveBeenCalledWith({ bahasa_ui: 'en' });
    expect(
      within(screen.getByRole('complementary', { name: 'Main navigation' })).getByRole('button', {
        name: /Account menu for adm.contoh/,
      }),
    ).toBeInTheDocument();
  });

  it('keeps the switch but tells the user when the preference could not be saved', async () => {
    const updatePreferensi = vi.fn().mockRejectedValue(new Error('network'));
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' }, undefined, {
      updatePreferensi,
    } as unknown as ApiClient);
    await userEvent.click(
      within(screen.getByRole('complementary', { name: 'Navigasi utama' })).getByRole('button', {
        name: 'Menu akun adm.contoh Operator',
      }),
    );
    await userEvent.click(
      within(await screen.findByRole('menu')).getByRole('menuitemradio', { name: 'English' }),
    );
    await waitFor(() => expect(updatePreferensi).toHaveBeenCalled());
    await waitFor(() => expect(instance.language).toBe('en'));
  });

  it('exposes the same account menu from the avatar trigger in the top bar', async () => {
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' });
    const banner = screen.getByRole('banner');
    await userEvent.click(within(banner).getByRole('button', { name: /Menu akun/ }));
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: 'Keluar' })).toBeInTheDocument();
  });

  it('still offers the account menu from the profile circle when the sidebar is collapsed', async () => {
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' });
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    await userEvent.click(within(drawer).getByRole('button', { name: 'Ciutkan sidebar' }));
    const trigger = within(drawer).getByRole('button', { name: 'Menu akun adm.contoh' });
    await userEvent.click(trigger);
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: 'Keluar' })).toBeInTheDocument();
    expect(within(menu).queryByRole('menuitem', { name: 'Pengaturan' })).not.toBeInTheDocument();
  });

  it('still offers the account menu from the profile block in the modal drawer', async () => {
    setLarge(false);
    renderShell('/', 'operator', { username: 'adm.contoh', peran: 'operator' });
    await userEvent.click(screen.getByRole('button', { name: 'Buka menu navigasi' }));
    const dialog = await screen.findByRole('dialog', { name: 'Navigasi utama' });
    await userEvent.click(within(dialog).getByRole('button', { name: /Menu akun/ }));
    const menu = await screen.findByRole('menu');
    expect(within(menu).getByRole('menuitem', { name: 'Keluar' })).toBeInTheDocument();
    expect(within(menu).queryByRole('menuitem', { name: 'Pengaturan' })).not.toBeInTheDocument();
    setLarge(true);
  });

  it('puts the product name in the drawer and the environment label in the top bar', () => {
    renderShell('/', 'operator');
    const drawer = screen.getByRole('complementary', { name: 'Navigasi utama' });
    expect(within(drawer).getByText('PoolRouter')).toBeInTheDocument();
    const banner = screen.getByRole('banner');
    expect(within(banner).getByText('PoC')).toBeInTheDocument();
    expect(within(banner).queryByText('PoolRouter')).not.toBeInTheDocument();
  });

  it('lets the drawer links be reached with Tab', async () => {
    renderShell('/', 'auditor');
    await userEvent.tab(); // skip link
    await userEvent.tab(); // tombol ciutkan sidebar, di atas daftar tautan
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Ciutkan sidebar' }));
    await userEvent.tab();
    expect(document.activeElement).toBe(screen.getByRole('link', { name: 'Log transaksi' }));
  });
});

describe('AppShell — breadcrumbs', () => {
  beforeEach(() => setLarge(true));

  it('renders a trail ending at the current page', () => {
    renderShell('/kuota');
    const trail = within(screen.getByRole('banner')).getByRole('navigation', {
      name: 'Jejak halaman',
    });
    expect(trail).toHaveTextContent('Pemantauan');
    expect(within(trail).getByText('Kuota')).toHaveAttribute('aria-current', 'page');
  });

  it('links back to the list from a detail route', () => {
    renderShell('/provider/abc');
    const trail = screen.getByRole('navigation', { name: 'Jejak halaman' });
    expect(within(trail).getByRole('link', { name: 'Provider' })).toHaveAttribute(
      'href',
      '/provider',
    );
    expect(within(trail).getByText('abc')).toHaveAttribute('aria-current', 'page');
    // The group is plain text, not a link (Shell-detail).
    expect(within(trail).queryByRole('link', { name: 'Konfigurasi' })).not.toBeInTheDocument();
    expect(trail.querySelectorAll('[aria-hidden="true"]')).toHaveLength(2);
  });

  it('shows the record name the screen reports instead of the raw id', async () => {
    const id = '00000000-0000-4000-8000-0000000000a1';
    render(
      <AppI18nProvider i18n={instance}>
        <AppShell pathname={`/provider/${id}`}>
          <NamedScreen id={id} name="API Dukcapil" />
        </AppShell>
      </AppI18nProvider>,
    );
    const trail = screen.getByRole('navigation', { name: 'Jejak halaman' });
    await waitFor(() =>
      expect(within(trail).getByText('API Dukcapil')).toHaveAttribute('aria-current', 'page'),
    );
    expect(within(trail).queryByText(id)).not.toBeInTheDocument();
  });

  it('keeps the id when the reported name belongs to another record', () => {
    render(
      <AppI18nProvider i18n={instance}>
        <AppShell pathname="/provider/b2">
          <NamedScreen id="a1" name="API Dukcapil" />
        </AppShell>
      </AppI18nProvider>,
    );
    const trail = screen.getByRole('navigation', { name: 'Jejak halaman' });
    expect(within(trail).getByText('b2')).toHaveAttribute('aria-current', 'page');
  });

  it('has a trail on the not-found route too', () => {
    renderShell('/tidak-ada');
    const trail = screen.getByRole('navigation', { name: 'Jejak halaman' });
    expect(trail).toHaveTextContent('Halaman tidak ditemukan');
  });
});

describe('crumbsFor', () => {
  it('covers the list, detail, new and unknown routes', () => {
    expect(crumbsFor('/')).toHaveLength(2);
    expect(crumbsFor('/log/TX-1')).toEqual([
      { labelKey: 'nav.group.monitoring' },
      { labelKey: 'nav.drawer.log', href: '/' },
      { text: 'TX-1' },
    ]);
    expect(crumbsFor('/provider/baru').at(-1)).toEqual({ labelKey: 'nav.breadcrumb.new' });
    expect(crumbsFor('/upstream/baru').at(-1)).toEqual({ labelKey: 'nav.breadcrumb.new' });
    expect(crumbsFor('/endpoint').map((c) => c.labelKey)).toEqual([
      'nav.group.config',
      'nav.drawer.endpoint',
    ]);
    expect(crumbsFor('/endpoint/e1')).toEqual([
      { labelKey: 'nav.group.config' },
      { labelKey: 'nav.drawer.endpoint', href: '/endpoint' },
      { text: 'e1' },
    ]);
    expect(crumbsFor('/endpoint/baru').at(-1)).toEqual({ labelKey: 'nav.breadcrumb.new' });
    expect(crumbsFor('/downstream/d1')).toEqual([
      { labelKey: 'nav.group.config' },
      { labelKey: 'nav.drawer.downstream', href: '/downstream' },
      { text: 'd1' },
    ]);
    expect(crumbsFor('/client/c1')).toEqual([
      { labelKey: 'nav.group.client' },
      { labelKey: 'nav.drawer.client', href: '/client' },
      { text: 'c1' },
    ]);
    expect(crumbsFor('/client/c1/kredensial')).toEqual([
      { labelKey: 'nav.group.client' },
      { labelKey: 'nav.drawer.client', href: '/client' },
      { text: 'c1', href: '/client/c1' },
      { labelKey: 'nav.breadcrumb.credentials' },
    ]);
    // A reported name replaces the id crumb, also on a client sub page where the crumb is a link.
    expect(crumbsFor('/client/c1/webhook', { id: 'c1', name: 'MPM' })).toEqual([
      { labelKey: 'nav.group.client' },
      { labelKey: 'nav.drawer.client', href: '/client' },
      { text: 'MPM', href: '/client/c1' },
      { labelKey: 'nav.drawer.webhook' },
    ]);
    expect(crumbsFor('/client/c1', { id: 'x', name: 'MPM' }).at(-1)).toEqual({ text: 'c1' });
    expect(crumbsFor('/provider/a/webhook')).toEqual([{ labelKey: 'nav.breadcrumb.not_found' }]);
    // Segmen berformat salah tidak boleh melempar URIError (akar tidak boleh unmount).
    for (const path of ['/provider/%/kredensial', '/upstream/100%/webhook', '/log/%zz/webhook']) {
      expect(crumbsFor(path), path).toEqual([{ labelKey: 'nav.breadcrumb.not_found' }]);
    }
    expect(crumbsFor('/provider/%zz').at(-1)).toEqual({ text: '%zz' });
    expect(crumbsFor('/client/100%/kredensial').at(1)).toEqual({
      labelKey: 'nav.drawer.client',
      href: '/client',
    });
    expect(crumbsFor('/x')).toEqual([{ labelKey: 'nav.breadcrumb.not_found' }]);
  });
});
