import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ApiError, type ApiClient } from '../../api/client';
import { TungguCoba } from './MfaGalat';
import { MfaCodeScreen } from './MfaCodeScreen';
import { tandaiLoginPemulihan } from './RecoveryBanner';

type Galat = 'invalid' | 'throttled' | 'network' | 'bad_request';

interface Props {
  client: ApiClient;
  username: string;
  /** Sesi sudah terbit: pemanggil melakukan navigasi penuh. */
  onSelesai: () => void;
  /** Kembali ke form kata sandi. */
  onKembali: () => void;
}

/**
 * Langkah kedua login untuk akun ber-TOTP (AC-29, ADR-0011): kode authenticator atau kode
 * pemulihan. Pendaftaran TOTP tidak lagi terjadi di login; ia ada di `/keamanan` setelah masuk.
 */
export function MfaFlow({ client, username, onSelesai, onKembali }: Props): ReactNode {
  const { t } = useTranslation();
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<Galat | null>(null);
  // Hanya `Retry-After` server yang membuat kalimat tunggu spesifik (sama seperti langkah kata sandi).
  const [tungguDetik, setTungguDetik] = useState<number | null>(null);

  /** Satu pintu untuk setiap panggilan: kunci ganda kirim, petakan galat, jangan bocorkan isinya. */
  const kirimKode = async (kode: string) => {
    if (mengirim) return;
    setMengirim(true);
    setGalat(null);
    setTungguDetik(null);
    try {
      // Panjang 6 = TOTP; selain itu kode pemulihan (MfaCodeScreen sudah menormalkan).
      const totp = /^\d{6}$/.test(kode);
      await client.verifikasiMfa(totp ? { kode } : { kode_pemulihan: kode });
      // AC-32: login lewat kode pemulihan memicu banner info satu kali di shell.
      if (!totp) tandaiLoginPemulihan();
      onSelesai();
    } catch (error) {
      if (error instanceof ApiError) {
        if (error.status === 401 || error.status === 422) setGalat('invalid');
        else if (error.status === 400 || error.status === 415) setGalat('bad_request');
        else if (error.status === 429) {
          setGalat('throttled');
          setTungguDetik(error.retryAfterDetik);
        } else setGalat('network');
      } else {
        setGalat('network');
      }
    } finally {
      setMengirim(false);
    }
  };

  return (
    <main id="main-content" tabIndex={-1} className="outline-none">
      <MfaCodeScreen
        username={username}
        loading={mengirim}
        error={
          galat === 'throttled' ? (
            <TungguCoba detik={tungguDetik} umum={t('auth.mfa.error.throttled')} />
          ) : galat ? (
            t(`auth.mfa.error.${galat}`)
          ) : null
        }
        onSubmit={kirimKode}
        onBack={onKembali}
      />
    </main>
  );
}
