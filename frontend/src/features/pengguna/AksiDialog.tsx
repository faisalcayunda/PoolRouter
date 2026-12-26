import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { getLocalTimeZone, today, type DateValue } from '@internationalized/date';
import type { ApiClient, Peran, PenggunaAdmin } from '../../api/client';
import { DatePicker } from '../../components/m3/DatePicker';
import { Select, SelectItem } from '../../components/m3/Select';
import { enumLabel } from '../../i18n/enums';
import { UserActionDialog } from './UserActionDialog';

export type Aksi =
  | { jenis: 'beri_peran' }
  | { jenis: 'cabut_peran'; peran: Peran }
  | { jenis: 'reset_sandi' }
  | { jenis: 'reset_mfa' }
  | { jenis: 'lepas_sso' }
  | { jenis: 'nonaktif' }
  | { jenis: 'aktif' };

/** Hasil aksi yang dibawa ke layar; hanya `reset_sandi` membawa kata sandi sementara. */
export type HasilAksi = { jenis: Aksi['jenis']; sandiSementara?: string };

export const SEMUA_PERAN: readonly Peran[] = [
  'platform_admin',
  'auditor',
  'operator',
  'client_owner',
];

/** Akhir hari yang dipilih (waktu lokal), karena API meminta tanggal-waktu di masa depan. */
export function akhirHari(tanggal: DateValue): string {
  return new Date(tanggal.year, tanggal.month - 1, tanggal.day, 23, 59, 59).toISOString();
}

function BeriPeranFields({
  pengguna,
  peran,
  onPeran,
  tanggal,
  onTanggal,
  attempted,
}: {
  pengguna: PenggunaAdmin;
  peran: Peran | null;
  onPeran: (peran: Peran) => void;
  tanggal: DateValue | null;
  onTanggal: (tanggal: DateValue | null) => void;
  attempted: boolean;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const dipegang = new Set(pengguna.peran.map((p) => p.peran));
  const tersedia = SEMUA_PERAN.filter((p) => !dipegang.has(p));
  const butuhClient = pengguna.client_id === null;
  return (
    <>
      <Select
        label={t('pengguna.beri.peran')}
        selectedKey={peran}
        onSelectionChange={(key) => onPeran(String(key) as Peran)}
        disabledKeys={butuhClient ? ['client_owner'] : []}
        isRequired
        isInvalid={attempted && peran === null}
        className="[&>button]:w-full"
      >
        {tersedia.map((p) => (
          <SelectItem key={p} id={p} textValue={enumLabel(i18n, 'peran', p)}>
            {enumLabel(i18n, 'peran', p)}
          </SelectItem>
        ))}
      </Select>
      {attempted && peran === null ? (
        <p role="alert" className="typescale-body-small -mt-3 text-error">
          {t('pengguna.beri.peran_wajib')}
        </p>
      ) : null}
      {butuhClient ? (
        <p className="typescale-body-small -mt-3 text-on-surface-variant">
          {t('pengguna.beri.client_owner_dinonaktifkan')}
        </p>
      ) : null}
      {peran === 'platform_admin' ? (
        <p className="typescale-body-small -mt-3 text-on-surface-variant">
          {t('pengguna.beri.berlaku_sampai_tanpa')}
        </p>
      ) : (
        <>
          <DatePicker
            label={t('pengguna.beri.berlaku_sampai')}
            calendarLabel={t('pengguna.beri.kalender')}
            value={tanggal}
            onChange={onTanggal}
            minValue={today(getLocalTimeZone()).add({ days: 1 })}
          />
          <p className="typescale-body-small -mt-3 text-on-surface-variant">
            {t('pengguna.beri.berlaku_sampai_help')}
          </p>
        </>
      )}
    </>
  );
}

/**
 * Satu dialog konfirmasi untuk semua tulis di halaman detail pengguna. Setiap jenis menyebut
 * akibatnya lebih dulu; klien yang dipakai sudah dibungkus step-up MFA oleh layar.
 */
export function AksiDialog({
  aksi,
  pengguna,
  client,
  onClose,
  onSelesai,
  onKeadaanBerubah,
}: {
  aksi: Aksi;
  pengguna: PenggunaAdmin;
  client: ApiClient;
  onClose: () => void;
  onSelesai: (hasil: HasilAksi) => void;
  onKeadaanBerubah: () => void;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const [peran, setPeran] = useState<Peran | null>(null);
  const [tanggal, setTanggal] = useState<DateValue | null>(null);
  const [attempted, setAttempted] = useState(false);
  const id = pengguna.pengguna_id;
  const username = pengguna.username;
  const selesai = (jenis: Aksi['jenis']) => () => onSelesai({ jenis });
  const dasar = { onClose, onKeadaanBerubah };

  switch (aksi.jenis) {
    case 'beri_peran':
      return (
        <UserActionDialog
          {...dasar}
          title={t('pengguna.beri.title', { username })}
          consequence={t('pengguna.beri.consequence')}
          confirmLabel={t('pengguna.beri.submit')}
          canSubmit={peran !== null}
          onAttempt={() => setAttempted(true)}
          run={(alasan) =>
            client.grantUserRole(id, {
              peran: peran as Peran,
              ...(tanggal && peran !== 'platform_admin'
                ? { berlaku_sampai: akhirHari(tanggal) }
                : {}),
              alasan,
            })
          }
          onDone={selesai('beri_peran')}
        >
          <BeriPeranFields
            pengguna={pengguna}
            peran={peran}
            onPeran={setPeran}
            tanggal={tanggal}
            onTanggal={setTanggal}
            attempted={attempted}
          />
        </UserActionDialog>
      );
    case 'cabut_peran':
      return (
        <UserActionDialog
          {...dasar}
          destructive
          title={t('pengguna.cabut.title', {
            peran: enumLabel(i18n, 'peran', aksi.peran),
            username,
          })}
          consequence={t('pengguna.cabut.consequence', { username })}
          confirmLabel={t('pengguna.cabut.submit')}
          run={(alasan) => client.revokeUserRole(id, aksi.peran, alasan)}
          onDone={selesai('cabut_peran')}
        />
      );
    case 'reset_sandi':
      return (
        <UserActionDialog
          {...dasar}
          destructive
          title={t('pengguna.reset_sandi.title', { username })}
          consequence={t('pengguna.reset_sandi.consequence', { username })}
          confirmLabel={t('pengguna.reset_sandi.submit')}
          run={(alasan) => client.resetUserPassword(id, alasan)}
          onDone={(hasil) =>
            onSelesai({
              jenis: 'reset_sandi',
              sandiSementara: (hasil as { password_sementara: string }).password_sementara,
            })
          }
        />
      );
    case 'reset_mfa':
      return (
        <UserActionDialog
          {...dasar}
          destructive
          title={t('pengguna.reset_mfa.title', { username })}
          consequence={t('pengguna.reset_mfa.consequence', { username })}
          confirmLabel={t('pengguna.reset_mfa.submit')}
          run={(alasan) => client.resetUserMfa(id, alasan)}
          onDone={selesai('reset_mfa')}
        />
      );
    case 'lepas_sso':
      return (
        <UserActionDialog
          {...dasar}
          destructive
          title={t('pengguna.lepas_sso.title', { username })}
          consequence={t('pengguna.lepas_sso.consequence', { username })}
          confirmLabel={t('pengguna.lepas_sso.submit')}
          run={(alasan) => client.unlinkUserSso(id, alasan)}
          onDone={selesai('lepas_sso')}
        />
      );
    case 'nonaktif':
      return (
        <UserActionDialog
          {...dasar}
          destructive
          title={t('pengguna.nonaktif.title', { username })}
          consequence={t('pengguna.nonaktif.consequence', { username })}
          confirmLabel={t('pengguna.nonaktif.submit')}
          run={(alasan) => client.nonaktifkanUser(id, alasan)}
          onDone={selesai('nonaktif')}
        />
      );
    case 'aktif':
      return (
        <UserActionDialog
          {...dasar}
          title={t('pengguna.aktif.title', { username })}
          consequence={t('pengguna.aktif.consequence', { username })}
          confirmLabel={t('pengguna.aktif.submit')}
          run={(alasan) => client.aktifkanUser(id, alasan)}
          onDone={selesai('aktif')}
        />
      );
  }
}
