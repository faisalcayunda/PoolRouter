import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { PenggunaAdmin } from '../../api/client';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { enumLabel } from '../../i18n/enums';
import { useFormatter } from '../../i18n/useFormatter';

/** Label peran; peran berbatas waktu menyebut tanggal berakhirnya. */
export function PeranLabel({ peran }: { peran: PenggunaAdmin['peran'][number] }): ReactNode {
  const { i18n, t } = useTranslation();
  const fmt = useFormatter();
  const nama = enumLabel(i18n, 'peran', peran.peran);
  return (
    <StatusLabel tone={peran.peran === 'platform_admin' ? 'info' : 'neutral'} icon={null}>
      {peran.berlaku_sampai
        ? t('pengguna.peran.sampai', { peran: nama, tanggal: fmt.tanggal(peran.berlaku_sampai) })
        : nama}
    </StatusLabel>
  );
}

export function MfaLabel({ status }: { status: PenggunaAdmin['mfa']['status'] }): ReactNode {
  const { t } = useTranslation();
  const tone = status === 'aktif' ? 'success' : status === 'tertunda' ? 'warning' : 'neutral';
  return <StatusLabel tone={tone}>{t(`pengguna.mfa.${status}`)}</StatusLabel>;
}

export function StatusAkunLabel({ aktif }: { aktif: boolean }): ReactNode {
  const { t } = useTranslation();
  return (
    <StatusLabel tone={aktif ? 'success' : 'neutral'}>
      {aktif ? t('common.state.active') : t('pengguna.status.nonaktif')}
    </StatusLabel>
  );
}

export function SsoLabel({ tertaut }: { tertaut: boolean }): ReactNode {
  const { t } = useTranslation();
  return (
    <StatusLabel tone={tertaut ? 'success' : 'neutral'}>
      {t(tertaut ? 'keamanan.sso.tertaut' : 'keamanan.sso.belum_tertaut')}
    </StatusLabel>
  );
}

export function SandiSementaraLabel(): ReactNode {
  const { t } = useTranslation();
  return <StatusLabel tone="warning">{t('pengguna.sandi_sementara.label')}</StatusLabel>;
}
