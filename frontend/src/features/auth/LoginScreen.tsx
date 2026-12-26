import { useEffect, useState, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { api, ApiError, type ApiClient, type MetodeAuth } from '../../api/client';
import { MfaFlow } from './MfaFlow';
import { TungguCoba } from './MfaGalat';
import { TextField } from '../../components/m3/TextField';
import { Button } from '../../components/m3/Button';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { AuthFrame } from './AuthShell';

const KODE_SSO = [
  'tidak_tersedia',
  'ditolak_idp',
  'akun_tidak_terdaftar',
  'kedaluwarsa',
  'gagal',
] as const;
type KodeSso = (typeof KODE_SSO)[number];

/** Kode `?sso=` dari callback; kode yang tidak dikenal dibaca sebagai `gagal`. */
function bacaKodeSso(search: string): KodeSso | null {
  const kode = new URLSearchParams(search).get('sso');
  if (kode === null) return null;
  return (KODE_SSO as readonly string[]).includes(kode) ? (kode as KodeSso) : 'gagal';
}

/** Halaman yang dituju sebelum masuk: hanya path internal, bukan `/login` dan bukan `//host`. */
function bacaKembali(search: string): string {
  const kembali = new URLSearchParams(search).get('kembali');
  if (!kembali || !kembali.startsWith('/') || kembali.startsWith('//')) return '/';
  return kembali.startsWith('/login') ? '/' : kembali;
}

/** Satu-satunya aksi di varian SSO: tampilan tombol utama (biru, 48 px), tekan 0,97. */
const SSO_LINK =
  'm3-focus auth-tekan typescale-label-large inline-flex h-12 w-full cursor-pointer items-center justify-center rounded-small bg-primary px-4 text-on-primary no-underline select-none hover:bg-accent-hover active:bg-accent-pressed';

type GalatLogin = 'invalid' | 'throttled' | 'network' | 'bad_request' | null;

interface Props {
  client?: ApiClient;
  search?: string;
  /** Success hook; production navigates, tests assert the call instead of a real reload. */
  onBerhasil?: () => void;
  /** Metode yang sudah dibaca `LoginRoute` (`null` = gagal dibaca); tanpa ini layar membacanya sendiri. */
  metodeAwal?: MetodeAuth | null;
}

/** S01 Masuk: the only screen outside the shell frame (handoff spec section 13.1). */
export function LoginScreen({ client = api, search = '', onBerhasil, metodeAwal }: Props) {
  const { t } = useTranslation();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<GalatLogin>(null);
  // Only the server's `Retry-After` can make the throttle copy specific; without it the catalog
  // fallback stands (ADR-0003 3.6: the wait window is the server's, never a guess in the UI).
  const [tungguDetik, setTungguDetik] = useState<number | null>(null);
  // Akun ber-TOTP: kata sandi benar tetapi sesi baru terbit setelah langkah kedua (AC-9, ADR-0011).
  // `?langkah=mfa`: callback SSO sudah memasang cookie pra-sesi, jadi langsung ke layar kode.
  const [langkahMfa, setLangkahMfa] = useState(
    () => new URLSearchParams(search).get('langkah') === 'mfa',
  );
  // Alasan gagal dari callback SSO; query dibuang supaya muat ulang tidak mengulang pesan.
  const [galatSso] = useState(() => bacaKodeSso(search));
  useEffect(() => {
    if (galatSso === null) return;
    const url = new URL(window.location.href);
    url.searchParams.delete('sso');
    window.history.replaceState(null, '', url.pathname + url.search + url.hash);
  }, [galatSso]);
  // Metode yang ditawarkan server. Gagal membacanya tidak boleh mengunci form: server tetap penentu.
  const [metode, setMetode] = useState<MetodeAuth | null>(metodeAwal ?? null);
  useEffect(() => {
    if (metodeAwal !== undefined) return;
    let batal = false;
    Promise.resolve()
      .then(() => client.getMetodeAuth())
      .then((hasil) => {
        if (!batal) setMetode(hasil);
      })
      .catch(() => undefined);
    return () => {
      batal = true;
    };
  }, [client, metodeAwal]);
  const passwordMati = metode?.password === 'mati';
  const hanyaAdmin = metode?.password === 'platform_admin';
  // Satu cara masuk per halaman: SSO aktif menggantikan form kata sandi. `?metode=password` adalah
  // jalur darurat ke form, hanya bila mode kata sandi bukan `mati`; tidak ada tautan ke sana.
  const mintaPassword = new URLSearchParams(search).get('metode') === 'password';
  const varianSso = metode?.sso === true && !(mintaPassword && !passwordMati);

  const selesai = () => {
    if (onBerhasil) onBerhasil();
    else window.location.assign('/');
  };

  const masuk = async (event: FormEvent) => {
    event.preventDefault();
    if (mengirim) return;
    setMengirim(true);
    setGalat(null);
    setTungguDetik(null);
    try {
      const hasil = await client.login({ username: username.trim(), password });
      if (hasil === 'mfa') {
        setPassword('');
        setLangkahMfa(true);
        return;
      }
      // Full navigation: the session cookie is now set and every cached screen must start clean.
      selesai();
    } catch (error) {
      if (error instanceof ApiError) {
        if (error.status === 401) setGalat('invalid');
        else if (error.status === 429 || error.code === 'login_rate_limited') {
          setGalat('throttled');
          setTungguDetik(error.retryAfterDetik);
        } else if (error.status === 400 || error.status === 415) setGalat('bad_request');
        else setGalat('network');
      } else {
        setGalat('network');
      }
    } finally {
      setMengirim(false);
    }
  };

  if (langkahMfa) {
    return (
      <MfaFlow
        client={client}
        username={username.trim()}
        onSelesai={selesai}
        onKembali={() => setLangkahMfa(false)}
      />
    );
  }

  return (
    <main id="main-content" tabIndex={-1}>
      <AuthFrame footer={t('login.page.help')}>
        <div className="flex flex-col gap-2">
          <h1
            tabIndex={-1}
            className="typescale-headline-large m3-focus rounded-small text-brand-navy outline-none"
          >
            {t('login.page.title')}
          </h1>
          <p className="typescale-body-large text-on-surface-variant">
            {t(varianSso ? 'login.page.sso_subtitle' : 'login.page.subtitle')}
          </p>
        </div>

        {search.includes('sesi_berakhir') ? (
          <InlineAlert
            tone="info"
            heading={t('login.page.session_expired_title')}
            className="auth-muncul"
          >
            {t('login.page.session_expired_body')}
          </InlineAlert>
        ) : null}

        {search.includes('keluar_gagal') ? (
          <InlineAlert
            tone="warning"
            heading={t('login.page.logout_failed_title')}
            className="auth-muncul"
          >
            {t('login.page.logout_failed_body')}
          </InlineAlert>
        ) : null}

        {galatSso ? (
          <InlineAlert tone="error" live="assertive" className="auth-muncul">
            {t(`login.error.sso.${galatSso}`)}
          </InlineAlert>
        ) : null}

        {galat ? (
          <InlineAlert tone="error" live="assertive" className="auth-muncul">
            {galat === 'network' ? (
              t('login.error.network')
            ) : galat === 'throttled' ? (
              <TungguCoba detik={tungguDetik} umum={t('login.error.throttled')} />
            ) : (
              t(`login.error.${galat}`)
            )}
          </InlineAlert>
        ) : null}

        {varianSso ? (
          <a
            href={`/admin/v1/auth/oidc/mulai?kembali=${encodeURIComponent(bacaKembali(search))}`}
            className={SSO_LINK}
          >
            {t('login.page.sso_button')}
          </a>
        ) : passwordMati ? (
          <InlineAlert tone="info" heading={t('login.page.password_off_title')}>
            {t('login.page.password_off_body')}
          </InlineAlert>
        ) : (
          <>
            {hanyaAdmin ? (
              <p className="typescale-body-small text-on-surface-variant">
                {t('login.page.password_admin_only')}
              </p>
            ) : null}
            <form onSubmit={(e) => void masuk(e)} className="flex flex-col gap-6">
              <TextField
                label={t('login.page.username')}
                value={username}
                isDisabled={mengirim}
                onChange={setUsername}
                autoComplete="username"
                inputClassName="h-12!"
                isRequired
              />
              <TextField
                label={t('login.page.password')}
                type="password"
                value={password}
                isDisabled={mengirim}
                onChange={setPassword}
                autoComplete="current-password"
                inputClassName="h-12!"
                isRequired
              />
              <Button type="submit" isDisabled={mengirim} className="auth-tekan h-12! w-full">
                {t('login.page.submit')}
              </Button>
            </form>
          </>
        )}
      </AuthFrame>
    </main>
  );
}
