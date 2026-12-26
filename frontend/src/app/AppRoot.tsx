import { startTransition, useCallback, useEffect, useState } from 'react';
import { RouterProvider } from 'react-aria-components';
import { useTranslation } from 'react-i18next';
import { api, type ApiClient, type MetodeAuth } from '../api/client';
import { GantiPasswordWajibScreen } from '../features/auth/GantiPasswordWajibScreen';
import { LoginScreen } from '../features/auth/LoginScreen';
import { RecoveryBanner } from '../features/auth/RecoveryBanner';
import { SesiDialogs } from '../features/auth/SesiDialogs';
import { useSesi } from '../features/auth/useSesi';
import type { AdminRole } from '../features/common/RoleContext';
import { loadLanguage } from '../i18n/i18n';
import { isBahasaUi } from '../i18n/locales';
import { AppShell } from './AppShell';

import { ruteAwal } from './nav';
import { RoutedScreens } from './routes';

/** Urutan prioritas peran di kontrak (`Me.peran`): platform_admin pertama, sehingga ia tidak kehilangan menu pengguna. */
const PRIORITAS_PERAN: readonly AdminRole[] = [
  'platform_admin',
  'auditor',
  'operator',
  'client_owner',
];

/**
 * Session identity is a list in the contract (section 8.1); the shell shows one role. Server sudah
 * mengurutkannya menurut prioritas, jadi elemen pertama menang; urutan prioritas dipakai juga di
 * sini supaya daftar yang tidak terurut tidak menurunkan platform_admin.
 */
export function peranShell(peran: string[] | undefined): AdminRole | null {
  return PRIORITAS_PERAN.find((value) => peran?.includes(value)) ?? null;
}

/** `/` is the transaction log, which only operator and auditor may open. */
const RUTE_LOG = '/';

/**
 * Authenticated branch: loads the session once and renders the shell with its warnings.
 *
 * Language precedence: `?bahasa=` (the e2e/preview seam, applied in `main.tsx`), then the user's
 * saved `bahasa_ui` from `GET /auth/me`, then the default `id`.
 */
function SignedIn({
  pathname,
  search,
  client,
  ganti,
}: {
  pathname: string;
  search: string;
  client: ApiClient;
  /** Pindah layar tanpa menambah entri riwayat, supaya Back tidak kembali ke `/`. */
  ganti: (href: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const sesi = useSesi({
    client,
    onBerakhir: () => window.location.assign('/login?alasan=sesi_berakhir'),
    onKeluar: (gagal) => window.location.assign(gagal ? '/login?alasan=keluar_gagal' : '/login'),
    // First visit or cleared cookie: a plain login, without the "session expired" notice.
    onTanpaSesi: () => window.location.assign('/login'),
  });
  const peran = peranShell(sesi.me?.peran);
  const bahasaDariQuery = isBahasaUi(new URLSearchParams(search).get('bahasa'));
  const bahasaTersimpan = sesi.me?.bahasa_ui;
  useEffect(() => {
    if (bahasaDariQuery || !isBahasaUi(bahasaTersimpan)) return;
    if (i18n.language !== bahasaTersimpan) void loadLanguage(i18n, bahasaTersimpan);
  }, [bahasaDariQuery, bahasaTersimpan, i18n]);

  // `/` belongs to operator and auditor; send every other role to the first screen its menu offers.
  const awal = sesi.me ? ruteAwal(peran) : null;
  const dialihkan = awal !== null && awal !== RUTE_LOG && pathname === RUTE_LOG;
  useEffect(() => {
    if (dialihkan && awal) ganti(awal);
  }, [dialihkan, awal, ganti]);

  if (sesi.memuat || dialihkan) {
    return (
      <main
        id="main-content"
        tabIndex={-1}
        className="flex min-h-screen items-center justify-center"
      >
        <p className="typescale-body-large">{t('common.state.loading')}</p>
      </main>
    );
  }

  if (!sesi.me) return <LoginScreen search={search} />;

  // Kata sandi sementara: hanya layar ganti kata sandi (dan Keluar) sampai diganti. Bendera yang tidak
  // ada dibaca sebagai false.
  if (sesi.me.ganti_password_wajib === true) {
    return (
      <>
        <GantiPasswordWajibScreen client={client} onKeluar={() => void sesi.keluar()} />
        <SesiDialogs sesi={sesi} />
      </>
    );
  }

  return (
    <>
      <AppShell
        pathname={pathname}
        user={{ username: sesi.me.username, peran: sesi.me.peran?.[0] ?? '' }}
        role={peran}
        onKeluar={() => void sesi.keluar()}
        client={client}
      >
        {/* /keamanan memuat kartu status kode pemulihan sendiri; banner shell di sana menampilkan hal yang sama dua kali. */}
        {pathname === '/keamanan' ? null : <RecoveryBanner sesi={sesi} />}
        <RoutedScreens pathname={pathname} search={search} role={peran} />
      </AppShell>
      <SesiDialogs sesi={sesi} />
    </>
  );
}

/**
 * `/login`: bila sesi masih hidup, ganti ke `/` tanpa menampilkan form (tanpa kedip). Hanya jawaban
 * 200 dari `GET /auth/sesi` yang mengalihkan; 401 dan galat lain menampilkan form, supaya server
 * yang bermasalah tidak mengunci orang di pemuat.
 */
function LoginRoute({
  search,
  client,
  ganti,
}: {
  search: string;
  client: ApiClient;
  ganti: (href: string) => void;
}) {
  const { t } = useTranslation();
  // Keluar gagal: server mungkin masih memegang sesi, jadi jangan dipantulkan kembali ke `/`
  // sebelum pengguna sempat membaca peringatannya.
  const keluarGagal = search.includes('keluar_gagal');
  const [periksa, setPeriksa] = useState<'memeriksa' | 'tanpa_sesi'>(
    keluarGagal ? 'tanpa_sesi' : 'memeriksa',
  );
  useEffect(() => {
    if (keluarGagal) return;
    let batal = false;
    Promise.resolve()
      .then(() => client.getSesi())
      .then(
        (sesi) => {
          if (batal) return;
          // Hanya badan sesi yang sah berarti sesi hidup: 200 tanpa badan itu (mis. fallback SPA) bukan sesi.
          if (typeof sesi?.idle_berakhir_pada === 'string') ganti('/');
          else setPeriksa('tanpa_sesi');
        },
        () => {
          if (!batal) setPeriksa('tanpa_sesi');
        },
      );
    return () => {
      batal = true;
    };
  }, [client, ganti, keluarGagal]);

  // Metode dibaca bersamaan dengan cek sesi, supaya halaman masuk langsung tampil dengan satu cara
  // masuk yang benar (form tidak sempat muncul lalu diganti SSO). Gagal: `null`, form tetap tampil.
  const [metode, setMetode] = useState<MetodeAuth | null | undefined>(undefined);
  useEffect(() => {
    let batal = false;
    Promise.resolve()
      .then(() => client.getMetodeAuth())
      .then(
        (hasil) => {
          if (!batal) setMetode(hasil);
        },
        () => {
          if (!batal) setMetode(null);
        },
      );
    return () => {
      batal = true;
    };
  }, [client]);

  if (periksa === 'memeriksa' || metode === undefined) {
    return (
      <main
        id="main-content"
        tabIndex={-1}
        className="flex min-h-screen items-center justify-center"
      >
        <p className="typescale-body-large">{t('common.state.loading')}</p>
      </main>
    );
  }
  return <LoginScreen client={client} search={search} metodeAwal={metode} />;
}

/** Layar yang memang butuh dokumen baru (sesi sendiri ada di sini); semua path lain dirender sisi klien. */
const DI_LUAR_SPA = '/login';

interface Lokasi {
  pathname: string;
  search: string;
}

/**
 * Router sisi klien paling sederhana: state pathname + `history.pushState` + `popstate`, diteruskan
 * ke `Link` react-aria lewat `RouterProvider`. Pembaruan dibungkus `startTransition` supaya layar
 * lama tetap tampil sampai chunk lazy layar baru siap (tanpa shell kosong atau kedip). `Link`
 * eksternal, `target=_blank`, dan klik dengan modifier tidak dicegat oleh react-aria.
 */
function useLokasi(awal: Lokasi) {
  const [lokasi, setLokasi] = useState<Lokasi>(awal);

  useEffect(() => {
    const onPopState = () =>
      startTransition(() =>
        setLokasi({ pathname: window.location.pathname, search: window.location.search }),
      );
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  const ganti = useCallback((href: string) => {
    const tujuan = new URL(href, window.location.href);
    window.history.replaceState(null, '', tujuan.pathname + tujuan.search + tujuan.hash);
    startTransition(() => setLokasi({ pathname: tujuan.pathname, search: tujuan.search }));
  }, []);

  const navigate = useCallback((href: string) => {
    const tujuan = new URL(href, window.location.href);
    if (tujuan.pathname === DI_LUAR_SPA) {
      window.location.assign(href);
      return;
    }
    window.history.pushState(null, '', tujuan.pathname + tujuan.search + tujuan.hash);
    startTransition(() => setLokasi({ pathname: tujuan.pathname, search: tujuan.search }));
  }, []);

  return { lokasi, navigate, ganti };
}

/**
 * App root: `/login` is the only out-of-shell screen, everything else needs a session. A 401 in
 * this branch is announced by the API client, and `useSesi` navigates to
 * `/login?alasan=sesi_berakhir` (spec section 7). `pathname` dan `search` hanya lokasi awal;
 * navigasi berikutnya dipegang `useLokasi`, jadi shell dan sesi tidak ter-mount ulang.
 */
export function AppRoot({
  pathname = '/',
  search = '',
  client = api,
}: {
  pathname?: string;
  search?: string;
  client?: ApiClient;
}) {
  const { lokasi, navigate, ganti } = useLokasi({ pathname, search });
  return (
    <RouterProvider navigate={navigate}>
      {lokasi.pathname === DI_LUAR_SPA ? (
        <LoginRoute search={lokasi.search} client={client} ganti={ganti} />
      ) : (
        <SignedIn pathname={lokasi.pathname} search={lokasi.search} client={client} ganti={ganti} />
      )}
    </RouterProvider>
  );
}
