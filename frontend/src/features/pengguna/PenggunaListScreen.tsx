import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { api, type ApiClient, type Peran, type PenggunaAdmin } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { Chip } from '../../components/m3/Chip';
import { TextField } from '../../components/m3/TextField';
import { enumLabel } from '../../i18n/enums';
import { useMfaSegar } from '../auth/useMfaSegar';
import { OnceSecretDialog } from '../client/OnceSecretDialog';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { FilterBar } from '../common/layout';
import { EmptyState, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';
import { Forbidden } from '../provider/Forbidden';
import { LinkButton } from '../provider/LinkButton';
import { BuatDialog } from './BuatDialog';
import { bukaLayar, penggunaPath } from './navigasi';
import { MfaLabel, PeranLabel, SandiSementaraLabel, SsoLabel, StatusAkunLabel } from './tampilan';

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold whitespace-nowrap';
const TD = 'typescale-body-medium border-b border-outline-variant px-4 py-1.5 align-middle';

const PERAN: readonly Peran[] = ['platform_admin', 'auditor', 'operator', 'client_owner'];
type FilterPeran = Peran | 'semua';
type FilterStatus = 'semua' | 'aktif' | 'nonaktif';

/** Pencocokan di klien: daftar pendek (puluhan pengguna) dan server tidak punya filter. */
export function saring(
  daftar: PenggunaAdmin[],
  cari: string,
  peran: FilterPeran,
  status: FilterStatus,
): PenggunaAdmin[] {
  const kata = cari.trim().toLowerCase();
  return daftar.filter(
    (p) =>
      (kata === '' ||
        p.username.toLowerCase().includes(kata) ||
        (p.client_nama ?? '').toLowerCase().includes(kata)) &&
      (peran === 'semua' || p.peran.some((x) => x.peran === peran)) &&
      (status === 'semua' || (status === 'aktif') === p.aktif),
  );
}

export interface PenggunaListScreenProps {
  client?: ApiClient;
}

/**
 * `/pengguna`: daftar akun admin (platform admin saja). Pencarian dan filter peran dan status
 * berjalan di klien. Tambah pengguna membuka dialog, lalu kata sandi sementara tampil sekali dan
 * layar pindah ke detail pengguna baru.
 */
export function PenggunaListScreen({
  client: clientProp = api,
}: PenggunaListScreenProps): ReactNode {
  const { t, i18n } = useTranslation();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  useDocumentTitle(t('title.page.pengguna'));
  const allowed = role === null || role === 'platform_admin';

  const [cari, setCari] = useState('');
  const [peran, setPeran] = useState<FilterPeran>('semua');
  const [status, setStatus] = useState<FilterStatus>('semua');
  const [menambah, setMenambah] = useState(false);
  // Kata sandi sementara hidup hanya di state ini, selama dialog sekali-tampil terbuka.
  const [baru, setBaru] = useState<{ id: string; username: string; sandi: string } | null>(null);

  const daftar = useQuery<PenggunaAdmin[]>((signal) => client.listUsers({ signal }), 'users', {
    enabled: allowed,
  });
  // Kolom SSO hanya bila server menyalakannya; gagal membaca metode menyembunyikan kolom.
  const metode = useQuery((signal) => client.getMetodeAuth({ signal }), 'metode-auth', {
    enabled: allowed,
  });
  const adaSso = metode.status === 'success' && metode.data.sso;
  // `createUser` selalu 409 `kata_sandi_dimatikan` kecuali kata sandi dibuka untuk semua akun. Saat
  // metode belum terbaca atau gagal, tombol tetap hidup dan server yang menentukan.
  const tambahMati = metode.status === 'success' && metode.data.password !== 'semua';

  if (!allowed) return <Forbidden />;

  const semua = daftar.status === 'success' ? daftar.data : [];
  const rows = saring(semua, cari, peran, status);
  const tambah = (
    <Button
      isDisabled={tambahMati}
      {...(tambahMati ? { 'aria-describedby': 'pengguna-tambah-mati' } : {})}
      onPress={() => setMenambah(true)}
    >
      {t('pengguna.page.tambah')}
    </Button>
  );
  const resetFilter = () => {
    setCari('');
    setPeran('semua');
    setStatus('semua');
  };

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={t('pengguna.page.title')}
        subtitle={t('pengguna.page.subtitle')}
        titleRef={titleRef}
        actions={semua.length > 0 ? tambah : null}
      />

      {tambahMati ? (
        <p id="pengguna-tambah-mati" className="typescale-body-medium text-on-surface-variant">
          {t('pengguna.page.tambah_mati')}
        </p>
      ) : null}

      {daftar.status === 'loading' ? <LoadingState label={t('common.state.loading')} /> : null}
      {daftar.status === 'error' ? (
        <QueryError error={daftar.error} onRetry={daftar.reload} />
      ) : null}

      {daftar.status === 'success' && semua.length > 0 ? (
        <FilterBar>
          <TextField
            label={t('pengguna.filter.cari')}
            type="search"
            value={cari}
            onChange={setCari}
            autoComplete="off"
            className="w-full expanded:w-72"
          />
          <div
            role="group"
            aria-label={t('pengguna.filter.peran')}
            className="flex flex-wrap items-center gap-2"
          >
            <Chip variant="filter" selected={peran === 'semua'} onClick={() => setPeran('semua')}>
              {t('pengguna.filter.semua_peran')}
            </Chip>
            {PERAN.map((p) => (
              <Chip key={p} variant="filter" selected={peran === p} onClick={() => setPeran(p)}>
                {enumLabel(i18n, 'peran', p)}
              </Chip>
            ))}
          </div>
          <div
            role="group"
            aria-label={t('pengguna.filter.status')}
            className="flex flex-wrap items-center gap-2"
          >
            {(['semua', 'aktif', 'nonaktif'] as const).map((s) => (
              <Chip key={s} variant="filter" selected={status === s} onClick={() => setStatus(s)}>
                {t(`pengguna.filter.status_${s}`)}
              </Chip>
            ))}
          </div>
        </FilterBar>
      ) : null}

      {daftar.status === 'success' && semua.length === 0 ? (
        <Card variant="container">
          <EmptyState
            icon="manageAccounts"
            title={t('pengguna.empty.title')}
            body={t('pengguna.empty.body')}
            action={tambah}
          />
        </Card>
      ) : null}

      {daftar.status === 'success' && semua.length > 0 && rows.length === 0 ? (
        <Card variant="container">
          <EmptyState
            title={t('pengguna.empty_filter.title')}
            body={t('pengguna.empty_filter.body')}
            action={
              <Button variant="outlined" onPress={resetFilter}>
                {t('common.action.clear_filters')}
              </Button>
            }
          />
        </Card>
      ) : null}

      {rows.length > 0 ? (
        <Card
          variant="outlined"
          className="overflow-hidden p-0! rounded-large! bg-surface-container-lowest!"
        >
          <ScrollArea label={t('pengguna.page.title')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('pengguna.page.title')}</caption>
                <thead>
                  <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                    <th scope="col" className={TH}>
                      {t('pengguna.col.pengguna')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('pengguna.col.peran')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('pengguna.col.mfa')}
                    </th>
                    {adaSso ? (
                      <th scope="col" className={TH}>
                        {t('pengguna.col.sso')}
                      </th>
                    ) : null}
                    <th scope="col" className={TH}>
                      {t('pengguna.col.status')}
                    </th>
                    <th scope="col" className={TH}>
                      <span className="sr-only">{t('pengguna.col.aksi')}</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <tr key={row.pengguna_id} className="text-on-surface">
                      <td data-label={t('pengguna.col.pengguna')} className={TD}>
                        <div className="flex flex-col gap-1">
                          <span className="font-code font-medium">{row.username}</span>
                          {row.client_nama ? (
                            <span className="typescale-body-small text-on-surface-variant">
                              {row.client_nama}
                            </span>
                          ) : null}
                          {row.ganti_password_wajib ? <SandiSementaraLabel /> : null}
                        </div>
                      </td>
                      <td data-label={t('pengguna.col.peran')} className={TD}>
                        {row.peran.length === 0 ? (
                          <span className="text-on-surface-variant">
                            {t('pengguna.peran.tanpa')}
                          </span>
                        ) : (
                          <div className="flex flex-wrap gap-1">
                            {row.peran.map((p) => (
                              <PeranLabel key={p.peran} peran={p} />
                            ))}
                          </div>
                        )}
                      </td>
                      <td data-label={t('pengguna.col.mfa')} className={TD}>
                        <MfaLabel status={row.mfa.status} />
                      </td>
                      {adaSso ? (
                        <td data-label={t('pengguna.col.sso')} className={TD}>
                          <SsoLabel tertaut={row.sso.tertaut} />
                        </td>
                      ) : null}
                      <td data-label={t('pengguna.col.status')} className={TD}>
                        <StatusAkunLabel aktif={row.aktif} />
                      </td>
                      <td className={TD}>
                        <div className="col-span-full flex justify-end max-[599.98px]:-ml-3 max-[599.98px]:justify-start">
                          <LinkButton
                            href={penggunaPath(row.pengguna_id)}
                            variant="text"
                            aria-label={t('pengguna.row.kelola_aria', { username: row.username })}
                          >
                            {t('pengguna.row.kelola')}
                          </LinkButton>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        </Card>
      ) : null}

      {menambah ? (
        <BuatDialog
          client={client}
          onClose={() => setMenambah(false)}
          onDibuat={(hasil) => {
            setMenambah(false);
            setBaru({
              id: hasil.pengguna.pengguna_id,
              username: hasil.pengguna.username,
              sandi: hasil.password_sementara,
            });
          }}
        />
      ) : null}
      {baru ? (
        <OnceSecretDialog
          title={t('pengguna.sandi_sekali.title', { username: baru.username })}
          fieldLabel={t('pengguna.sandi_sekali.field')}
          body={t('pengguna.sandi_sekali.body', { username: baru.username })}
          copiedLabel={t('pengguna.sandi_sekali.copied')}
          value={baru.sandi}
          onDone={() => {
            const id = baru.id;
            setBaru(null);
            bukaLayar(penggunaPath(id));
          }}
        />
      ) : null}
      {dialogMfa}
    </section>
  );
}
