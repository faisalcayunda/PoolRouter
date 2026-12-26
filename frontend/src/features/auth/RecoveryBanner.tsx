import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-aria-components';
import { Button } from '../../components/m3/Button';
import { InlineAlert } from '../../components/m3/InlineAlert';
import type { SesiState } from './useSesi';

/** Penanda sesi-browser: login barusan memakai kode pemulihan (AC-32), dipasang oleh `MfaFlow`. */
export const KUNCI_LOGIN_PEMULIHAN = 'pr_recovery_login';

/** Sisa kode pada atau di bawah angka ini memunculkan peringatan di setiap muat shell. */
const AMBANG_SISA = 3;

export function tandaiLoginPemulihan() {
  try {
    sessionStorage.setItem(KUNCI_LOGIN_PEMULIHAN, '1');
  } catch {
    /* storage tidak tersedia: banner info saja yang hilang */
  }
}

function bacaPenanda(): boolean {
  try {
    return sessionStorage.getItem(KUNCI_LOGIN_PEMULIHAN) === '1';
  } catch {
    return false;
  }
}

/**
 * Tautan bergaya tombol teks ke layar yang membuat kode pemulihan baru. Warna label mengikuti nada
 * banner (`on-*-container`): biru aksen di atas wadah amber atau merah gagal kontras (axe).
 */
function TautanKodeBaru({ nada }: { nada: 'warning' | 'error' }) {
  const { t } = useTranslation();
  return (
    <Link
      href="/keamanan"
      className={`typescale-label-large m3-focus m3-link-target inline-flex items-center rounded-medium px-3 py-2 underline underline-offset-2 ${
        nada === 'warning' ? 'text-on-warning-container' : 'text-on-error-container'
      }`}
    >
      {t('recovery.new_codes')}
    </Link>
  );
}

export interface RecoveryBannerProps {
  sesi: Pick<SesiState, 'me' | 'memuat' | 'galat'>;
}

/**
 * Banner sisa kode pemulihan MFA di shell (AC-32), datanya `GET /auth/me` `mfa.sisa_kode_pemulihan`.
 * - sisa 0: error, tanpa tombol tutup;
 * - sisa 1-3: peringatan di setiap muat shell, "Tutup" hanya menyembunyikan di sesi ini;
 * - sisa > 3: info satu kali setelah login pakai kode pemulihan;
 * - memuat, galat, atau akun tanpa TOTP aktif: tidak tampil. MFA opsional (ADR-0011), jadi yang
 *   menentukan adalah `aktif`; "Buat kode baru" membawa ke `/keamanan`.
 */
export function RecoveryBanner({ sesi }: RecoveryBannerProps) {
  const { t } = useTranslation();
  const [ditutup, setDitutup] = useState(false);
  const [infoTampil] = useState(bacaPenanda);

  const mfa = sesi.me?.mfa;
  const aktif = !sesi.memuat && !sesi.galat && mfa?.aktif === true;

  // Info hanya sekali: penanda dihapus begitu shell sempat memuat data MFA.
  useEffect(() => {
    if (aktif && infoTampil) sessionStorage.removeItem(KUNCI_LOGIN_PEMULIHAN);
  }, [aktif, infoTampil]);

  if (!aktif || !mfa) return null;
  const sisa = mfa.sisa_kode_pemulihan;

  if (sisa > AMBANG_SISA) {
    return infoTampil ? (
      <InlineAlert tone="info" live="polite">
        {t('recovery.info')}
      </InlineAlert>
    ) : null;
  }
  if (sisa === 0) {
    return (
      <InlineAlert tone="error" live="assertive" action={<TautanKodeBaru nada="error" />}>
        {t('recovery.error')}
      </InlineAlert>
    );
  }
  if (ditutup) return null;
  return (
    <InlineAlert
      tone="warning"
      live="polite"
      action={
        <>
          <TautanKodeBaru nada="warning" />
          <Button
            variant="text"
            className="text-on-warning-container! hovered:text-on-warning-container! data-[pressed]:text-on-warning-container!"
            onPress={() => setDitutup(true)}
          >
            {t('common.close')}
          </Button>
        </>
      }
    >
      {t('recovery.warning', { n: sisa })}
    </InlineAlert>
  );
}
