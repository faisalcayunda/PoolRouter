import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { api, ApiError, type ApiClient, type PenggunaAdmin } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import type { MessageId } from '../../i18n/types';
import { useFormatter } from '../../i18n/useFormatter';
import { useMfaSegar } from '../auth/useMfaSegar';
import { OnceSecretDialog } from '../client/OnceSecretDialog';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { useCrumbName } from '../common/CrumbName';
import { SectionCard } from '../common/layout';
import { EmptyState, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import { LinkButton } from '../provider/LinkButton';
import { AksiDialog, type Aksi, type HasilAksi } from './AksiDialog';
import { RUTE_PENGGUNA } from './navigasi';
import { MfaLabel, PeranLabel, SandiSementaraLabel, SsoLabel, StatusAkunLabel } from './tampilan';

/** Halaman akun sendiri, tempat aksi yang dilarang di jalur admin dilakukan. */
const RUTE_KEAMANAN = '/keamanan';

const PESAN_SELESAI: Record<Aksi['jenis'], MessageId> = {
  beri_peran: 'pengguna.snackbar.beri_peran',
  cabut_peran: 'pengguna.snackbar.cabut_peran',
  reset_sandi: 'pengguna.snackbar.reset_sandi',
  reset_mfa: 'pengguna.snackbar.reset_mfa',
  lepas_sso: 'pengguna.snackbar.lepas_sso',
  nonaktif: 'pengguna.snackbar.nonaktif',
  aktif: 'pengguna.snackbar.aktif',
};

export interface PenggunaDetailScreenProps {
  penggunaId: string;
  client?: ApiClient;
}

function Baris({ label, children }: { label: string; children: ReactNode }): ReactNode {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
      <div className="flex min-w-0 flex-col gap-1">
        <span className="typescale-label-large text-on-surface">{label}</span>
        {children}
      </div>
    </div>
  );
}

/**
 * `/pengguna/{id}`: peran, akun, keamanan dan status satu pengguna. Setiap tulis lewat dialog
 * konfirmasi dengan alasan dan step-up MFA. Untuk akun sendiri, tindakan yang dilarang server
 * (nonaktifkan, cabut platform admin sendiri, reset sandi, MFA atau SSO) dimatikan dan diarahkan ke
 * halaman Keamanan.
 */
export function PenggunaDetailScreen({
  penggunaId,
  client: clientProp = api,
}: PenggunaDetailScreenProps): ReactNode {
  const { t } = useTranslation();
  const fmt = useFormatter();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.pengguna'));
  const allowed = role === null || role === 'platform_admin';

  const [aksi, setAksi] = useState<Aksi | null>(null);
  // Kata sandi sementara hasil reset: hidup hanya selama dialog sekali-tampil terbuka.
  const [sandi, setSandi] = useState<{ username: string; nilai: string } | null>(null);

  const query = useQuery<PenggunaAdmin>(
    (signal) => client.getUser(penggunaId, { signal }),
    `pengguna:${penggunaId}`,
    { enabled: allowed },
  );
  const saya = useQuery((signal) => client.me({ signal }), 'me', { enabled: allowed });
  const metode = useQuery((signal) => client.getMetodeAuth({ signal }), 'metode-auth', {
    enabled: allowed,
  });

  // Data terakhir tetap tampil selama muat ulang setelah aksi, supaya halaman tidak berkedip.
  const [tampil, setTampil] = useState<PenggunaAdmin | null>(null);
  if (query.status === 'success' && query.data !== tampil) setTampil(query.data);
  if (query.status === 'error' && tampil !== null) setTampil(null);

  useCrumbName(penggunaId, tampil?.username);

  if (!allowed) return <Forbidden />;

  const data = tampil;
  // Sebelum `me` terbaca, aksi yang dilarang untuk akun sendiri dianggap terkunci.
  const diriSendiri =
    saya.status === 'success' && data !== null && saya.data.pengguna_id === data.pengguna_id;
  const kunciDiri = diriSendiri || saya.status === 'loading';
  const adaSso =
    data !== null && (data.sso.tertaut || (metode.status === 'success' && metode.data.sso));
  const tidakAda =
    query.status === 'error' && query.error instanceof ApiError && query.error.status === 404;

  const keamananLink = (
    <LinkButton href={RUTE_KEAMANAN} variant="outlined">
      {t('pengguna.diri.ke_keamanan')}
    </LinkButton>
  );

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={data?.username ?? t('pengguna.page.title')}
        subtitle={t('pengguna.detail.subtitle')}
        titleRef={titleRef}
      />

      {query.status === 'loading' && data === null ? (
        <LoadingState label={t('common.state.loading')} />
      ) : null}
      {query.status === 'error' && !tidakAda ? (
        <QueryError error={query.error} onRetry={query.reload} />
      ) : null}
      {tidakAda ? (
        <Card variant="container">
          <EmptyState
            title={t('pengguna.error.tidak_ada')}
            body={t('pengguna.detail.tidak_ada_body')}
            action={
              <LinkButton href={RUTE_PENGGUNA} variant="outlined">
                {t('pengguna.detail.kembali')}
              </LinkButton>
            }
          />
        </Card>
      ) : null}

      {data ? (
        <>
          {diriSendiri ? (
            <p className="typescale-body-medium text-on-surface-variant">
              {t('pengguna.diri.catatan')}
            </p>
          ) : null}

          <SectionCard
            title={t('pengguna.peran.heading')}
            actions={
              <Button variant="outlined" onPress={() => setAksi({ jenis: 'beri_peran' })}>
                {t('pengguna.peran.beri')}
              </Button>
            }
          >
            {data.peran.length === 0 ? (
              <p className="typescale-body-medium text-on-surface-variant">
                {t('pengguna.peran.tanpa_detail')}
              </p>
            ) : (
              <ul className="flex flex-col gap-3">
                {data.peran.map((p) => {
                  const terkunci = p.peran === 'platform_admin' && kunciDiri;
                  return (
                    <li
                      key={p.peran}
                      className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2"
                    >
                      <div className="flex flex-wrap items-center gap-3">
                        <PeranLabel peran={p} />
                        <span className="typescale-body-small text-on-surface-variant">
                          {t('pengguna.peran.diberikan', { tanggal: fmt.tanggal(p.diberikan_at) })}
                        </span>
                      </div>
                      <div className="flex flex-col items-end gap-1">
                        <Button
                          variant="outlined"
                          destructive
                          isDisabled={terkunci}
                          aria-label={t('pengguna.peran.cabut_aria', {
                            peran: t(`enum.peran.${p.peran}`),
                          })}
                          onPress={() => setAksi({ jenis: 'cabut_peran', peran: p.peran })}
                        >
                          {t('pengguna.peran.cabut')}
                        </Button>
                        {terkunci && diriSendiri ? (
                          <span className="typescale-body-small text-on-surface-variant">
                            {t('pengguna.diri.cabut_admin')}
                          </span>
                        ) : null}
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
          </SectionCard>

          <SectionCard title={t('pengguna.akun.heading')}>
            <dl className="grid max-w-xl grid-cols-[auto_1fr] items-center gap-x-6 gap-y-3">
              <dt className="text-on-surface-variant">{t('pengguna.buat.username')}</dt>
              <dd className="font-code">{data.username}</dd>
              <dt className="text-on-surface-variant">{t('pengguna.col.client')}</dt>
              <dd>{data.client_nama ?? t('pengguna.akun.tanpa_client')}</dd>
              <dt className="text-on-surface-variant">{t('pengguna.akun.dibuat')}</dt>
              <dd>{fmt.tanggal(data.dibuat_at)}</dd>
              <dt className="text-on-surface-variant">{t('pengguna.akun.sandi')}</dt>
              <dd>
                {data.ganti_password_wajib ? (
                  <SandiSementaraLabel />
                ) : (
                  t('pengguna.akun.sandi_diganti')
                )}
              </dd>
            </dl>
            <div className="flex flex-wrap items-center gap-3">
              {diriSendiri ? (
                keamananLink
              ) : (
                <Button
                  variant="outlined"
                  destructive
                  isDisabled={kunciDiri}
                  onPress={() => setAksi({ jenis: 'reset_sandi' })}
                >
                  {t('pengguna.reset_sandi.submit')}
                </Button>
              )}
            </div>
          </SectionCard>

          <SectionCard title={t('pengguna.keamanan.heading')}>
            <Baris label={t('pengguna.col.mfa')}>
              <div className="flex flex-wrap items-center gap-3">
                <MfaLabel status={data.mfa.status} />
                {data.mfa.status !== 'tidak_ada' ? (
                  diriSendiri ? null : (
                    <Button
                      variant="outlined"
                      destructive
                      isDisabled={kunciDiri}
                      onPress={() => setAksi({ jenis: 'reset_mfa' })}
                    >
                      {t('pengguna.reset_mfa.submit')}
                    </Button>
                  )
                ) : null}
              </div>
            </Baris>
            {adaSso ? (
              <Baris label={t('pengguna.col.sso')}>
                <div className="flex flex-wrap items-center gap-3">
                  <SsoLabel tertaut={data.sso.tertaut} />
                  {data.sso.ditautkan_at ? (
                    <span className="typescale-body-small text-on-surface-variant">
                      {t('pengguna.keamanan.sso_sejak', {
                        tanggal: fmt.tanggal(data.sso.ditautkan_at),
                      })}
                    </span>
                  ) : null}
                  {data.sso.tertaut && !diriSendiri ? (
                    <Button
                      variant="outlined"
                      destructive
                      isDisabled={kunciDiri}
                      onPress={() => setAksi({ jenis: 'lepas_sso' })}
                    >
                      {t('pengguna.lepas_sso.submit')}
                    </Button>
                  ) : null}
                </div>
              </Baris>
            ) : null}
            {diriSendiri ? keamananLink : null}
          </SectionCard>

          <SectionCard title={t('pengguna.status.heading')}>
            <div className="flex flex-wrap items-center gap-3">
              <StatusAkunLabel aktif={data.aktif} />
              {data.aktif ? (
                <Button
                  variant="outlined"
                  destructive
                  isDisabled={kunciDiri}
                  onPress={() => setAksi({ jenis: 'nonaktif' })}
                >
                  {t('pengguna.nonaktif.submit')}
                </Button>
              ) : (
                <Button variant="outlined" onPress={() => setAksi({ jenis: 'aktif' })}>
                  {t('pengguna.aktif.submit')}
                </Button>
              )}
            </div>
            {diriSendiri && data.aktif ? (
              <p className="typescale-body-small text-on-surface-variant">
                {t('pengguna.diri.nonaktif')}
              </p>
            ) : null}
          </SectionCard>
        </>
      ) : null}

      {aksi && data ? (
        <AksiDialog
          aksi={aksi}
          pengguna={data}
          client={client}
          onClose={() => setAksi(null)}
          onKeadaanBerubah={query.reload}
          onSelesai={(hasil: HasilAksi) => {
            setAksi(null);
            if (hasil.sandiSementara !== undefined) {
              setSandi({ username: data.username, nilai: hasil.sandiSementara });
            }
            snackbar.notify(t(PESAN_SELESAI[hasil.jenis], { username: data.username }));
            query.reload();
          }}
        />
      ) : null}
      {sandi !== null ? (
        <OnceSecretDialog
          title={t('pengguna.sandi_sekali.title', { username: sandi.username })}
          fieldLabel={t('pengguna.sandi_sekali.field')}
          body={t('pengguna.sandi_sekali.body', { username: sandi.username })}
          copiedLabel={t('pengguna.sandi_sekali.copied')}
          value={sandi.nilai}
          onDone={() => setSandi(null)}
        />
      ) : null}
      {dialogMfa}
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}
