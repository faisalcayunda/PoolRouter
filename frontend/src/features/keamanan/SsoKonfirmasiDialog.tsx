import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ApiError, type ApiClient } from '../../api/client';
import { keadaanDari } from '../../api/galat';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { TextField } from '../../components/m3/TextField';
import { MfaGalat } from '../auth/MfaGalat';
import { useMfaSegar } from '../auth/useMfaSegar';

export type AksiSso = 'tautkan' | 'lepas';

interface Props {
  aksi: AksiSso;
  client: ApiClient;
  onClose: () => void;
  /** Hanya `lepas`: tautan sudah dilepas. `tautkan` berakhir dengan navigasi ke IdP. */
  onDilepas: () => void;
  /** 409 yang berarti data layar sudah usang (sudah_tertaut, tidak_tertaut): pemanggil membaca ulang `me`. */
  onKeadaanBerubah: () => void;
}

const KODE_409 = ['sso_tidak_aktif', 'sudah_tertaut', 'tidak_tertaut', 'kata_sandi_dimatikan'];

/**
 * Dialog kata sandi untuk menautkan atau melepas akun SSO sendiri (pola yang sama dengan
 * `MfaKonfirmasiDialog`). Kata sandi hilang bersama dialog dan dikosongkan setelah percobaan gagal.
 */
export function SsoKonfirmasiDialog({
  aksi,
  client: clientProp,
  onClose,
  onDilepas,
  onKeadaanBerubah,
}: Props): ReactNode {
  const { t } = useTranslation();
  // Pengguna ber-TOTP tanpa verifikasi segar dijawab 403 `mfa_diperlukan` pada `tautkanSso`: dialog
  // kode membuka di atas dialog ini dan permintaan diulang dengan kata sandi yang sama.
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const lepas = aksi === 'lepas';
  const [password, setPassword] = useState('');
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<unknown>(null);

  const kirim = async (event?: FormEvent) => {
    event?.preventDefault();
    if (mengirim || password === '') return;
    setMengirim(true);
    setGalat(null);
    try {
      if (lepas) {
        await client.lepasSso({ password });
        onDilepas();
        return;
      }
      const { url } = await client.tautkanSso({ password });
      // Tetap `mengirim` sampai halaman berpindah, supaya tidak ada kirim ganda.
      window.location.assign(url);
    } catch (error) {
      if (
        error instanceof ApiError &&
        error.status === 409 &&
        (keadaanDari(error.problem) === 'sudah_tertaut' ||
          keadaanDari(error.problem) === 'tidak_tertaut')
      ) {
        onKeadaanBerubah();
      }
      setPassword('');
      setGalat(error);
      setMengirim(false);
    }
  };

  const detail409 =
    galat instanceof ApiError && galat.status === 409 ? keadaanDari(galat.problem) : null;
  const pesan409 = detail409 && KODE_409.includes(detail409) ? detail409 : null;

  return (
    <>
      {dialogMfa}
      <Dialog
        isOpen
        onOpenChange={(open) => {
          if (!open && !mengirim) onClose();
        }}
        role={lepas ? 'alertdialog' : 'dialog'}
        title={t(lepas ? 'keamanan.sso.lepas_title' : 'keamanan.sso.tautkan_title')}
        description={t(lepas ? 'keamanan.sso.lepas_body' : 'keamanan.sso.tautkan_body')}
        closeLabel={t('common.close')}
        scrollLabel={t('common.dialog_body')}
        footer={
          <>
            <Button variant="text" isDisabled={mengirim} onPress={onClose}>
              {t('keamanan.action.cancel')}
            </Button>
            <Button
              destructive={lepas}
              isDisabled={mengirim || password === ''}
              onPress={() => void kirim()}
            >
              {mengirim
                ? t('keamanan.confirm.sending')
                : t(lepas ? 'keamanan.sso.lepas_submit' : 'keamanan.sso.tautkan_submit')}
            </Button>
          </>
        }
      >
        <form noValidate onSubmit={(e) => void kirim(e)} className="flex flex-col gap-4 pt-4 pb-2">
          <TextField
            label={t('login.page.password')}
            type="password"
            autoComplete="current-password"
            value={password}
            isDisabled={mengirim}
            onChange={setPassword}
          />
          {pesan409 ? (
            <InlineAlert tone="error" live="assertive">
              {t(`keamanan.sso.error.${pesan409 as 'sso_tidak_aktif'}`)}
            </InlineAlert>
          ) : (
            <MfaGalat error={galat} />
          )}
          <button type="submit" hidden />
        </form>
      </Dialog>
    </>
  );
}
