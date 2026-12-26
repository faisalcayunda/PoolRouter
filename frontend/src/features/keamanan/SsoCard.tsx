import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { StatusLabel } from '../../components/m3/StatusLabel';
import type { AksiSso } from './SsoKonfirmasiDialog';

export const ID_SSO_TAUTKAN = 'keamanan-sso-tautkan';
export const ID_SSO_LEPAS = 'keamanan-sso-lepas';

/** Kartu SSO di `/keamanan`: status tautan dan dua aksi; kata sandi diminta di dialog. */
export function SsoCard({
  tertaut,
  onAksi,
}: {
  tertaut: boolean;
  onAksi: (aksi: AksiSso) => void;
}): ReactNode {
  const { t } = useTranslation();
  return (
    <Card variant="container" className="flex flex-col gap-4 p-6">
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <h2 className="typescale-title-large text-brand-navy">{t('keamanan.sso.heading')}</h2>
        <StatusLabel tone={tertaut ? 'success' : 'neutral'}>
          {t(tertaut ? 'keamanan.sso.tertaut' : 'keamanan.sso.belum_tertaut')}
        </StatusLabel>
      </div>
      <p className="typescale-body-medium text-on-surface-variant">
        {t(tertaut ? 'keamanan.sso.tertaut_hint' : 'keamanan.sso.belum_hint')}
      </p>
      <div className="flex flex-col gap-2 min-[480px]:flex-row min-[480px]:flex-wrap">
        {tertaut ? (
          <Button
            id={ID_SSO_LEPAS}
            variant="outlined"
            destructive
            className="w-full min-[480px]:w-auto"
            onPress={() => onAksi('lepas')}
          >
            {t('keamanan.sso.lepas')}
          </Button>
        ) : (
          <Button
            id={ID_SSO_TAUTKAN}
            className="w-full min-[480px]:w-auto"
            onPress={() => onAksi('tautkan')}
          >
            {t('keamanan.sso.tautkan')}
          </Button>
        )}
      </div>
    </Card>
  );
}
