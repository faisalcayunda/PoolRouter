import { lazy, Suspense, type ReactNode } from 'react';
import { Forbidden } from '../features/provider/Forbidden';
import { RoleProvider, type AdminRole } from '../features/common/RoleContext';
import { LogPageScreen } from '../features/log/LogPageScreen';
import { parsePrefill } from '../features/auditor/arsipForm';

/*
 * Screen routing for the F0 console (ADR-0003 5.1). F0 is a handful of screens with no nested
 * navigation, so a table lookup on `location.pathname` is the whole router; there is no router
 * dependency in `package.json`. `AppRoot` keeps the pathname in state (`useLokasi`) and the shell
 * receives the pathname it renders.
 *
 * SHAA-202/203 own these routes (see `src/app/nav.ts`); the heavier screens are lazy so the shell
 * stays the only thing in the first chunk.
 */
const muatNikSearchScreen = () => import('../features/auditor/NikSearchScreen');
const NikSearchScreen = lazy(() =>
  muatNikSearchScreen().then((m) => ({ default: m.NikSearchScreen })),
);
const muatArsipRestoreScreen = () => import('../features/auditor/ArsipRestoreScreen');
const ArsipRestoreScreen = lazy(() =>
  muatArsipRestoreScreen().then((m) => ({ default: m.ArsipRestoreScreen })),
);
const muatAuditScreen = () => import('../features/audit-akses/AuditScreen');
const AuditScreen = lazy(() => muatAuditScreen().then((m) => ({ default: m.AuditScreen })));
const muatQuotaScreen = () => import('../features/quota/QuotaScreen');
const QuotaScreen = lazy(() => muatQuotaScreen().then((m) => ({ default: m.QuotaScreen })));
const muatDashboardScreen = () => import('../features/dashboard/DashboardScreen');
const DashboardScreen = lazy(() =>
  muatDashboardScreen().then((m) => ({ default: m.DashboardScreen })),
);
const muatAlertThresholdScreen = () => import('../features/alert/AlertThresholdScreen');
const AlertThresholdScreen = lazy(() =>
  muatAlertThresholdScreen().then((m) => ({ default: m.AlertThresholdScreen })),
);
const muatProviderListScreen = () => import('../features/provider/ProviderListScreen');
const ProviderListScreen = lazy(() =>
  muatProviderListScreen().then((m) => ({ default: m.ProviderListScreen })),
);
const ProviderFormScreen = lazy(() =>
  import('../features/provider/ProviderFormScreen').then((m) => ({
    default: m.ProviderFormScreen,
  })),
);
const muatSecretScreen = () => import('../features/secret/SecretScreen');
const SecretScreen = lazy(() => muatSecretScreen().then((m) => ({ default: m.SecretScreen })));

const muatKeamananScreen = () => import('../features/keamanan/KeamananScreen');
const KeamananScreen = lazy(() =>
  muatKeamananScreen().then((m) => ({ default: m.KeamananScreen })),
);

const muatAllowlistScreen = () => import('../features/allowlist/AllowlistScreen');
const AllowlistScreen = lazy(() =>
  muatAllowlistScreen().then((m) => ({ default: m.AllowlistScreen })),
);

const muatEndpointListScreen = () => import('../features/endpoint/EndpointListScreen');
const EndpointListScreen = lazy(() =>
  muatEndpointListScreen().then((m) => ({ default: m.EndpointListScreen })),
);
const EndpointFormScreen = lazy(() =>
  import('../features/endpoint/EndpointFormScreen').then((m) => ({
    default: m.EndpointFormScreen,
  })),
);
const muatClientListScreen = () => import('../features/client/ClientListScreen');
const ClientListScreen = lazy(() =>
  muatClientListScreen().then((m) => ({ default: m.ClientListScreen })),
);
const ClientDetailScreen = lazy(() =>
  import('../features/client/ClientDetailScreen').then((m) => ({
    default: m.ClientDetailScreen,
  })),
);
const CredentialsScreen = lazy(() =>
  import('../features/client/CredentialsScreen').then((m) => ({ default: m.CredentialsScreen })),
);
const WebhookScreen = lazy(() =>
  import('../features/client/WebhookScreen').then((m) => ({ default: m.WebhookScreen })),
);
const muatPenggunaListScreen = () => import('../features/pengguna/PenggunaListScreen');
const PenggunaListScreen = lazy(() =>
  muatPenggunaListScreen().then((m) => ({ default: m.PenggunaListScreen })),
);
const PenggunaDetailScreen = lazy(() =>
  import('../features/pengguna/PenggunaDetailScreen').then((m) => ({
    default: m.PenggunaDetailScreen,
  })),
);
const muatUpstreamListScreen = () => import('../features/pool/UpstreamListScreen');
const UpstreamListScreen = lazy(() =>
  muatUpstreamListScreen().then((m) => ({ default: m.UpstreamListScreen })),
);
const UpstreamFormScreen = lazy(() =>
  import('../features/pool/UpstreamFormScreen').then((m) => ({ default: m.UpstreamFormScreen })),
);
const muatDownstreamListScreen = () => import('../features/pool/DownstreamListScreen');
const DownstreamListScreen = lazy(() =>
  muatDownstreamListScreen().then((m) => ({ default: m.DownstreamListScreen })),
);
const DownstreamFormScreen = lazy(() =>
  import('../features/pool/DownstreamFormScreen').then((m) => ({
    default: m.DownstreamFormScreen,
  })),
);

/**
 * Chunk layar daftar per path. `import()` dimemoisasi modul sistem, jadi `preloadRoute` yang
 * dipanggil saat hover atau fokus link nav memakai chunk yang sama dengan `lazy` di atas dan klik
 * berikutnya tidak menunggu unduhan lagi.
 */
const PRELOAD: Record<string, () => Promise<unknown>> = {
  '/nik': muatNikSearchScreen,
  '/arsip': muatArsipRestoreScreen,
  '/audit': muatAuditScreen,
  '/kuota': muatQuotaScreen,
  '/dashboard': muatDashboardScreen,
  '/alert': muatAlertThresholdScreen,
  '/provider': muatProviderListScreen,
  '/secret': muatSecretScreen,
  '/keamanan': muatKeamananScreen,
  '/webhook-allowlist': muatAllowlistScreen,
  '/endpoint': muatEndpointListScreen,
  '/client': muatClientListScreen,
  '/pengguna': muatPenggunaListScreen,
  '/upstream': muatUpstreamListScreen,
  '/downstream': muatDownstreamListScreen,
};

/** Mulai unduh chunk layar `href` lebih awal; aman dipanggil berulang, kegagalan diabaikan (klik yang mengulang). */
export function preloadRoute(href: string): void {
  const path = new URL(href, 'http://x').pathname.replace(/\/+$/, '') || '/';
  void PRELOAD[path]?.().catch(() => undefined);
}

/** The catalog has no dedicated 404 frame; Penpot S16 card 5 (403) is the closest existing one. */
function NotFound(): ReactNode {
  return <Forbidden />;
}

/** `/log/<kode_transaksi>` — S11 opened on one transaction (section 7). */
const LOG_DETAIL = /^\/log\/([^/]+)$/;

/** `/provider/<id>` — form sunting provider (S03–S04, ARC-101); `/provider/baru` membuat baru. */
const PROVIDER_DETAIL = /^\/provider\/([^/]+)$/;

/** `/endpoint/<id>` — form endpoint + kontrak metadata (ARC-103); `/endpoint/baru` membuat baru. */
const ENDPOINT_DETAIL = /^\/endpoint\/([^/]+)$/;
/** `/client/<id>[/kredensial|/webhook]` — S08, S08b, S09 dan S09a (ARC-104). */
const CLIENT_DETAIL = /^\/client\/([^/]+)(?:\/(kredensial|webhook))?$/;
/** `/pengguna/<id>`: detail pengguna admin (platform admin saja). */
const PENGGUNA_DETAIL = /^\/pengguna\/([^/]+)$/;
/** `/upstream/<id>` dan `/downstream/<id>` — form pool (S06b, S07, ARC-102); `baru` membuat baru. */
const UPSTREAM_DETAIL = /^\/upstream\/([^/]+)$/;
const DOWNSTREAM_DETAIL = /^\/downstream\/([^/]+)$/;

/** Path → screen. Longest exact match wins; anything else renders the not-found panel. */
export function ScreenForPath({
  pathname,
  search = '',
}: {
  pathname: string;
  /** Query string of the location; only `/arsip` reads it (prefill of dates and provider, never a NIK). */
  search?: string;
}): ReactNode {
  const clean = pathname.replace(/\/+$/, '') || '/';
  const logDetail = LOG_DETAIL.exec(clean);
  if (logDetail) {
    // The code is never a NIK (section 18.3), so it is safe to keep in the URL.
    return <LogPageScreen initialCode={decodeURIComponent(logDetail[1] ?? '')} />;
  }
  const providerDetail = PROVIDER_DETAIL.exec(clean);
  if (providerDetail) {
    const id = decodeURIComponent(providerDetail[1] ?? '');
    return <ProviderFormScreen providerId={id === 'baru' ? undefined : id} />;
  }
  const endpointDetail = ENDPOINT_DETAIL.exec(clean);
  if (endpointDetail) {
    const id = decodeURIComponent(endpointDetail[1] ?? '');
    return <EndpointFormScreen endpointId={id === 'baru' ? undefined : id} />;
  }
  const clientDetail = CLIENT_DETAIL.exec(clean);
  if (clientDetail) {
    const id = decodeURIComponent(clientDetail[1] ?? '');
    if (clientDetail[2] === 'kredensial') return <CredentialsScreen clientId={id} />;
    if (clientDetail[2] === 'webhook') return <WebhookScreen clientId={id} />;
    return <ClientDetailScreen clientId={id} />;
  }
  const penggunaDetail = PENGGUNA_DETAIL.exec(clean);
  if (penggunaDetail) {
    return <PenggunaDetailScreen penggunaId={decodeURIComponent(penggunaDetail[1] ?? '')} />;
  }
  const upstreamDetail = UPSTREAM_DETAIL.exec(clean);
  if (upstreamDetail) {
    const id = decodeURIComponent(upstreamDetail[1] ?? '');
    return <UpstreamFormScreen poolId={id === 'baru' ? undefined : id} />;
  }
  const downstreamDetail = DOWNSTREAM_DETAIL.exec(clean);
  if (downstreamDetail) {
    const id = decodeURIComponent(downstreamDetail[1] ?? '');
    return <DownstreamFormScreen poolId={id === 'baru' ? undefined : id} />;
  }
  switch (clean) {
    case '/':
      return <LogPageScreen />;
    case '/nik':
      return <NikSearchScreen />;
    case '/arsip':
      return <ArsipRestoreScreen prefill={parsePrefill(search)} />;
    case '/audit':
      return <AuditScreen />;
    case '/kuota':
      return <QuotaScreen />;
    case '/dashboard':
      return <DashboardScreen />;
    case '/alert':
      return <AlertThresholdScreen />;
    case '/provider':
      return <ProviderListScreen />;
    case '/endpoint':
      return <EndpointListScreen />;
    case '/secret':
      return <SecretScreen />;
    case '/keamanan':
      return <KeamananScreen />;
    case '/webhook-allowlist':
      return <AllowlistScreen />;
    case '/client':
      return <ClientListScreen />;
    case '/pengguna':
      return <PenggunaListScreen />;
    case '/upstream':
      return <UpstreamListScreen />;
    case '/downstream':
      return <DownstreamListScreen />;
    default:
      return <NotFound />;
  }
}

/**
 * Screens sit under the role context so a shared layout does not re-read the session per screen.
 * `null` = no role-specific affordances until the session hook lands (handoff spec section 18.1).
 *
 * Until the session hook lands the app cannot assume a role by itself, so the e2e suite needs a
 * way to pin one. That seam is a **build flag**, not a query parameter:
 * `import.meta.env.VITE_TEST_ROLE_SEAM` is replaced at build time by `vite.config.ts` (true only for
 * the `playwright` and `test` modes) and is `false` in every production build, where the whole
 * branch — and therefore the `?peran=` read itself — is dropped. Design review (SHAA-203) requires that a production URL cannot set the role; the API
 * stays the last guard for every role-gated action either way (section 18.1).
 */
const ROLES: readonly AdminRole[] = ['platform_admin', 'operator', 'auditor', 'client_owner'];

function roleFromSearch(search: string): AdminRole | null {
  if (!import.meta.env.VITE_TEST_ROLE_SEAM) return null;
  const value = new URLSearchParams(search).get('peran');
  return ROLES.find((role) => role === value) ?? null;
}

export function RoutedScreens({
  pathname,
  search = window.location.search,
  role,
}: {
  pathname: string;
  search?: string;
  /** Session role; the test seam still wins so Playwright can pin a role. */
  role?: AdminRole | null;
}): ReactNode {
  return (
    <RoleProvider current={roleFromSearch(search) ?? role ?? null}>
      <Suspense fallback={null}>
        <ScreenForPath key={pathname} pathname={pathname} search={search} />
      </Suspense>
    </RoleProvider>
  );
}
