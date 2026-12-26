import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { QRCodeSVG } from 'qrcode.react';
import { IconButton } from '../../components/m3/IconButton';
import { useFormatter } from '../../i18n/useFormatter';
import { Icon, icons } from '../../icons';

export interface MfaQrPanelProps {
  otpauthUri: string;
  setupKey: string;
  account: string;
  issuer?: string;
  /** Batas waktu pendaftaran dari server (`kedaluwarsa_at`); jam klien tidak dipakai menghitung mundur. */
  kedaluwarsaAt?: string;
  /** Pemilik layar memegang satu antrean Snackbar; panel hanya melapor. */
  onNotify: (message: string) => void;
}

/** Sisi QR minimal 192 px (spesifikasi ADR-0011): cukup besar untuk dipindai dari layar di meja. */
export const UKURAN_QR = 192;

/**
 * QR pendaftaran TOTP dan kunci manual. Rahasia hanya hidup di props pemanggil: tidak masuk
 * `aria-label`, Snackbar, storage atau URL (AC-31). Tidak ada hitung mundur kode: jam klien melenceng.
 */
export function MfaQrPanel({
  otpauthUri,
  setupKey,
  account,
  issuer = 'PoolRouter',
  kedaluwarsaAt,
  onNotify,
}: MfaQrPanelProps): ReactNode {
  const { t } = useTranslation();
  const fmt = useFormatter();

  const polos = setupKey.replace(/\s+/g, '');
  const dikelompokkan = polos.match(/.{1,4}/g)?.join(' ') ?? setupKey;

  const salin = async () => {
    try {
      await navigator.clipboard.writeText(polos);
      onNotify(t('auth.mfa.qr.copied_setup'));
    } catch {
      onNotify(t('auth.mfa.qr.copy_failed'));
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div
        role="img"
        aria-label={t('auth.mfa.qr.qr_aria')}
        className="mx-auto flex items-center justify-center rounded-medium border border-outline-variant bg-surface-container-lowest p-3"
      >
        {otpauthUri ? (
          <QRCodeSVG
            value={otpauthUri}
            size={UKURAN_QR}
            // Pembungkus role="img" sudah bernama; svg di dalamnya dekoratif (axe svg-img-alt).
            role="presentation"
            aria-hidden="true"
            marginSize={4}
            fgColor="var(--md-sys-color-on-surface)"
            bgColor="var(--md-sys-color-surface-container-lowest)"
          />
        ) : null}
      </div>

      <div className="flex flex-col gap-2">
        <p className="typescale-body-small text-on-surface-variant">
          {t('auth.mfa.qr.manual_hint')}
        </p>
        <div className="flex items-center gap-2 rounded-medium border border-outline-variant bg-surface-container-low py-2 pr-1 pl-3">
          <code className="typescale-body-medium min-w-0 flex-1 font-code! tracking-wider break-words text-on-surface">
            {dikelompokkan}
          </code>
          <IconButton
            aria-label={t('common.action.copy')}
            variant="standard"
            onPress={() => void salin()}
          >
            <Icon icon={icons.contentCopy} />
          </IconButton>
        </div>
        <p className="typescale-body-small text-on-surface-variant">
          {t('auth.mfa.qr.account', { account, issuer })}
        </p>
        <p className="typescale-body-small text-on-surface-variant">
          {t('auth.mfa.qr.rotate_hint')}
        </p>
        {kedaluwarsaAt ? (
          <p className="typescale-body-small text-on-surface-variant">
            {t('auth.mfa.qr.deadline', { waktu: fmt.tanggalWaktu(kedaluwarsaAt) })}
          </p>
        ) : null}
      </div>
    </div>
  );
}
