import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../../components/m3/Button';
import { Checkbox } from '../../components/m3/Checkbox';

export interface RecoveryCodesPanelProps {
  codes: readonly string[];
  account: string;
  onNotify: (message: string) => void;
  /** Hanya bisa ditekan setelah kotak "Saya sudah menyimpan kode ini" dicentang. */
  onSelesai: () => void;
}

/** Isi berkas `.txt`: kode saja dengan satu baris judul dan satu baris catatan. */
export function isiBerkasKode(codes: readonly string[], header: string, catatan: string): string {
  return `${header}\n${catatan}\n\n${codes.join('\n')}\n`;
}

/**
 * Unduh lewat Blob. URL dicabut 1 detik setelah klik (pola yang sama dengan ekspor log): `click()`
 * hanya mengantrekan unduhan, dan sebagian browser membaca blob setelah tugas berikutnya, jadi
 * mencabut pada tick 0 bisa membatalkannya. Satu detik cukup, dan kode pemulihan tidak tertahan
 * sebagai objek yang bisa dibuka ulang dari memori halaman. `e2e/keamanan.spec.ts` membuktikan berkasnya utuh.
 */
export function unduhTeks(isi: string, namaBerkas: string): void {
  const url = URL.createObjectURL(new Blob([isi], { type: 'text/plain;charset=utf-8' }));
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = namaBerkas;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/**
 * Kode pemulihan sekali tampil, inline di halaman. Pemilik state membuang `codes` saat `onSelesai`
 * (AC-31). Tombol Selesai terkunci sampai pengguna menyatakan sudah menyimpan.
 */
export function RecoveryCodesPanel({
  codes,
  account,
  onNotify,
  onSelesai,
}: RecoveryCodesPanelProps): ReactNode {
  const { t } = useTranslation();
  const [tersimpan, setTersimpan] = useState(false);

  const salinSemua = async () => {
    try {
      await navigator.clipboard.writeText(codes.join('\n'));
      onNotify(t('auth.mfa.recovery.copied_all'));
    } catch {
      onNotify(t('auth.mfa.recovery.copy_failed'));
    }
  };

  const unduh = () =>
    unduhTeks(
      isiBerkasKode(
        codes,
        t('auth.mfa.recovery.file_header', { account }),
        t('auth.mfa.recovery.file_note'),
      ),
      t('auth.mfa.recovery.file_name'),
    );

  return (
    <div className="flex flex-col gap-4">
      <ol
        aria-label={t('auth.mfa.recovery.list_aria', { count: codes.length })}
        className="grid grid-cols-1 gap-2 min-[480px]:grid-cols-2"
      >
        {codes.map((code, index) => (
          <li
            key={code}
            className="typescale-body-medium flex items-center gap-2 rounded-small border border-outline-variant bg-surface-container-low px-3 py-2 font-code! text-on-surface"
          >
            <span aria-hidden="true" className="w-5 text-right text-on-surface-variant">
              {index + 1}
            </span>
            <span className="tracking-wider">{code}</span>
          </li>
        ))}
      </ol>
      <div className="flex flex-col gap-2 min-[480px]:flex-row">
        <Button
          variant="outlined"
          className="w-full min-[480px]:w-auto"
          onPress={() => void salinSemua()}
        >
          {t('auth.mfa.recovery.copy_all')}
        </Button>
        <Button variant="outlined" className="w-full min-[480px]:w-auto" onPress={unduh}>
          {t('auth.mfa.recovery.download')}
        </Button>
      </div>
      <Checkbox
        isSelected={tersimpan}
        onChange={setTersimpan}
        // Area sentuh 44 px (DESIGN.md, Layout) untuk penunjuk kasar; label adalah area kliknya.
        className="[@media(pointer:coarse)]:min-h-11"
      >
        {t('auth.mfa.recovery.saved_check')}
      </Checkbox>
      <Button
        className="w-full min-[480px]:w-auto min-[480px]:self-end"
        isDisabled={!tersimpan}
        onPress={onSelesai}
      >
        {t('auth.mfa.recovery.done')}
      </Button>
    </div>
  );
}
