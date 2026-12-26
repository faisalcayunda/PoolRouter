import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ApiError, type ApiClient } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { TextField } from '../../components/m3/TextField';
import { pesanGalatPengguna } from '../pengguna/galat';
import { fieldDari } from '../../api/galat';

function fieldGalat(error: unknown, field: string): boolean {
  return (
    error instanceof ApiError &&
    error.status === 422 &&
    (error.problem?.errors ?? []).some(
      (e) => fieldDari(e).replace(/^\/+/, '').split('/').pop() === field,
    )
  );
}

/**
 * Form ganti kata sandi sendiri (`gantiPasswordMandiri`): kata sandi lama, baru, dan ulangi baru.
 * Dipakai di kartu Keamanan dan di layar ganti kata sandi wajib. Kata sandi tidak disimpan setelah
 * percobaan: berhasil atau gagal, isiannya dikosongkan.
 */
export function GantiPasswordForm({
  client,
  onSelesai,
}: {
  client: ApiClient;
  onSelesai: () => void;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const [lama, setLama] = useState('');
  const [baru, setBaru] = useState('');
  const [ulang, setUlang] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<unknown>(null);

  const tidakSama = baru !== ulang;
  const lengkap = lama !== '' && baru !== '' && ulang !== '';

  async function kirim(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (mengirim || !lengkap || tidakSama) return;
    setMengirim(true);
    setGalat(null);
    try {
      await client.gantiPasswordMandiri({ password_lama: lama, password_baru: baru });
      setLama('');
      setBaru('');
      setUlang('');
      setAttempted(false);
      onSelesai();
    } catch (error) {
      // Kata sandi baru tidak ditahan; yang lama tetap hanya bila aturan kata sandi baru yang menolak.
      if (!(error instanceof ApiError && error.status === 422)) setLama('');
      setBaru('');
      setUlang('');
      setGalat(error);
    } finally {
      setMengirim(false);
    }
  }

  const pesan = galat === null ? null : pesanGalatPengguna(t, i18n, galat);
  // Galat 422 pada kata sandi baru menempel di fieldnya; lainnya (kata sandi lama salah, 429, 503) di alert.
  const barinya = fieldGalat(galat, 'password_baru');

  return (
    <form noValidate onSubmit={(e) => void kirim(e)} className="flex max-w-[448px] flex-col gap-4">
      {pesan && !barinya ? (
        <InlineAlert tone="error" live="assertive">
          {pesan}
        </InlineAlert>
      ) : null}
      <TextField
        label={t('keamanan.ganti_sandi.lama')}
        type="password"
        autoComplete="current-password"
        value={lama}
        onChange={setLama}
        isDisabled={mengirim}
        isRequired
      />
      <TextField
        label={t('keamanan.ganti_sandi.baru')}
        description={t('keamanan.ganti_sandi.baru_help')}
        type="password"
        autoComplete="new-password"
        value={baru}
        onChange={setBaru}
        isDisabled={mengirim}
        isRequired
        isInvalid={barinya}
        errorMessage={barinya ? pesan : null}
      />
      <TextField
        label={t('keamanan.ganti_sandi.ulang')}
        type="password"
        autoComplete="new-password"
        value={ulang}
        onChange={setUlang}
        isDisabled={mengirim}
        isRequired
        isInvalid={attempted && tidakSama}
        errorMessage={attempted && tidakSama ? t('keamanan.ganti_sandi.tidak_sama') : null}
      />
      <div className="flex">
        <Button type="submit" isDisabled={mengirim}>
          {mengirim ? t('keamanan.ganti_sandi.sending') : t('keamanan.ganti_sandi.submit')}
        </Button>
      </div>
    </form>
  );
}
