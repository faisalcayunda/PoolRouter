import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { ApiError, type ApiClient, type MfaKonfirmasi } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { TextField } from '../../components/m3/TextField';
import { badanKode, kodeLengkap, normalisasiKode, type JenisKode } from '../auth/kodeMfa';
import { KodeMfaField } from '../auth/KodeMfaField';
import { MfaGalat } from '../auth/MfaGalat';

export type AksiKonfirmasi = 'nonaktifkan' | 'ganti';

interface Props {
  aksi: AksiKonfirmasi;
  client: ApiClient;
  onClose: () => void;
  /** `nonaktifkan` selesai tanpa isi; `ganti` mengembalikan 10 kode baru yang hanya hidup di pemanggil. */
  onBerhasil: (hasil: MfaKonfirmasi | null) => void;
  /** 409: keadaan MFA sudah berubah; pemanggil menutup dialog dan memuat ulang data. */
  onKeadaanBerubah: () => void;
}

/**
 * Dialog kata sandi ditambah kode untuk dua aksi mandiri. Nonaktifkan bersifat destruktif: akibatnya
 * ditulis lebih dulu (PRODUCT.md, prinsip 4) dan boleh memakai kode pemulihan. Buat ulang kode hanya
 * menerima TOTP (kontrak `MfaKodePemulihanRequest`). Kata sandi dan kode hilang bersama dialog.
 */
export function MfaKonfirmasiDialog({
  aksi,
  client,
  onClose,
  onBerhasil,
  onKeadaanBerubah,
}: Props): ReactNode {
  const { t } = useTranslation();
  const nonaktif = aksi === 'nonaktifkan';
  const [password, setPassword] = useState('');
  const [kode, setKode] = useState('');
  const [jenis, setJenis] = useState<JenisKode>('totp');
  const [mengirim, setMengirim] = useState(false);
  const [galat, setGalat] = useState<unknown>(null);

  const normal = normalisasiKode(jenis, kode);
  const siap = password !== '' && kodeLengkap(jenis, normal);

  const kirim = async (event?: FormEvent) => {
    event?.preventDefault();
    if (mengirim || !siap) return;
    setMengirim(true);
    setGalat(null);
    try {
      if (nonaktif) {
        await client.nonaktifkanMfaMandiri({ password, ...badanKode(jenis, normal) });
        onBerhasil(null);
      } else {
        onBerhasil(await client.gantiKodePemulihan({ password, kode: normal }));
      }
    } catch (error) {
      if (error instanceof ApiError && error.status === 409) {
        onKeadaanBerubah();
        return;
      }
      // Kata sandi tidak ditahan setelah percobaan gagal: diketik ulang.
      setPassword('');
      setGalat(error);
      setMengirim(false);
    }
  };

  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open && !mengirim) onClose();
      }}
      role={nonaktif ? 'alertdialog' : 'dialog'}
      title={t(nonaktif ? 'keamanan.disable.title' : 'keamanan.regenerate.title')}
      description={t(nonaktif ? 'keamanan.disable.consequence' : 'keamanan.regenerate.body')}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" isDisabled={mengirim} onPress={onClose}>
            {t('keamanan.action.cancel')}
          </Button>
          <Button
            destructive={nonaktif}
            isDisabled={mengirim || !siap}
            onPress={() => void kirim()}
          >
            {mengirim
              ? t('keamanan.confirm.sending')
              : t(nonaktif ? 'keamanan.disable.submit' : 'keamanan.regenerate.submit')}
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
        <KodeMfaField
          jenis={jenis}
          value={kode}
          onChange={setKode}
          onJenisChange={nonaktif ? setJenis : undefined}
          isDisabled={mengirim}
        />
        <MfaGalat error={galat} />
        {/* Dua kolom: tanpa tombol kirim di dalam form, Enter tidak mengirim. Tombol nyata ada di footer. */}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
