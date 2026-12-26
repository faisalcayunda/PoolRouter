import { useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-aria-components';
import { useTranslation } from 'react-i18next';
import {
  api,
  ApiError,
  type ApiClient,
  type Dashboard,
  type DashboardUpstreamPool,
  type RentangDashboard,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Radio, RadioGroup } from '../../components/m3/Radio';
import { Select, SelectItem } from '../../components/m3/Select';
import { Icon, icons, type IconComponent } from '../../icons';
import { useFormatter } from '../../i18n/useFormatter';
import type { MessageId } from '../../i18n/types';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { FilterBar, SELECT_FILL } from '../common/layout';
import { MetricCard } from '../common/MetricCard';
import { EmptyState, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';
import { Forbidden } from '../provider/Forbidden';
import { KeadaanLabel } from '../pool/KesehatanAkun';
import { IssueBreakdown } from './IssueBreakdown';
import { RecentIssuesFeed } from './RecentIssuesFeed';
import { TrafficCharts } from './TrafficCharts';

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-top';

const RENTANG: readonly RentangDashboard[] = ['15m', '1h', '6h', '24h', '7d'];
const REFRESH_MS = { off: 0, '15s': 15_000, '30s': 30_000 } as const;
type AutoRefresh = keyof typeof REFRESH_MS;

const HASIL_WEBHOOK = [
  'terkirim',
  'gagal_http',
  'gagal_jaringan',
  'ditolak_allowlist',
  'gagal_internal',
] as const;

function NoData(): ReactNode {
  const { t } = useTranslation();
  return <span className="text-on-surface-variant">{t('dashboard.no_data')}</span>;
}

function Count({ value }: { value: number | null }): ReactNode {
  const format = useFormatter();
  return value === null ? <NoData /> : <>{format.angka(value)}</>;
}

function Now(): ReactNode {
  const { t } = useTranslation();
  return (
    <span className="typescale-label-small rounded-full bg-surface-container px-2 py-0.5 font-normal text-on-surface-variant">
      {t('dashboard.now')}
    </span>
  );
}

function useDurasi(): (detik: number) => string {
  const { t } = useTranslation();
  const format = useFormatter();
  return (detik) => {
    const total = Math.round(detik);
    const parts: string[] = [];
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    if (h > 0) parts.push(t('dashboard.duration.hour', { n: format.angka(h) }));
    if (m > 0) parts.push(t('dashboard.duration.minute', { n: format.angka(m) }));
    if (s > 0) parts.push(t('dashboard.duration.second', { n: format.angka(s) }));
    return parts.length > 0
      ? parts.slice(0, 2).join(' ')
      : t('dashboard.duration.second', { n: 0 });
  };
}

function CountCard({
  icon,
  title,
  note,
  value,
  display,
  now = false,
}: {
  icon: IconComponent;
  title: string;
  note?: string;
  value?: number | null;
  display?: string | null;
  now?: boolean;
}) {
  const format = useFormatter();
  const rendered =
    display !== undefined ? (
      display === null ? (
        <span className="typescale-title-medium text-on-surface-variant">
          <NoData />
        </span>
      ) : (
        display
      )
    ) : value === null || value === undefined ? (
      <span className="typescale-title-medium text-on-surface-variant">
        <NoData />
      </span>
    ) : (
      format.angka(value)
    );
  return (
    <MetricCard
      icon={icon}
      title={title}
      titleAs="h3"
      pill={now ? <Now /> : undefined}
      value={rendered}
    >
      {note ? <p className="typescale-body-medium text-on-surface-variant">{note}</p> : null}
    </MetricCard>
  );
}

function PoolRow({ pool }: { pool: DashboardUpstreamPool }) {
  const { t } = useTranslation();
  const format = useFormatter();
  const colNama = t('dashboard.pools.col.pool');
  const colPercobaan = t('dashboard.pools.col.attempts');
  const colHttp = t('dashboard.pools.col.http_split');
  const colLatensi = t('dashboard.pools.col.p95');
  const colGalat = t('dashboard.pools.col.errors');
  const colKeadaan = t('dashboard.pools.col.state');
  const colAntrean = `${t('dashboard.pools.col.queue')} (${t('dashboard.now')})`;
  const colUmur = `${t('dashboard.pools.col.oldest')} (${t('dashboard.now')})`;
  const durasi = useDurasi();
  return (
    <tr className="border-b border-outline-variant text-on-surface">
      <td data-label={colNama} className={TD}>
        <span className="break-words font-medium">{pool.nama}</span>
      </td>
      <td data-label={colPercobaan} className={TD}>
        <div>
          <Count value={pool.percobaan} />
        </div>
        {pool.tingkat_berhasil_persen !== null ? (
          <div className="typescale-label-small text-on-surface-variant">
            {pool.tingkat_berhasil_persen.toFixed(1)}% {t('dashboard.kpi.ok_short')}
          </div>
        ) : null}
      </td>
      <td data-label={colHttp} className={TD}>
        <div className="typescale-label-small flex flex-col gap-0.5">
          <span>{t('dashboard.pools.http_2xx', { n: format.angka(pool.http_2xx) })}</span>
          <span>{t('dashboard.pools.http_4xx', { n: format.angka(pool.http_4xx) })}</span>
          <span>{t('dashboard.pools.http_5xx', { n: format.angka(pool.http_5xx) })}</span>
          <span>
            {t('dashboard.pools.no_http')}: {format.angka(pool.tanpa_http)}
          </span>
        </div>
      </td>
      <td data-label={colLatensi} className={TD}>
        {pool.latensi_p95_ms === null ? <NoData /> : `${format.angka(pool.latensi_p95_ms)} ms`}
      </td>
      <td data-label={colGalat} className={TD}>
        {pool.galat === null ? (
          <NoData />
        ) : pool.galat.length === 0 ? (
          <span className="text-on-surface-variant">{t('dashboard.pools.no_errors')}</span>
        ) : (
          <ul className="flex flex-col gap-0.5">
            {pool.galat.map((g) => (
              <li key={g.error_class}>
                {t(`dashboard.galat.${g.error_class}` as MessageId)}: {format.angka(g.jumlah)}
              </li>
            ))}
          </ul>
        )}
      </td>
      <td data-label={colAntrean} className={TD}>
        <ul className="flex flex-col gap-0.5">
          {(['queued', 'dispatched', 'in_flight'] as const).map((status) => (
            <li key={status}>
              {t(`dashboard.queue.${status}`)}: <Count value={pool.antrean[status]} />
            </li>
          ))}
        </ul>
      </td>
      <td data-label={colUmur} className={TD}>
        {pool.umur_tertua_detik === null ? <NoData /> : durasi(pool.umur_tertua_detik)}
      </td>
      <td data-label={colKeadaan} className={TD}>
        {pool.keadaan === null ? (
          <NoData />
        ) : (
          <div className="flex flex-col gap-1">
            <KeadaanLabel keadaan={pool.keadaan} />
            {pool.gagal_beruntun ? (
              <span className="typescale-label-small text-on-surface-variant">
                {t('dashboard.pools.consecutive_fail', { n: pool.gagal_beruntun })}
              </span>
            ) : null}
            {pool.galat_terakhir ? (
              <span className="typescale-label-small font-code text-on-surface-variant">
                {pool.galat_terakhir}
              </span>
            ) : null}
          </div>
        )}
      </td>
    </tr>
  );
}

function Pools({ pools }: { pools: DashboardUpstreamPool[] }) {
  const { t } = useTranslation();
  if (pools.length === 0) {
    return (
      <Card variant="container" className="p-6">
        <EmptyState
          title={t('dashboard.empty.title')}
          body={t('dashboard.empty.body')}
          icon="dns"
        />
      </Card>
    );
  }
  return (
    <Card variant="container" className="overflow-hidden">
      <ScrollArea label={t('dashboard.pools.heading')}>
        <div className="table-card">
          <table className="w-full border-collapse text-left">
            <caption className="sr-only">{t('dashboard.pools.heading')}</caption>
            <thead>
              <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.pool')}
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.attempts')}
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.http_split')}
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.p95')}
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.errors')}
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.queue')} <Now />
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.oldest')} <Now />
                </th>
                <th scope="col" className={TH}>
                  {t('dashboard.pools.col.state')} <Now />
                </th>
              </tr>
            </thead>
            <tbody>
              {pools.map((pool) => (
                <PoolRow key={pool.upstream_pool_id} pool={pool} />
              ))}
            </tbody>
          </table>
        </div>
      </ScrollArea>
    </Card>
  );
}

function KpiStrip({ data }: { data: Dashboard }) {
  const { t } = useTranslation();
  const format = useFormatter();
  const r = data.ringkasan;
  const latencyText =
    r.latensi_p50_ms === null && r.latensi_p95_ms === null
      ? null
      : `${r.latensi_p50_ms ?? '—'} / ${r.latensi_p95_ms ?? '—'} ms`;

  return (
    <section aria-labelledby="dash-kpi" className="flex flex-col gap-3">
      <h2 id="dash-kpi" className="typescale-title-large text-brand-navy">
        {t('dashboard.kpi.heading')}
      </h2>
      <div className="grid grid-cols-1 gap-4 medium:grid-cols-2 large:grid-cols-5">
        <CountCard
          icon={icons.api}
          title={t('dashboard.kpi.total_requests')}
          note={t('dashboard.kpi.attempts_note', { n: format.angka(r.total_percobaan) })}
          value={r.total_permintaan}
        />
        <CountCard
          icon={icons.check}
          title={t('dashboard.kpi.success_rate')}
          display={
            r.tingkat_berhasil_persen === null ? null : `${r.tingkat_berhasil_persen.toFixed(1)}%`
          }
          note={t('dashboard.kpi.succeeded_note', { n: format.angka(r.berhasil) })}
        />
        <CountCard
          icon={icons.error}
          title={t('dashboard.kpi.upstream_errors')}
          value={r.gagal_upstream}
        />
        <CountCard
          icon={icons.warning}
          title={t('dashboard.kpi.gate_rejected')}
          value={r.ditolak_gerbang}
        />
        <CountCard
          icon={icons.dataUsage}
          title={t('dashboard.kpi.latency')}
          display={latencyText}
          note={t('dashboard.kpi.queue_note', { n: format.angka(r.antrean_aktif) })}
          now
        />
      </div>
    </section>
  );
}

function Summary({ data }: { data: Dashboard }) {
  const { t } = useTranslation();
  return (
    <>
      <section aria-labelledby="dash-dlq" className="flex flex-col gap-3">
        <h2 id="dash-dlq" className="typescale-title-large text-brand-navy">
          {t('dashboard.summary.heading')}
        </h2>
        <div className="grid grid-cols-1 gap-6 medium:grid-cols-2 large:grid-cols-3">
          <CountCard
            icon={icons.error}
            title={t('dashboard.dlq.title')}
            note={t('dashboard.dlq.note')}
            value={data.dlq_pesan}
            now
          />
          <CountCard
            icon={icons.refresh}
            title={t('dashboard.data_balikan.pending')}
            note={t('dashboard.data_balikan.pending_note')}
            value={data.data_balikan.tertunda}
            now
          />
          <CountCard
            icon={icons.warning}
            title={t('dashboard.data_balikan.failed')}
            note={t('dashboard.data_balikan.failed_note')}
            value={data.data_balikan.gagal_permanen}
          />
        </div>
      </section>
      <section aria-labelledby="dash-webhook" className="flex flex-col gap-3">
        <h2 id="dash-webhook" className="typescale-title-large text-brand-navy">
          {t('dashboard.webhook.heading')}
        </h2>
        <div className="grid grid-cols-1 gap-6 medium:grid-cols-2 large:grid-cols-3">
          {HASIL_WEBHOOK.map((hasil) => (
            <CountCard
              key={hasil}
              icon={icons.api}
              title={t(`clients.webhook.hasil.${hasil}`)}
              value={data.webhook[hasil]}
            />
          ))}
        </div>
      </section>
    </>
  );
}

export interface DashboardScreenProps {
  client?: ApiClient;
}

export function DashboardScreen({ client = api }: DashboardScreenProps): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  useDocumentTitle(t('title.page.dashboard'));
  const allowed = role === null || role === 'platform_admin' || role === 'operator';

  const [rentang, setRentang] = useState<RentangDashboard>('1h');
  const [clientId, setClientId] = useState<string>('');
  const [poolId, setPoolId] = useState<string>('');
  const [endpointId, setEndpointId] = useState<string>('');
  const [autoRefresh, setAutoRefresh] = useState<AutoRefresh>('off');

  const queryParams = {
    rentang,
    ...(clientId ? { client_id: clientId } : {}),
    ...(poolId ? { upstream_pool_id: poolId } : {}),
    ...(endpointId ? { endpoint_id: endpointId } : {}),
  };

  const [lastFilterOpts, setLastFilterOpts] = useState<Dashboard['filter_opsi'] | null>(null);

  const query = useQuery<Dashboard>(
    async (signal) => {
      const res = await client.getDashboard(
        clientId || poolId || endpointId ? queryParams : rentang,
        { signal },
      );
      setLastFilterOpts(res.filter_opsi);
      return res;
    },
    `dashboard:${rentang}:${clientId}:${poolId}:${endpointId}`,
    { enabled: allowed },
  );

  const { reload } = query;

  useEffect(() => {
    const ms = REFRESH_MS[autoRefresh];
    if (!allowed || ms <= 0) return;
    const id = window.setInterval(() => {
      reload();
    }, ms);
    return () => window.clearInterval(id);
  }, [allowed, autoRefresh, reload]);

  if (!allowed) return <Forbidden />;

  const unavailable =
    query.status === 'error' && query.error instanceof ApiError
      ? query.error.status === 503
      : false;

  const opts = query.data?.filter_opsi ?? lastFilterOpts;

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={t('dashboard.page.title')}
        subtitle={t('dashboard.page.subtitle')}
        titleRef={titleRef}
        actions={
          <div className="flex flex-wrap items-end gap-3">
            <Select
              label={t('dashboard.auto_refresh.label')}
              selectedKey={autoRefresh}
              onSelectionChange={(k) => setAutoRefresh((k as AutoRefresh) ?? 'off')}
            >
              <SelectItem id="off" textValue={t('dashboard.auto_refresh.off')}>
                {t('dashboard.auto_refresh.off')}
              </SelectItem>
              <SelectItem id="15s" textValue="15s">
                15s
              </SelectItem>
              <SelectItem id="30s" textValue="30s">
                30s
              </SelectItem>
            </Select>
            <Button variant="outlined" onPress={query.reload} className="h-10">
              <Icon icon={icons.refresh} aria-hidden="true" />
              {t('dashboard.page.reload')}
            </Button>
          </div>
        }
      />

      <Card variant="container" className="p-4 large:p-6">
        <FilterBar>
          <RadioGroup
            label={t('dashboard.rentang.legend')}
            value={rentang}
            onChange={(value) => setRentang(value as RentangDashboard)}
            orientation="horizontal"
          >
            <div className="flex flex-wrap gap-x-6 gap-y-1">
              {RENTANG.map((value) => (
                <Radio key={value} value={value} className="m3-hit">
                  {t(`dashboard.rentang.${value}`)}
                </Radio>
              ))}
            </div>
          </RadioGroup>

          {opts ? (
            <div className="grid grid-cols-1 gap-3 pt-2 medium:grid-cols-3">
              <Select
                label={t('dashboard.filter.client')}
                selectedKey={clientId}
                onSelectionChange={(k) => setClientId(String(k ?? ''))}
                className={SELECT_FILL}
              >
                <SelectItem id="" textValue={t('dashboard.filter.all')}>
                  {t('dashboard.filter.all')}
                </SelectItem>
                {opts.clients.map((c) => (
                  <SelectItem key={c.id} id={c.id} textValue={c.nama}>
                    {c.nama}
                  </SelectItem>
                ))}
              </Select>
              <Select
                label={t('dashboard.filter.pool')}
                selectedKey={poolId}
                onSelectionChange={(k) => setPoolId(String(k ?? ''))}
                className={SELECT_FILL}
              >
                <SelectItem id="" textValue={t('dashboard.filter.all')}>
                  {t('dashboard.filter.all')}
                </SelectItem>
                {opts.upstream_pools.map((p) => (
                  <SelectItem key={p.id} id={p.id} textValue={p.nama}>
                    {p.nama}
                  </SelectItem>
                ))}
              </Select>
              <Select
                label={t('dashboard.filter.endpoint')}
                selectedKey={endpointId}
                onSelectionChange={(k) => setEndpointId(String(k ?? ''))}
                className={SELECT_FILL}
              >
                <SelectItem id="" textValue={t('dashboard.filter.all')}>
                  {t('dashboard.filter.all')}
                </SelectItem>
                {opts.endpoints.map((e) => (
                  <SelectItem key={e.id} id={e.id} textValue={e.nama}>
                    {e.nama}
                  </SelectItem>
                ))}
              </Select>
            </div>
          ) : null}
        </FilterBar>
      </Card>

      {query.status === 'loading' ? <LoadingState label={t('common.state.loading')} /> : null}

      {unavailable ? (
        <div className="flex flex-col gap-4">
          <InlineAlert tone="error" live="polite" heading={t('dashboard.unavailable.title')}>
            {t('dashboard.unavailable.body')}
          </InlineAlert>
          <Button variant="filled" onPress={query.reload} className="self-end">
            {t('common.action.retry')}
          </Button>
        </div>
      ) : query.status === 'error' ? (
        <QueryError error={query.error} onRetry={query.reload} />
      ) : null}

      {query.status === 'success' ? (
        <>
          {!query.data.redis_tersedia ? (
            <InlineAlert tone="warning" live="polite" heading={t('dashboard.redis_degraded.title')}>
              {t('dashboard.redis_degraded.body')}
            </InlineAlert>
          ) : null}
          <p className="typescale-body-medium text-on-surface-variant">
            {t('dashboard.page.computed_at', {
              waktu: format.tanggalWaktu(query.data.dihitung_pada),
            })}
          </p>
          <KpiStrip data={query.data} />
          <section aria-labelledby="dash-charts" className="flex flex-col gap-3">
            <h2 id="dash-charts" className="typescale-title-large text-brand-navy">
              {t('dashboard.charts.section_heading')}
            </h2>
            <TrafficCharts series={query.data.deret_waktu} />
          </section>
          <section aria-labelledby="dash-pools" className="flex flex-col gap-3">
            <h2 id="dash-pools" className="typescale-title-large text-brand-navy">
              {t('dashboard.pools.heading')}
            </h2>
            <Pools pools={query.data.upstream_pools} />
          </section>
          <section aria-labelledby="dash-breakdown" className="flex flex-col gap-3">
            <h2 id="dash-breakdown" className="typescale-title-large text-brand-navy">
              {t('dashboard.breakdown.section_heading')}
            </h2>
            <IssueBreakdown data={query.data.rincian_masalah} />
          </section>
          <RecentIssuesFeed
            items={query.data.masalah_terbaru}
            canDrillDownLog={role === 'operator'}
          />
          <Summary data={query.data} />
          <p className="typescale-body-medium text-on-surface-variant">
            {t('dashboard.quota.note')}{' '}
            <Link
              href="/kuota"
              className="m3-focus typescale-label-large rounded-small text-accent underline-offset-2 hover:underline m3-link-target"
            >
              {t('dashboard.quota.link')}
            </Link>
          </p>
        </>
      ) : null}
    </section>
  );
}
