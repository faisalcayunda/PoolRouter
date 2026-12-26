import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from 'react';
import { useTranslation } from 'react-i18next';
import { ApiError, type ApiClient } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { badanKode, kodeLengkap, normalisasiKode, type JenisKode } from './kodeMfa';
import { KodeMfaField } from './KodeMfaField';
import { MfaGalat } from './MfaGalat';
import { ME_BERUBAH_EVENT } from './useSesi';

/**
 * Operasi yang dijawab 403 `mfa_diperlukan` bagi pengguna ber-TOTP tanpa verifikasi dalam 15 menit
 * terakhir (ADR-0011). Daftar ini mengikuti nama operasi di klien; operasi lain tidak pernah dicoba
 * ulang oleh hook ini.
 */
export const OPERASI_MFA_SEGAR = [
  'cariLogNik',
  'bukaPayload',
  'eksporLog',
  // Restore arsip: hanya permintaan yang minta stempel segar; daftar statusnya tidak.
  'createArsipRestore',
  'createCredential',
  'aktifkanCredential',
  'putSecret',
  'deleteSecret',
  // Override secret per akun (ADR-0014 D11 butir 5): nilai write-only, step-up ADR-0011.
  'putUpstreamPoolSecret',
  'deleteUpstreamPoolSecret',
  'rotateWebhookSecret',
  // Alamat webhook menentukan ke mana semua pengiriman bertanda tangan (dengan NIK) dikirim.
  'putWebhookConfig',
  'putWebhookAllowlistEntry',
  'deleteWebhookAllowlistEntry',
  'createProvider',
  'updateProvider',
  'createEndpoint',
  'updateEndpoint',
  'setClientEndpoints',
  // Menautkan SSO: identitas IdP yang tertaut melewati langkah kode lewat `POOLROUTER_OIDC_MFA_CLAIM`.
  'tautkanSso',
  // Kelola pengguna (platform admin): setiap tulis menjawab 403 `mfa_diperlukan` bila perlu.
  'createUser',
  'resetUserPassword',
  'grantUserRole',
  'revokeUserRole',
  'nonaktifkanUser',
  'aktifkanUser',
  'resetUserMfa',
  'unlinkUserSso',
] as const;

type Fn = (...args: unknown[]) => Promise<unknown>;

/** Tanda pada klien hasil hook: membungkus klien yang sudah terbungkus dikembalikan apa adanya. */
const TANDA_SEGAR = Symbol('pr.mfa-segar');

function sudahTerbungkus(klien: ApiClient): boolean {
  return (klien as unknown as Record<symbol, unknown>)[TANDA_SEGAR] === true;
}

function butuhMfaSegar(error: unknown): boolean {
  return error instanceof ApiError && error.status === 403 && error.code === 'mfa_required';
}

/**
 * Step-up MFA untuk layar yang memanggil operasi sensitif. `client` hasil hook membungkus operasi di
 * atas: 403 `mfa_diperlukan` membuka dialog kode, `verifikasiMfaSesi` dipanggil, lalu permintaan
 * asli diulang SATU kali. Pengulangan kedua yang gagal (apa pun galatnya) dilempar apa adanya;
 * membatalkan dialog melempar 403 aslinya. Render `dialogMfa` sekali di layar yang memakai hook ini.
 *
 * Idempoten: klien yang sudah terbungkus (layar meneruskan `client` hasil hook ke anak yang juga
 * memakai hook) dikembalikan apa adanya dan `dialogMfa` kosong. Pembungkusan ganda membuat dialog
 * kedua terbuka saat dialog pertama dibatalkan.
 */
export function useMfaSegar(base: ApiClient): { client: ApiClient; dialogMfa: ReactNode } {
  const [terbuka, setTerbuka] = useState(false);
  // Satu dialog dipakai bersama bila dua permintaan menabrak 403 bersamaan.
  const menunggu = useRef<{ janji: Promise<boolean>; selesai: (ok: boolean) => void } | null>(null);

  const minta = useCallback((): Promise<boolean> => {
    if (menunggu.current) return menunggu.current.janji;
    let selesai: (ok: boolean) => void = () => undefined;
    const janji = new Promise<boolean>((resolve) => {
      selesai = resolve;
    });
    menunggu.current = { janji, selesai };
    setTerbuka(true);
    return janji;
  }, []);

  const tutup = useCallback((ok: boolean) => {
    menunggu.current?.selesai(ok);
    menunggu.current = null;
    setTerbuka(false);
  }, []);

  // Layar hilang saat dialog terbuka: permintaan yang menunggu dilepas sebagai batal.
  useEffect(
    () => () => {
      menunggu.current?.selesai(false);
      menunggu.current = null;
    },
    [],
  );

  const sudah = sudahTerbungkus(base);
  const client = useMemo(() => {
    if (sudah) return base;
    const bungkus: Record<string | symbol, unknown> = { ...base, [TANDA_SEGAR]: true };
    for (const nama of OPERASI_MFA_SEGAR) {
      const asli = (base as unknown as Record<string, unknown>)[nama];
      if (typeof asli !== 'function') continue;
      const fn = asli as Fn;
      bungkus[nama] = async (...args: unknown[]) => {
        try {
          return await fn(...args);
        } catch (error) {
          if (!butuhMfaSegar(error)) throw error;
          if (!(await minta())) throw error;
          // Satu kali saja: galat kedua, termasuk 403 `mfa_diperlukan` lagi, sampai ke layar.
          return await fn(...args);
        }
      };
    }
    return bungkus as unknown as ApiClient;
  }, [base, minta, sudah]);

  const dialogMfa = terbuka && !sudah ? <StepUpDialog client={base} onSelesai={tutup} /> : null;
  return { client, dialogMfa };
}

/** Dialog kode TOTP atau kode pemulihan untuk `verifikasiMfaSesi`. Tidak ada kata sandi di sini. */
export function StepUpDialog({
  client,
  onSelesai,
}: {
  client: ApiClient;
  onSelesai: (ok: boolean) => void;
}): ReactNode {
  const { t } = useTranslation();
  const [jenis, setJenis] = useState<JenisKode>('totp');
  const [kode, setKode] = useState('');
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<unknown>(null);
  const normal = normalisasiKode(jenis, kode);
  const siap = kodeLengkap(jenis, normal);

  const kirim = async (event?: FormEvent) => {
    event?.preventDefault();
    // Dialog dirender di dalam form layar (provider, endpoint): submit tidak boleh naik ke sana.
    event?.stopPropagation();
    if (mengirim || !siap) return;
    setMengirim(true);
    setGalat(null);
    try {
      await client.verifikasiMfaSesi(badanKode(jenis, normal));
      // Kode pemulihan terpakai mengubah sisa kode: shell membaca ulang identitas.
      if (jenis === 'pemulihan') window.dispatchEvent(new Event(ME_BERUBAH_EVENT));
      onSelesai(true);
    } catch (error) {
      setGalat(error);
      setMengirim(false);
    }
  };

  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open && !mengirim) onSelesai(false);
      }}
      title={t('stepup.title')}
      description={t('stepup.body')}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" isDisabled={mengirim} onPress={() => onSelesai(false)}>
            {t('keamanan.action.cancel')}
          </Button>
          <Button isDisabled={mengirim || !siap} onPress={() => void kirim()}>
            {mengirim ? t('stepup.sending') : t('stepup.submit')}
          </Button>
        </>
      }
    >
      <form noValidate onSubmit={(e) => void kirim(e)} className="flex flex-col gap-4 pt-4 pb-2">
        <KodeMfaField
          jenis={jenis}
          value={kode}
          onChange={setKode}
          onJenisChange={setJenis}
          isDisabled={mengirim}
        />
        <MfaGalat error={galat} konteks="stepup" />
      </form>
    </Dialog>
  );
}
