import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { ApiClient } from '../../api/client';
import { Card } from '../../components/m3/Card';
import { GantiPasswordForm } from './GantiPasswordForm';

/** Kartu "Ganti kata sandi" di `/keamanan`: berlaku untuk semua peran. */
export function GantiPasswordCard({
  client,
  onSelesai,
}: {
  client: ApiClient;
  onSelesai: () => void;
}): ReactNode {
  const { t } = useTranslation();
  return (
    <Card variant="container" className="flex flex-col gap-4 p-6">
      <h2 className="typescale-title-large text-brand-navy">{t('keamanan.ganti_sandi.heading')}</h2>
      <p className="typescale-body-medium text-on-surface-variant">
        {t('keamanan.ganti_sandi.hint')}
      </p>
      <GantiPasswordForm client={client} onSelesai={onSelesai} />
    </Card>
  );
}
