import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { api, ApiError, type ApiClient, type Me } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { TextField } from '../../components/m3/TextField';
import { useFormatter } from '../../i18n/useFormatter';
import { kodeLengkap, normalisasiKode } from '../auth/kodeMfa';
import { KodeMfaField } from '../auth/KodeMfaField';
import { MfaGalat } from '../auth/MfaGalat';
import { ME_BERUBAH_EVENT } from '../auth/useSesi';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { LoadingState, PageHeader, QueryError } from '../common/page';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { GantiPasswordCard } from './GantiPasswordCard';
import { EnrollmentStepper } from './EnrollmentStepper';
import { MfaKonfirmasiDialog, type AksiKonfirmasi } from './MfaKonfirmasiDialog';
import { MfaQrPanel } from './MfaQrPanel';
import { RecoveryCodesPanel } from './RecoveryCodesPanel';
import { ID_SSO_LEPAS, ID_SSO_TAUTKAN, SsoCard } from './SsoCard';
import { SsoKonfirmasiDialog, type AksiSso } from './SsoKonfirmasiDialog';

const KODE_STATUS_SSO = [
  'tertaut',
  'sudah_tertaut',
  'tidak_tersedia',
  'ditolak_idp',
  'gagal',
] as const;
type KodeStatusSso = (typeof KODE_STATUS_SSO)[number];

/** Kode `?sso=` dari callback mode tautkan; kode yang tidak dikenal dibaca sebagai `gagal`. */
function bacaStatusSso(search: string): KodeStatusSso | null {
  const kode = new URLSearchParams(search).get('sso');
  if (kode === null) return null;
  return (KODE_STATUS_SSO as readonly string[]).includes(kode) ? (kode as KodeStatusSso) : 'gagal';
}

/** Sisa kode pemulihan pada atau di bawah angka ini memakai nada peringatan. */
const AMBANG_SISA = 3;

const ID_AKTIFKAN = 'keamanan-aktifkan';
const ID_GANTI = 'keamanan-ganti';
const ID_NONAKTIF = 'keamanan-nonaktifkan';

/** Kembalikan fokus ke pemicu setelah dialog atau alur ditutup; tidak ada bila tombolnya sudah hilang. */
function fokusKe(id: string): void {
  document.getElementById(id)?.focus();
}

type Alur =
  | { tahap: 'diam' }
  | { tahap: 'sandi' }
  | { tahap: 'qr'; uri: string; kunci: string; kedaluwarsaAt: string }
  | { tahap: 'pemulihan'; kode: string[]; asal: 'aktifkan' | 'ganti' };

/**
 * `/keamanan`: verifikasi dua langkah (TOTP) milik akun sendiri, untuk semua peran (ADR-0011).
 * Alur aktifkan berjalan inline di halaman (muat di 390 px). Rahasia pendaftaran dan kode pemulihan
 * hanya hidup di state komponen ini, tidak di cache Query, storage, URL atau pesan galat (AC-31).
 */
export function KeamananScreen({ client = api }: { client?: ApiClient }): ReactNode {
  const { t } = useTranslation();
  const fmt = useFormatter();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.security'));
  const titleRef = useFocusOnMount<HTMLHeadingElement>();

  const query = useQuery((signal) => client.me({ signal }), 'me');
  const [segar, setSegar] = useState<Me | null>(null);
  const me = segar ?? (query.status === 'success' ? query.data : null);

  // Tampilkan kartu SSO hanya bila server menyalakannya; gagal membaca metode menyembunyikan kartu.
  const metode = useQuery(async (signal) => client.getMetodeAuth({ signal }), 'metode-auth');
  const adaSso = metode.status === 'success' && metode.data.sso;
  const [dialogSso, setDialogSso] = useState<AksiSso | null>(null);
  // Hasil callback mode tautkan; query dibuang supaya muat ulang tidak mengulang pesan.
  const [statusSso] = useState(() => bacaStatusSso(window.location.search));
  useEffect(() => {
    if (statusSso === null) return;
    const url = new URL(window.location.href);
    url.searchParams.delete('sso');
    window.history.replaceState(null, '', url.pathname + url.search + url.hash);
  }, [statusSso]);

  const [alur, setAlur] = useState<Alur>({ tahap: 'diam' });
  const [dialog, setDialog] = useState<AksiKonfirmasi | null>(null);
  const [catatan, setCatatan] = useState<'keadaan' | null>(null);
  const judulAlur = useRef<HTMLHeadingElement>(null);

  /** Baca ulang identitas tanpa memuat ulang layar, lalu kabari shell (banner kode pemulihan). */
  const segarkan = async () => {
    try {
      setSegar(await client.me());
      window.dispatchEvent(new Event(ME_BERUBAH_EVENT));
    } catch {
      /* data lama tetap tampil; galat 401 sudah diumumkan klien */
    }
  };

  const mfa = me?.mfa;
  const aktif = mfa?.aktif === true;
  const sisa = mfa?.sisa_kode_pemulihan ?? 0;

  const keadaanBerubah = () => {
    setDialog(null);
    setAlur({ tahap: 'diam' });
    setCatatan('keadaan');
    void segarkan();
  };

  const mulaiLagi = useCallback(() => setAlur({ tahap: 'sandi' }), []);

  const selesaiAlur = (pesan: string) => {
    setAlur({ tahap: 'diam' });
    snackbar.notify(pesan);
    void segarkan();
  };

  return (
    <section className="flex flex-col gap-6">
      <SnackbarRegion queue={snackbar.queue} />
      <PageHeader
        title={t('keamanan.page.title')}
        subtitle={t('keamanan.page.subtitle')}
        titleRef={titleRef}
      />

      {catatan === 'keadaan' ? (
        <InlineAlert tone="warning" live="polite">
          {t('auth.mfa.error.keadaan')}
        </InlineAlert>
      ) : null}

      {statusSso ? (
        <InlineAlert tone={statusSso === 'tertaut' ? 'success' : 'error'} live="polite">
          {t(`keamanan.sso.status.${statusSso}`)}
        </InlineAlert>
      ) : null}

      {query.status === 'loading' && !me ? (
        <LoadingState label={t('common.state.loading')} />
      ) : null}
      {query.status === 'error' && !me ? (
        <QueryError error={query.error} onRetry={query.reload} />
      ) : null}

      {me && alur.tahap === 'diam' ? (
        <Card variant="container" className="flex flex-col gap-4 p-6">
          <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <h2 className="typescale-title-large text-brand-navy">
              {t('keamanan.status.heading')}
            </h2>
            <StatusLabel tone={aktif ? 'success' : 'neutral'}>
              {aktif
                ? mfa?.dikonfirmasi_at
                  ? t('keamanan.status.on_since', { tanggal: fmt.tanggal(mfa.dikonfirmasi_at) })
                  : t('keamanan.status.on')
                : t('keamanan.status.off')}
            </StatusLabel>
          </div>
          <p className="typescale-body-medium text-on-surface-variant">
            {t(aktif ? 'keamanan.status.on_hint' : 'keamanan.status.off_hint')}
          </p>
          {aktif ? (
            sisa <= AMBANG_SISA ? (
              <InlineAlert tone="warning" live="polite">
                {t('keamanan.status.codes_low', { n: sisa })}
              </InlineAlert>
            ) : (
              <p className="typescale-body-medium text-on-surface">
                {t('keamanan.status.codes_left', { n: sisa })}
              </p>
            )
          ) : null}
          <div className="flex flex-col gap-2 min-[480px]:flex-row min-[480px]:flex-wrap">
            {aktif ? (
              <>
                <Button
                  id={ID_GANTI}
                  variant="outlined"
                  className="w-full min-[480px]:w-auto"
                  onPress={() => setDialog('ganti')}
                >
                  {t('keamanan.action.regenerate')}
                </Button>
                <Button
                  id={ID_NONAKTIF}
                  variant="outlined"
                  destructive
                  className="w-full min-[480px]:w-auto"
                  onPress={() => setDialog('nonaktifkan')}
                >
                  {t('keamanan.action.disable')}
                </Button>
              </>
            ) : (
              <Button
                id={ID_AKTIFKAN}
                className="w-full min-[480px]:w-auto"
                onPress={() => {
                  setCatatan(null);
                  setAlur({ tahap: 'sandi' });
                }}
              >
                {t('keamanan.action.enable')}
              </Button>
            )}
          </div>
        </Card>
      ) : null}

      {me && adaSso && alur.tahap === 'diam' ? (
        <SsoCard tertaut={me.sso.tertaut} onAksi={setDialogSso} />
      ) : null}

      {me && alur.tahap === 'diam' ? (
        <GantiPasswordCard
          client={client}
          onSelesai={() => snackbar.notify(t('keamanan.ganti_sandi.snackbar'))}
        />
      ) : null}

      {dialogSso ? (
        <SsoKonfirmasiDialog
          aksi={dialogSso}
          client={client}
          onClose={() => {
            const pemicu = dialogSso === 'lepas' ? ID_SSO_LEPAS : ID_SSO_TAUTKAN;
            setDialogSso(null);
            queueMicrotask(() => fokusKe(pemicu));
          }}
          onKeadaanBerubah={() => void segarkan()}
          onDilepas={() => {
            setDialogSso(null);
            snackbar.notify(t('keamanan.sso.snackbar_lepas'));
            void segarkan();
          }}
        />
      ) : null}

      {me && alur.tahap !== 'diam' ? (
        <AlurAktifkan
          alur={alur}
          client={client}
          akun={me.username}
          judulRef={judulAlur}
          onNotify={snackbar.notify}
          onQr={(uri, kunci, kedaluwarsaAt) => setAlur({ tahap: 'qr', uri, kunci, kedaluwarsaAt })}
          onMulaiLagi={mulaiLagi}
          onKeadaanBerubah={keadaanBerubah}
          onPemulihan={(kode) => setAlur({ tahap: 'pemulihan', kode, asal: 'aktifkan' })}
          onBatal={() => {
            setAlur({ tahap: 'diam' });
            // Tombol pemicu baru ada di DOM setelah render berikutnya.
            queueMicrotask(() => fokusKe(ID_AKTIFKAN));
          }}
          onSelesai={() =>
            selesaiAlur(
              t(
                alur.tahap === 'pemulihan' && alur.asal === 'ganti'
                  ? 'keamanan.snackbar.regenerated'
                  : 'keamanan.snackbar.enabled',
              ),
            )
          }
        />
      ) : null}

      {dialog ? (
        <MfaKonfirmasiDialog
          aksi={dialog}
          client={client}
          onClose={() => {
            const pemicu = dialog === 'ganti' ? ID_GANTI : ID_NONAKTIF;
            setDialog(null);
            queueMicrotask(() => fokusKe(pemicu));
          }}
          onKeadaanBerubah={keadaanBerubah}
          onBerhasil={(hasil) => {
            setDialog(null);
            if (hasil) {
              setAlur({ tahap: 'pemulihan', kode: hasil.kode_pemulihan, asal: 'ganti' });
              void segarkan();
            } else {
              snackbar.notify(t('keamanan.snackbar.disabled'));
              void segarkan().then(() => titleRef.current?.focus());
            }
          }}
        />
      ) : null}
    </section>
  );
}

interface AlurProps {
  alur: Exclude<Alur, { tahap: 'diam' }>;
  client: ApiClient;
  akun: string;
  judulRef: React.RefObject<HTMLHeadingElement | null>;
  onNotify: (message: string) => void;
  onQr: (uri: string, kunci: string, kedaluwarsaAt: string) => void;
  onMulaiLagi: () => void;
  onKeadaanBerubah: () => void;
  onPemulihan: (kode: string[]) => void;
  onBatal: () => void;
  onSelesai: () => void;
}

/** Kartu alur aktifkan (kata sandi, QR dan kode, kode pemulihan) atau layar kode pemulihan hasil buat ulang. */
function AlurAktifkan({
  alur,
  client,
  akun,
  judulRef,
  onNotify,
  onQr,
  onMulaiLagi,
  onKeadaanBerubah,
  onPemulihan,
  onBatal,
  onSelesai,
}: AlurProps): ReactNode {
  const { t } = useTranslation();
  const [password, setPassword] = useState('');
  const [kode, setKode] = useState('');
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<unknown>(null);
  const [kedaluwarsa, setKedaluwarsa] = useState(false);

  // Fokus pindah ke judul setiap langkah baru: pembaca layar mengumumkannya, Tab mulai dari atas.
  const tahap = alur.tahap;
  useEffect(() => {
    judulRef.current?.focus();
  }, [tahap, judulRef]);

  const normal = normalisasiKode('totp', kode);

  const mulai = async (event: FormEvent) => {
    event.preventDefault();
    if (mengirim || password === '') return;
    setMengirim(true);
    setGalat(null);
    try {
      const hasil = await client.mulaiDaftarMfaMandiri({ password });
      setPassword('');
      setKode('');
      setKedaluwarsa(false);
      onQr(hasil.otpauth_uri, hasil.rahasia_base32, hasil.kedaluwarsa_at);
    } catch (error) {
      if (error instanceof ApiError && error.status === 409) {
        onKeadaanBerubah();
        return;
      }
      // Kata sandi tidak ditahan setelah percobaan gagal: diketik ulang.
      setPassword('');
      setGalat(error);
    } finally {
      setMengirim(false);
    }
  };

  const konfirmasi = async (event: FormEvent) => {
    event.preventDefault();
    if (mengirim || !kodeLengkap('totp', normal)) return;
    setMengirim(true);
    setGalat(null);
    try {
      const hasil = await client.konfirmasiDaftarMfaMandiri({ kode_totp: normal });
      setKode('');
      onPemulihan(hasil.kode_pemulihan);
    } catch (error) {
      if (error instanceof ApiError && error.status === 409) {
        // Pendaftaran kedaluwarsa atau sudah tidak ada: rahasia dibuang, mulai dari kata sandi lagi.
        setKode('');
        setGalat(error);
        setKedaluwarsa(true);
        onMulaiLagi();
      } else {
        setGalat(error);
      }
    } finally {
      setMengirim(false);
    }
  };

  // Pendaftaran tertunda kedaluwarsa di server (TTL 10 menit): rahasia dibuang dari layar tanpa
  // menunggu 409. Jam klien hanya menentukan kapan layar menyerah; server tetap penentu, jadi
  // jam yang melenceng hanya menggeser kapan ajakan mulai lagi muncul.
  const kedaluwarsaAt = alur.tahap === 'qr' ? alur.kedaluwarsaAt : null;
  useEffect(() => {
    if (kedaluwarsaAt === null) return;
    const batas = Date.parse(kedaluwarsaAt);
    if (Number.isNaN(batas)) return;
    const habis = () => {
      setKode('');
      setGalat(new ApiError(409, null));
      setKedaluwarsa(true);
      onMulaiLagi();
    };
    // Batas yang sudah lewat saat QR baru tampil berarti jam klien melenceng (pendaftaran baru
    // dibuat): timer dilewati dan 409 dari server yang menentukan.
    const sisa = batas - Date.now();
    if (sisa <= 0) return;
    // setTimeout menyimpan penundaan 32-bit; TTL nyata jauh di bawahnya.
    const timer = setTimeout(habis, Math.min(sisa, 2_147_483_647));
    return () => clearTimeout(timer);
  }, [kedaluwarsaAt, onMulaiLagi]);

  const langkah: 1 | 2 | 3 = tahap === 'sandi' ? 1 : tahap === 'qr' ? 2 : 3;
  const judul =
    tahap === 'sandi'
      ? t('keamanan.password.title')
      : tahap === 'qr'
        ? t('auth.mfa.qr.title')
        : t(
            alur.tahap === 'pemulihan' && alur.asal === 'ganti'
              ? 'keamanan.regenerate.recovery_title'
              : 'auth.mfa.recovery.title',
          );

  return (
    <Card variant="container" className="flex w-full max-w-[560px] flex-col gap-4 p-6">
      {alur.tahap === 'pemulihan' && alur.asal === 'ganti' ? null : (
        <>
          <EnrollmentStepper current={langkah} />
          <p className="typescale-label-medium text-on-surface-variant">
            {t('auth.mfa.steps.counter', { current: langkah, total: 3 })}
          </p>
        </>
      )}
      <h2
        ref={judulRef}
        tabIndex={-1}
        className="typescale-title-large m3-focus rounded-small text-brand-navy outline-none"
      >
        {judul}
      </h2>

      {alur.tahap === 'sandi' ? (
        <form noValidate onSubmit={(e) => void mulai(e)} className="flex flex-col gap-4">
          <p className="typescale-body-medium text-on-surface-variant">
            {t('keamanan.password.subtitle')}
          </p>
          {kedaluwarsa ? <MfaGalat error={galat} konteks="konfirmasi" /> : null}
          <TextField
            label={t('login.page.password')}
            type="password"
            autoComplete="current-password"
            value={password}
            isDisabled={mengirim}
            onChange={setPassword}
          />
          {kedaluwarsa ? null : <MfaGalat error={galat} />}
          <div className="flex flex-col gap-2 min-[480px]:flex-row min-[480px]:justify-end">
            <Button
              variant="text"
              className="w-full min-[480px]:w-auto"
              isDisabled={mengirim}
              onPress={onBatal}
            >
              {t('keamanan.action.cancel')}
            </Button>
            <Button
              type="submit"
              className="w-full min-[480px]:w-auto"
              isDisabled={mengirim || password === ''}
            >
              {mengirim ? t('keamanan.password.sending') : t('keamanan.password.next')}
            </Button>
          </div>
        </form>
      ) : null}

      {alur.tahap === 'qr' ? (
        <>
          <p className="typescale-body-medium text-on-surface-variant">
            {t('auth.mfa.qr.subtitle')}
          </p>
          <MfaQrPanel
            otpauthUri={alur.uri}
            setupKey={alur.kunci}
            account={akun}
            kedaluwarsaAt={alur.kedaluwarsaAt}
            onNotify={onNotify}
          />
          <form noValidate onSubmit={(e) => void konfirmasi(e)} className="flex flex-col gap-4">
            <KodeMfaField
              jenis="totp"
              value={kode}
              onChange={setKode}
              isDisabled={mengirim}
              label={t('auth.mfa.qr.code_label')}
            />
            <p className="typescale-body-small text-on-surface-variant">
              {t('auth.mfa.qr.code_help')}
            </p>
            <MfaGalat error={galat} konteks="konfirmasi" />
            <div className="flex flex-col gap-2 min-[480px]:flex-row min-[480px]:justify-end">
              <Button
                variant="text"
                className="w-full min-[480px]:w-auto"
                isDisabled={mengirim}
                onPress={onBatal}
              >
                {t('keamanan.action.cancel')}
              </Button>
              <Button
                type="submit"
                className="w-full min-[480px]:w-auto"
                isDisabled={mengirim || !kodeLengkap('totp', normal)}
              >
                {mengirim ? t('auth.mfa.code.verifying') : t('auth.mfa.qr.confirm')}
              </Button>
            </div>
          </form>
        </>
      ) : null}

      {alur.tahap === 'pemulihan' ? (
        <>
          <p className="typescale-body-medium text-on-surface-variant">
            {t('auth.mfa.recovery.subtitle')}
          </p>
          <RecoveryCodesPanel
            codes={alur.kode}
            account={akun}
            onNotify={onNotify}
            onSelesai={onSelesai}
          />
        </>
      ) : null}
    </Card>
  );
}
