import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { ApiClient } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { GantiPasswordForm } from '../keamanan/GantiPasswordForm';
import { AuthCard } from './AuthShell';
import { ME_BERUBAH_EVENT } from './useSesi';

/**
 * Layar tunggal untuk akun yang masih memegang kata sandi sementara (`Me.ganti_password_wajib`):
 * hanya form ganti kata sandi dan Keluar, karena operasi lain dijawab 403 `ganti_password_diperlukan`.
 * Setelah 204 shell membaca ulang `me` dan membuka layar yang diminta.
 */
export function GantiPasswordWajibScreen({
  client,
  onKeluar,
}: {
  client: ApiClient;
  onKeluar: () => void;
}): ReactNode {
  const { t } = useTranslation();
  return (
    <AuthCard title={t('auth.ganti_wajib.title')} description={t('auth.ganti_wajib.body')}>
      <GantiPasswordForm
        client={client}
        onSelesai={() => window.dispatchEvent(new Event(ME_BERUBAH_EVENT))}
      />
      <div className="flex">
        <Button variant="text" className="auth-tekan" onPress={onKeluar}>
          {t('auth.ganti_wajib.keluar')}
        </Button>
      </div>
    </AuthCard>
  );
}
