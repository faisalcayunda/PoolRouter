import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { getLocalTimeZone, today, type DateValue } from '@internationalized/date';
import type { ApiClient, Client, Peran, PenggunaBuatHasil } from '../../api/client';
import { Checkbox, CheckboxGroup } from '../../components/m3/Checkbox';
import { DatePicker } from '../../components/m3/DatePicker';
import { Select, SelectItem } from '../../components/m3/Select';
import { TextField } from '../../components/m3/TextField';
import { enumLabel } from '../../i18n/enums';
import { useQuery } from '../common/useQuery';
import { SEMUA_PERAN, akhirHari } from './AksiDialog';
import { petaGalatPeran } from './galat';
import { UserActionDialog } from './UserActionDialog';

const TANPA_CLIENT = 'none';
const USERNAME_MIN = 3;
const USERNAME_MAX = 100;
/** Sama dengan kontrak server (`a-z 0-9 . _ -`); server tetap yang menentukan. */
const USERNAME_FORMAT = /^[a-z0-9._-]+$/;

/**
 * Dialog tambah pengguna: username, client (opsional, dipakai peran client owner), peran awal
 * (opsional), alasan. Satu alasan berlaku untuk akun dan semua peran. Hasilnya (termasuk
 * `password_sementara`) langsung diteruskan ke `onDibuat` dan tidak disimpan di sini.
 */
export function BuatDialog({
  client,
  onClose,
  onDibuat,
}: {
  client: ApiClient;
  onClose: () => void;
  onDibuat: (hasil: PenggunaBuatHasil) => void;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const [username, setUsername] = useState('');
  const [clientId, setClientId] = useState(TANPA_CLIENT);
  const [dipilih, setDipilih] = useState<Peran[]>([]);
  const [tanggal, setTanggal] = useState<Partial<Record<Peran, DateValue | null>>>({});
  const [attempted, setAttempted] = useState(false);
  /** 422 terakhir; `peran[i]` dipetakan ke kontrolnya lewat urutan tetap `SEMUA_PERAN`. */
  const [galat, setGalat] = useState<unknown>(null);
  const daftarClient = useQuery<Client[]>((signal) => client.listClients({ signal }), 'clients');

  const nama = username.trim();
  const usernameError =
    nama.length < USERNAME_MIN || nama.length > USERNAME_MAX
      ? t('pengguna.buat.username_error', { min: USERNAME_MIN, maks: USERNAME_MAX })
      : !USERNAME_FORMAT.test(nama)
        ? t('pengguna.buat.username_format')
        : null;

  const butuhClient = clientId === TANPA_CLIENT;
  // Urutan tetap (SEMUA_PERAN) supaya indeks `peran[i]` dari server cocok dengan baris di layar.
  const urutan = SEMUA_PERAN.filter(
    (p) => dipilih.includes(p) && !(p === 'client_owner' && butuhClient),
  );
  const peta = galat ? petaGalatPeran(i18n, galat) : null;

  function ubahPeran(nilai: string[]) {
    setGalat(null);
    setDipilih(nilai as Peran[]);
  }

  return (
    <UserActionDialog
      title={t('pengguna.buat.title')}
      consequence={t('pengguna.buat.consequence')}
      confirmLabel={t('pengguna.buat.submit')}
      canSubmit={usernameError === null}
      onAttempt={() => setAttempted(true)}
      isFailureHandled={(e) => petaGalatPeran(i18n, e)?.semua === true}
      run={async (alasan) => {
        setGalat(null);
        try {
          return await client.createUser({
            username: nama,
            ...(butuhClient ? {} : { client_id: clientId }),
            ...(urutan.length === 0
              ? {}
              : {
                  peran: urutan.map((p) => {
                    const akhir = tanggal[p];
                    return {
                      peran: p,
                      ...(akhir && p !== 'platform_admin'
                        ? { berlaku_sampai: akhirHari(akhir) }
                        : {}),
                    };
                  }),
                }),
            alasan,
          });
        } catch (error) {
          setGalat(error);
          throw error;
        }
      }}
      onClose={onClose}
      onDone={(hasil) => onDibuat(hasil as PenggunaBuatHasil)}
    >
      <TextField
        label={t('pengguna.buat.username')}
        description={t('pengguna.buat.username_help')}
        value={username}
        onChange={setUsername}
        autoComplete="off"
        spellCheck="false"
        isRequired
        isInvalid={attempted && usernameError !== null}
        errorMessage={usernameError}
        inputClassName="font-code"
      />
      <Select
        label={t('pengguna.buat.client')}
        selectedKey={clientId}
        onSelectionChange={(key) => {
          setGalat(null);
          setClientId(String(key));
          if (String(key) === TANPA_CLIENT) {
            // Tanpa client, client owner tidak berlaku: lepas centangnya dan tanggalnya.
            setDipilih((lama) => lama.filter((p) => p !== 'client_owner'));
            setTanggal((lama) => {
              const sisa = { ...lama };
              delete sisa.client_owner;
              return sisa;
            });
          }
        }}
        className="[&>button]:w-full"
        isDisabled={daftarClient.status === 'loading'}
      >
        <SelectItem id={TANPA_CLIENT}>{t('pengguna.buat.tanpa_client')}</SelectItem>
        {(daftarClient.status === 'success' ? daftarClient.data : []).map((c) => (
          <SelectItem key={c.client_id} id={c.client_id} textValue={c.nama}>
            {c.nama}
          </SelectItem>
        ))}
      </Select>
      <p className="typescale-body-small -mt-3 text-on-surface-variant">
        {t('pengguna.buat.client_help')}
      </p>
      <CheckboxGroup
        label={t('pengguna.beri.peran')}
        value={urutan}
        onChange={ubahPeran}
        isInvalid={peta?.grup != null}
      >
        {peta?.grup != null ? (
          <p role="alert" className="typescale-body-small text-error">
            {peta.grup}
          </p>
        ) : null}
        {SEMUA_PERAN.map((p) => {
          const label = enumLabel(i18n, 'peran', p);
          const dipakai = urutan.includes(p);
          const indeks = urutan.indexOf(p);
          const itemGalat = galat && indeks >= 0 ? peta?.item.get(indeks) : undefined;
          const mati = p === 'client_owner' && butuhClient;
          return (
            <div key={p} role="group" aria-label={label} className="flex flex-col gap-2">
              <Checkbox value={p} isDisabled={mati}>
                {label}
              </Checkbox>
              {mati ? (
                <p className="typescale-body-small ml-7 text-on-surface-variant">
                  {t('pengguna.buat.client_owner_butuh_client')}
                </p>
              ) : null}
              {dipakai && p === 'platform_admin' ? (
                <p className="typescale-body-small ml-7 text-on-surface-variant">
                  {t('pengguna.beri.berlaku_sampai_tanpa')}
                </p>
              ) : null}
              {dipakai && p !== 'platform_admin' ? (
                <div className="ml-7 flex flex-col gap-2">
                  <DatePicker
                    label={t('pengguna.beri.berlaku_sampai')}
                    calendarLabel={t('pengguna.beri.kalender')}
                    value={tanggal[p] ?? null}
                    onChange={(v) => {
                      setGalat(null);
                      setTanggal((lama) => ({ ...lama, [p]: v }));
                    }}
                    minValue={today(getLocalTimeZone()).add({ days: 1 })}
                    isInvalid={itemGalat?.sub === 'berlaku_sampai'}
                  />
                  {p === 'auditor' ? (
                    <p className="typescale-body-small text-on-surface-variant">
                      {t('pengguna.beri.berlaku_sampai_help')}
                    </p>
                  ) : null}
                </div>
              ) : null}
              {itemGalat ? (
                <p role="alert" className="typescale-body-small ml-7 text-error">
                  {itemGalat.pesan}
                </p>
              ) : null}
            </div>
          );
        })}
      </CheckboxGroup>
      {urutan.length === 0 ? (
        <p className="typescale-body-small -mt-3 text-on-surface-variant">
          {t('pengguna.buat.peran_kosong')}
        </p>
      ) : null}
    </UserActionDialog>
  );
}
