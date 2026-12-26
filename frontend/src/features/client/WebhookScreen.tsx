import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  api,
  ApiError,
  type ApiClient,
  type Client,
  type WebhookConfig,
  type WebhookLog,
  type WebhookSecret,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Switch } from '../../components/m3/Switch';
import { TextField } from '../../components/m3/TextField';
import { useFormatter } from '../../i18n/useFormatter';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { useCrumbName } from '../common/CrumbName';
import { FieldGrid, SectionCard } from '../common/layout';
import { errorMessage, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import { canViewClients } from './access';
import { ClientSubnav } from './ClientSubnav';
import { OnceSecretDialog } from './OnceSecretDialog';
import { catatanRetry } from './webhookRetry';
import { useMfaSegar } from '../auth/useMfaSegar';
import { fieldDari } from '../../api/galat';

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-middle';
const HARI_MS = 24 * 60 * 60 * 1000;

/**
 * Alamat webhook boleh http atau https (keputusan owner 2026-11-24; server memeriksa lagi). Domain dicocokkan
 * dengan allowlist saat simpan hanya bila webhook aktif, dan selalu saat kirim.
 */
export const ALAMAT_HTTPS = /^https?:\/\/[^\s/?#]+\S*$/i;

function ConfigForm({
  client,
  clientId,
  config,
  onSaved,
  children,
}: {
  client: ApiClient;
  clientId: string;
  config: WebhookConfig | null;
  onSaved: () => void;
  /** Kartu secret: di desain S09 ia ada di antara kolom alamat dan tombol Simpan/Batal. */
  children: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const awal = config?.webhook_url ?? '';
  // A webhook that was never configured starts on: saving an address is what turns it on.
  const awalAktif = config?.aktif ?? true;
  const [url, setUrl] = useState(awal);
  const [aktif, setAktif] = useState(awalAktif);
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const urlError = ALAMAT_HTTPS.test(url.trim()) ? null : t('webhook.address.error');

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (saving || urlError) return;
    setSaving(true);
    setFailure(null);
    try {
      // PUT mengganti seluruh konfigurasi, jadi saklar ikut terkirim bersama alamat lewat Simpan.
      await client.putWebhookConfig(clientId, { webhook_url: url.trim(), aktif });
      onSaved();
    } catch (error) {
      setFailure(error);
    }
    setSaving(false);
  }

  // 422 dari server berarti alamat ditolak: skema bukan http/https (`webhook_not_https`), domain di luar
  // allowlist aktif (`webhook_domain_not_diizinkan`, hanya bila webhook diaktifkan), atau alamat
  // memuat userinfo `user:sandi@` (`validasi_gagal` dengan field `webhook_url`). Yang terakhir punya
  // kalimat sendiri: "gunakan http/https dan domain allowlist" menyesatkan untuk alamat yang sudah berskema.
  const rejected = failure instanceof ApiError && failure.status === 422;
  const userinfo =
    rejected &&
    failure.problem?.errors?.some((f) => fieldDari(f).replace(/^\//, '') === 'webhook_url') ===
      true;

  return (
    <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-6">
      {failure !== null && !rejected ? (
        <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
      ) : null}
      <FieldGrid>
        <div className="col-span-full large:col-span-2">
          <TextField
            label={t('webhook.page.address')}
            description={t('webhook.address.help')}
            value={url}
            onChange={(v) => {
              setUrl(v);
              setFailure(null);
            }}
            inputMode="url"
            autoComplete="off"
            isInvalid={(attempted && urlError !== null) || rejected}
            errorMessage={
              rejected
                ? userinfo
                  ? t('webhook.address.userinfo')
                  : t('clients.webhook.rejected')
                : urlError
            }
          />
        </div>
      </FieldGrid>
      {/* Saklar berlabel di sampingnya, jadi di luar grid field; ia disimpan bersama alamat, tidak langsung. */}
      <div className="flex flex-col gap-1">
        <Switch
          isSelected={aktif}
          onChange={setAktif}
          isDisabled={saving}
          aria-describedby="webhook-aktif-help"
        >
          {t('clients.webhook.active')}
        </Switch>
        <p
          id="webhook-aktif-help"
          className="typescale-body-small max-w-2xl text-on-surface-variant"
        >
          {t('clients.webhook.active_help')}
        </p>
      </div>
      {children}
      <div className="flex flex-wrap items-center gap-2">
        <Button isDisabled={saving} onPress={() => void submit()}>
          {saving ? t('provider.form.saving') : t('common.action.save')}
        </Button>
        <Button
          variant="text"
          isDisabled={saving}
          onPress={() => {
            setUrl(awal);
            setAktif(awalAktif);
            setAttempted(false);
            setFailure(null);
          }}
        >
          {t('common.action.cancel')}
        </Button>
      </div>
    </form>
  );
}

function RotateDialog({
  namaClient,
  busy,
  failure,
  onConfirm,
  onClose,
}: {
  namaClient: string;
  busy: boolean;
  failure: unknown;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('webhook.rotate.title')}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button destructive isDisabled={busy} onPress={onConfirm}>
            {t('webhook.secret.rotate')}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 pt-2">
        <p>{t('webhook.rotate.body', { nama_client: namaClient })}</p>
        <p>{t('webhook.rotate.once')}</p>
        {failure !== null ? (
          <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
        ) : null}
      </div>
    </Dialog>
  );
}

/** Kolom queue_id di desain: empat karakter pertama, elipsis, empat terakhir (id penuh tetap terbaca pembaca layar). */
function ringkasId(id: string): string {
  return id.length > 9 ? `${id.slice(0, 4)}…${id.slice(-4)}` : id;
}

export interface WebhookScreenProps {
  clientId: string;
  client?: ApiClient;
}

/**
 * S09 konfigurasi webhook dan S09a riwayat pengiriman satu client. Webhook yang belum pernah
 * diatur (404) adalah keadaan kosong, bukan galat. Secret tanda tangan hanya tampil sekali, saat
 * dibuat atau dirotasi.
 */
export function WebhookScreen({
  clientId,
  client: clientProp = api,
}: WebhookScreenProps): ReactNode {
  const { t, i18n } = useTranslation();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const fmt = useFormatter();
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.webhook'));
  const allowed = canViewClients(role);
  // Jendela 24 jam dihitung dari saat layar dibuka; muat ulang halaman untuk menggesernya.
  const [bukaPada] = useState(() => Date.now());
  const [rotating, setRotating] = useState(false);
  const [rotateBusy, setRotateBusy] = useState(false);
  const [rotateFailure, setRotateFailure] = useState<unknown>(null);
  const [secret, setSecret] = useState<WebhookSecret | null>(null);
  const [secretError, setSecretError] = useState<unknown>(null);

  const query = useQuery<{ client: Client; config: WebhookConfig | null }>(
    async (signal) => {
      const info = await client.getClient(clientId, { signal });
      try {
        return { client: info, config: await client.getWebhookConfig(clientId, { signal }) };
      } catch (error) {
        if (error instanceof ApiError && error.status === 404)
          return { client: info, config: null };
        throw error;
      }
    },
    `webhook:${clientId}`,
    { enabled: allowed },
  );
  useCrumbName(clientId, query.status === 'success' ? query.data.client.nama : undefined);
  const log = useQuery<WebhookLog[]>(
    // Desain S09 hanya memuat kegagalan pengiriman, tanpa saringan.
    (signal) => client.listWebhookLog(clientId, { hasil: 'gagal' }, { signal }),
    `webhook-log:${clientId}`,
    { enabled: allowed },
  );

  if (!allowed) return <Forbidden />;

  const data = query.status === 'success' ? query.data : null;
  const nama = data?.client.nama ?? '';
  const rows = log.status === 'success' ? log.data : [];
  const sehari = bukaPada - HARI_MS;
  const gagal24 = rows.filter(
    (r) => r.hasil !== 'terkirim' && new Date(r.sent_at).getTime() >= sehari,
  ).length;

  async function rotate(fromDialog: boolean) {
    if (rotateBusy) return;
    setRotateBusy(true);
    setRotateFailure(null);
    setSecretError(null);
    try {
      setSecret(await client.rotateWebhookSecret(clientId));
      setRotating(false);
    } catch (error) {
      if (fromDialog) setRotateFailure(error);
      else setSecretError(error);
    }
    setRotateBusy(false);
  }

  const ada = data?.config?.secret_versi != null;

  return (
    <section className="flex flex-col gap-6">
      {dialogMfa}
      <PageHeader title={t('webhook.page.title', { nama_client: nama })} titleRef={titleRef}>
        <ClientSubnav clientId={clientId} active="webhook" />
      </PageHeader>

      {query.status === 'loading' ? <LoadingState label={t('common.state.loading')} /> : null}
      {query.status === 'error' ? <QueryError error={query.error} onRetry={query.reload} /> : null}

      {data ? (
        <>
          {data.config === null ? (
            <InlineAlert tone="info">{t('clients.webhook.not_configured')}</InlineAlert>
          ) : null}
          <SectionCard>
            <ConfigForm
              key={`${data.config?.webhook_url ?? ''}|${data.config?.aktif ?? ''}`}
              client={client}
              clientId={clientId}
              config={data.config}
              onSaved={() => {
                snackbar.notify(t('webhook.snackbar.saved'));
                query.reload();
              }}
            >
              <div className="flex flex-col gap-2 rounded-medium bg-surface-container-low p-4">
                <h3 className="typescale-title-medium text-on-surface">
                  {t('webhook.secret.heading')}
                </h3>
                <p className="typescale-body-medium text-on-surface-variant">
                  {ada
                    ? t('webhook.secret.active_desc', { versi: data.config?.secret_versi })
                    : t('webhook.secret.desc')}
                </p>
                {secretError !== null ? (
                  <InlineAlert tone="error">
                    {errorMessage(t, i18n, secretError).message}
                  </InlineAlert>
                ) : null}
                <div>
                  {ada ? (
                    <Button variant="filled-tonal" onPress={() => setRotating(true)}>
                      {t('webhook.secret.rotate')}
                    </Button>
                  ) : (
                    <Button
                      variant="filled-tonal"
                      isDisabled={rotateBusy}
                      onPress={() => void rotate(false)}
                    >
                      {t('webhook.secret.create')}
                    </Button>
                  )}
                </div>
              </div>
            </ConfigForm>
          </SectionCard>
        </>
      ) : null}

      <SectionCard title={t('webhook.failures.heading')}>
        {gagal24 > 0 ? (
          <InlineAlert tone="warning">
            {t('webhook.failures.alert', { count: gagal24 })}
          </InlineAlert>
        ) : null}
        {log.status === 'loading' ? <LoadingState label={t('common.state.loading')} /> : null}
        {log.status === 'error' ? <QueryError error={log.error} onRetry={log.reload} /> : null}
        {log.status === 'success' && rows.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">
            {t('webhook.empty.no_failures')}
          </p>
        ) : null}
        {rows.length > 0 ? (
          <ScrollArea label={t('webhook.failures.heading')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('webhook.failures.heading')}</caption>
                <thead>
                  <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                    <th scope="col" className={TH}>
                      {t('webhook.col.time')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('webhook.col.queue_id')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('webhook.col.reason')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('webhook.col.note')}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <tr
                      key={`${row.request_id}|${row.sent_at}`}
                      className="border-b border-outline-variant"
                    >
                      <td data-label={t('webhook.col.time')} className={TD}>
                        {fmt.tanggalWaktu(row.sent_at)}
                      </td>
                      <td data-label={t('webhook.col.queue_id')} className={TD}>
                        <span className="sr-only">{row.request_id}</span>
                        <span aria-hidden="true" title={row.request_id} className="font-code">
                          {ringkasId(row.request_id)}
                        </span>
                      </td>
                      <td data-label={t('webhook.col.reason')} className={TD}>
                        {row.http_status != null
                          ? t('webhook.reason.http', { kode: row.http_status })
                          : null}
                        {row.error_class ? (
                          <span className="block">
                            {t(`clients.webhook.kelas.${row.error_class}`)}
                          </span>
                        ) : null}
                        {row.http_status == null && !row.error_class
                          ? t(`clients.webhook.hasil.${row.hasil}`)
                          : null}
                      </td>
                      <td data-label={t('webhook.col.note')} className={TD}>
                        {catatanRetry(row) === 'retryable' ? t('webhook.note.retryable') : null}
                        {catatanRetry(row) === 'final' ? t('webhook.note.not_resent') : null}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        ) : null}
      </SectionCard>

      {rotating ? (
        <RotateDialog
          namaClient={nama}
          busy={rotateBusy}
          failure={rotateFailure}
          onConfirm={() => void rotate(true)}
          onClose={() => setRotating(false)}
        />
      ) : null}
      {secret ? (
        <OnceSecretDialog
          title={t('webhook.created.title', { nama_client: nama })}
          fieldLabel={t('webhook.created.field')}
          value={secret.secret}
          onDone={() => {
            setSecret(null);
            // Muat ulang setelah dialog tutup: mengganti kartu konfigurasi akan membuang isian yang belum disimpan.
            query.reload();
          }}
        />
      ) : null}
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}
