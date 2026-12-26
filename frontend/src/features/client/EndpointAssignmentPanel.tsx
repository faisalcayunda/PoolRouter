import { useId, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { ApiClient, DownstreamPool, Endpoint, Provider } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Checkbox } from '../../components/m3/Checkbox';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Skeleton } from '../../components/m3/Skeleton';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { EmptyState, errorMessage, QueryError } from '../common/page';
import { useQuery } from '../common/useQuery';
import { LinkButton } from '../provider/LinkButton';
import { dicabut, perluKonfirmasi, samaSet, type KonfirmasiPenugasan } from './endpointAssignment';
import { useMfaSegar } from '../auth/useMfaSegar';

interface PanelData {
  assigned: string[];
  endpoints: Endpoint[];
  providers: Provider[];
  pools: DownstreamPool[];
}

interface Row {
  id: string;
  nama: string;
  /** Nama provider, teks sekunder di bawah `nama` endpoint. */
  provider: string | null;
  pool: string | null;
  aktif: boolean | null;
}

/** Kerangka pemuatan: baris kotak centang palsu, bukan spinner tunggal. */
function PanelSkeleton({ label }: { label: string }) {
  return (
    <div role="status" aria-live="polite" className="flex flex-col gap-3">
      <div aria-hidden="true" className="flex flex-col gap-3">
        {[0, 1, 2].map((i) => (
          <div key={i} className="flex items-center gap-3">
            <Skeleton className="h-4.5 w-4.5" />
            <Skeleton className="h-4 w-[40%]" />
          </div>
        ))}
      </div>
      <p className="typescale-body-medium text-on-surface-variant">{label}</p>
    </div>
  );
}

/**
 * Penugasan endpoint untuk satu client (platform admin). Membaca penugasan sekarang dan semua
 * endpoint, menampilkan kotak centang, dan menyimpan set lengkap lewat satu PUT. Perubahan yang
 * mencabut akses (termasuk mengosongkan set) meminta konfirmasi dengan dampaknya dulu.
 */
export function EndpointAssignmentPanel({
  client,
  clientId,
  onSaved,
}: {
  client: ApiClient;
  clientId: string;
  /** Pemanggil menampilkan Snackbar sukses; panel hanya melapor. */
  onSaved: () => void;
}): ReactNode {
  const { t } = useTranslation();
  const headingId = useId();
  const query = useQuery<PanelData>(async (signal) => {
    const [assigned, endpoints, providers, pools] = await Promise.all([
      client.getClientEndpoints(clientId, { signal }),
      client.listEndpoints({ signal }),
      client.listProviders({ signal }),
      client.listDownstreamPools({ signal }),
    ]);
    return { assigned: assigned.endpoint_ids, endpoints, providers, pools };
  }, `client-endpoints:${clientId}`);

  return (
    <section
      aria-labelledby={headingId}
      className="flex flex-col gap-4 border-t border-outline-variant pt-6"
    >
      <div className="flex flex-col gap-1">
        <h2 id={headingId} className="typescale-title-large text-brand-navy">
          {t('clients.endpoints.title')}
        </h2>
        <p className="typescale-body-medium text-on-surface-variant">
          {t('clients.endpoints.description')}
        </p>
      </div>

      {query.status === 'loading' ? <PanelSkeleton label={t('common.state.loading')} /> : null}
      {query.status === 'error' ? <QueryError error={query.error} onRetry={query.reload} /> : null}
      {query.status === 'success' ? (
        <PanelForm
          // Pemuatan ulang menghasilkan data baru: form dimulai lagi dari penugasan tersimpan.
          key={query.data.assigned.join('|')}
          client={client}
          clientId={clientId}
          data={query.data}
          onSaved={onSaved}
        />
      ) : null}
    </section>
  );
}

function PanelForm({
  client: clientProp,
  clientId,
  data,
  onSaved,
}: {
  client: ApiClient;
  clientId: string;
  data: PanelData;
  onSaved: () => void;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const [saved, setSaved] = useState<ReadonlySet<string>>(() => new Set(data.assigned));
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set(data.assigned));
  const [confirming, setConfirming] = useState<KonfirmasiPenugasan>(null);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);

  const providerName = (id: string) => data.providers.find((p) => p.provider_id === id)?.nama ?? id;
  const poolName = (id: string) =>
    data.pools.find((p) => p.downstream_pool_id === id)?.nama ?? null;
  const rows: Row[] = data.endpoints.map((e) => ({
    id: e.endpoint_id,
    nama: e.nama,
    provider: providerName(e.provider_id),
    pool: poolName(e.downstream_pool_id),
    aktif: e.aktif,
  }));
  // Penugasan ke endpoint yang tidak ada di daftar tetap tampil, supaya tidak hilang diam-diam.
  for (const id of data.assigned) {
    if (!rows.some((r) => r.id === id))
      rows.push({ id, nama: id, provider: null, pool: null, aktif: null });
  }
  const nameOf = (id: string) => rows.find((r) => r.id === id)?.nama ?? id;

  const dirty = !samaSet(saved, selected);
  const removed = dicabut(saved, selected);

  function toggle(id: string, on: boolean) {
    setFailure(null);
    setSelected((prev) => {
      const next = new Set(prev);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  }

  async function kirim() {
    if (saving) return;
    setSaving(true);
    setFailure(null);
    try {
      await client.setClientEndpoints(clientId, { endpoint_ids: [...selected].sort() });
      setSaved(new Set(selected));
      setConfirming(null);
      onSaved();
    } catch (error) {
      setConfirming(null);
      setFailure(error);
    } finally {
      setSaving(false);
    }
  }

  function simpan() {
    if (!dirty || saving) return;
    const perlu = perluKonfirmasi(saved, selected);
    if (perlu) setConfirming(perlu);
    else void kirim();
  }

  if (rows.length === 0) {
    return (
      <EmptyState
        icon="dns"
        title={t('clients.endpoints.empty.title')}
        body={t('clients.endpoints.empty.body')}
        action={<LinkButton href="/endpoint">{t('clients.endpoints.empty.action')}</LinkButton>}
      />
    );
  }

  return (
    <div className="flex flex-col gap-4">
      {dialogMfa}
      {failure !== null ? (
        <InlineAlert tone="error" live="assertive">
          {errorMessage(t, i18n, failure).message}
        </InlineAlert>
      ) : null}

      <ul aria-label={t('clients.endpoints.list_aria')} className="flex flex-col">
        {rows.map((row) => (
          <li key={row.id} className="border-b border-outline-variant last:border-b-0">
            <Checkbox
              isSelected={selected.has(row.id)}
              isDisabled={saving}
              onChange={(on) => toggle(row.id, on)}
              className="w-full py-3"
            >
              <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">
                <span className="flex min-w-0 flex-col">
                  <span className="typescale-body-large break-words text-on-surface">
                    {row.nama}
                  </span>
                  {row.provider ? (
                    <span className="typescale-body-small text-on-surface-variant">
                      {row.provider}
                    </span>
                  ) : null}
                  <span className="typescale-body-small text-on-surface-variant">
                    {row.pool
                      ? t('clients.endpoints.pool', { nama: row.pool })
                      : t('clients.endpoints.pool_unknown')}
                  </span>
                </span>
                {row.aktif !== null ? (
                  <StatusLabel tone={row.aktif ? 'success' : 'neutral'}>
                    {row.aktif ? t('common.state.active') : t('endpoint.list.inactive')}
                  </StatusLabel>
                ) : null}
              </span>
            </Checkbox>
          </li>
        ))}
      </ul>

      <div className="flex flex-wrap items-center gap-3">
        <Button isDisabled={!dirty || saving} onPress={simpan}>
          {saving ? t('clients.endpoints.saving') : t('clients.endpoints.save')}
        </Button>
        <Button variant="text" isDisabled={!dirty || saving} onPress={() => setSelected(saved)}>
          {t('clients.endpoints.reset')}
        </Button>
        <p
          role="status"
          className="typescale-body-medium flex flex-wrap items-center gap-3 text-on-surface-variant"
        >
          <span>
            {t('clients.endpoints.selected_count', { dipilih: selected.size, total: rows.length })}
          </span>
          {dirty ? <StatusLabel tone="warning">{t('clients.endpoints.dirty')}</StatusLabel> : null}
        </p>
      </div>

      {confirming ? (
        <Dialog
          isOpen
          onOpenChange={(open) => {
            if (!open && !saving) setConfirming(null);
          }}
          title={t('clients.endpoints.confirm.title')}
          closeLabel={t('common.close')}
          scrollLabel={t('common.dialog_body')}
          footer={
            <>
              <Button variant="text" isDisabled={saving} onPress={() => setConfirming(null)}>
                {t('common.action.cancel')}
              </Button>
              <Button destructive isDisabled={saving} onPress={() => void kirim()}>
                {saving ? t('clients.endpoints.saving') : t('clients.endpoints.confirm.action')}
              </Button>
            </>
          }
        >
          <div className="flex flex-col gap-3 pt-2">
            <p className="font-medium text-on-surface">
              {confirming === 'kosong'
                ? t('clients.endpoints.confirm.empty_headline')
                : t('clients.endpoints.confirm.remove_headline', { jumlah: removed.length })}
            </p>
            <p>
              {confirming === 'kosong'
                ? t('clients.endpoints.confirm.empty_body')
                : t('clients.endpoints.confirm.remove_body')}
            </p>
            {removed.length > 0 ? (
              <ul
                aria-label={t('clients.endpoints.confirm.removed_aria')}
                className="list-disc pl-5"
              >
                {removed.map((id) => (
                  <li key={id}>{nameOf(id)}</li>
                ))}
              </ul>
            ) : null}
          </div>
        </Dialog>
      ) : null}
    </div>
  );
}
