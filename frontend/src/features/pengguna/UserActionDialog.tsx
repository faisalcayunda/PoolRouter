import { useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { TextField } from '../../components/m3/TextField';
import { REASON_MAX, REASON_MIN } from '../common/ReasonDialog';
import { RequestError } from '../common/RequestError';
import { keadaanBerubah, pesanGalatPengguna } from './galat';

export interface UserActionDialogProps {
  title: string;
  /** Akibat tindakan, ditulis sebelum tombol (PRODUCT.md, prinsip 4). */
  consequence: ReactNode;
  confirmLabel: string;
  destructive?: boolean;
  /** Field tambahan di atas alasan (peran, tanggal, username). */
  children?: ReactNode;
  /** Field tambahan sudah sah; bawaan benar. */
  canSubmit?: boolean;
  run: (alasan: string) => Promise<unknown>;
  onClose: () => void;
  onDone: (hasil: unknown) => void;
  /** 409 `pengguna_keadaan_tidak_cocok`: layar membaca ulang datanya. */
  onKeadaanBerubah?: () => void;
  /** Dipanggil saat tombol ditekan walau belum sah, supaya field tambahan menampilkan galatnya. */
  onAttempt?: () => void;
  /** Galat yang sudah ditampilkan di field-nya sendiri; spanduk galat umum tidak mengulanginya. */
  isFailureHandled?: (error: unknown) => boolean;
}

/**
 * Dialog konfirmasi tulis pengguna (pola `K20Dialog`): akibat dulu, field tambahan, lalu alasan 10
 * sampai 500 karakter. Alasan tidak diingat antarpembukaan. Galat 409 dan 422 dipetakan ke kalimat
 * katalog oleh `pesanGalatPengguna`.
 */
export function UserActionDialog({
  title,
  consequence,
  confirmLabel,
  destructive = false,
  children,
  canSubmit = true,
  run,
  onClose,
  onDone,
  onKeadaanBerubah,
  onAttempt,
  isFailureHandled,
}: UserActionDialogProps): ReactNode {
  const { t, i18n } = useTranslation();
  const [alasan, setAlasan] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  // Penjaga kirim-ganda: ref, bukan state; dua Enter beruntun terjadi sebelum render ulang.
  const sending = useRef(false);

  const trimmed = alasan.trim();
  const alasanError =
    trimmed.length < REASON_MIN || trimmed.length > REASON_MAX
      ? t('pengguna.dialog.alasan_error')
      : null;

  async function confirm() {
    setAttempted(true);
    onAttempt?.();
    if (sending.current || !canSubmit || alasanError) return;
    sending.current = true;
    setBusy(true);
    setFailure(null);
    try {
      onDone(await run(trimmed));
    } catch (error) {
      setFailure(error);
      setBusy(false);
      sending.current = false;
      if (keadaanBerubah(error)) onKeadaanBerubah?.();
    }
  }

  return (
    <Dialog
      isOpen
      role={destructive ? 'alertdialog' : 'dialog'}
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
      title={title}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      controls={
        <form
          noValidate
          onSubmit={(event) => {
            event.preventDefault();
            void confirm();
          }}
        >
          <TextField
            label={t('pengguna.dialog.alasan')}
            description={t('pengguna.dialog.alasan_help')}
            value={alasan}
            onChange={setAlasan}
            autoComplete="off"
            isRequired
            isDisabled={busy}
            isInvalid={attempted && alasanError !== null}
            errorMessage={alasanError}
          />
        </form>
      }
      footer={
        <>
          <Button variant="text" isDisabled={busy} onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button destructive={destructive} isDisabled={busy} onPress={() => void confirm()}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4 pt-2">
        {failure !== null && !isFailureHandled?.(failure) ? (
          <RequestError>{pesanGalatPengguna(t, i18n, failure)}</RequestError>
        ) : null}
        <p>{consequence}</p>
        {children}
      </div>
    </Dialog>
  );
}
