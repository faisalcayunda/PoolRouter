import { useState, type ReactNode } from 'react';
import { Link } from 'react-aria-components';
import { useTranslation } from 'react-i18next';
import {
  api,
  type ApiClient,
  type KuotaTracker,
  type Provider,
  type UpstreamPool,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { Icon, icons, type IconComponent } from '../../icons';
import { MetricCard } from '../common/MetricCard';
import { LinearProgress } from '../../components/m3/LinearProgress';
import { Select, SelectItem } from '../../components/m3/Select';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { useFormatter } from '../../i18n/useFormatter';
import type { MessageId } from '../../i18n/types';
import { FilterBar, SELECT_FILL } from '../common/layout';
import { PageHeader, EmptyState, LoadingState, QueryError } from '../common/page';
import { useQuery } from '../common/useQuery';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';

type Level = 'ok' | 'low' | 'out';

/**
 * Sync-share level thresholds. The number is always printed beside the bar — colour never carries
 * the status alone (section 8, "Kuota: persen di teks, bukan hanya warna").
 */
const HIGH_WATERMARK = 0.8;

function levelOf(used: number, limit: number): Level {
  // A limit of 0 allows no sync request at all, so any sync use already exceeds it.
  if (!limit) return used > 0 ? 'out' : 'ok';
  const fraction = used / limit;
  if (fraction >= 1) return 'out';
  return fraction >= HIGH_WATERMARK ? 'low' : 'ok';
}

const TONE: Record<Level, 'success' | 'warning' | 'error'> = {
  ok: 'success',
  low: 'warning',
  out: 'error',
};

/**
 * The tracker reports a 0–1 ratio; `LinearProgress` is an M3/ARIA progress bar, whose value scale
 * is 0–100. Passing the ratio straight through painted an empty bar next to "Terpakai 33%".
 * Clamped so an over-quota row (sisa above kuota_efektif) never reports more than 100%.
 */
function toPercent(fraction: number): number {
  return Math.min(100, Math.max(0, fraction * 100));
}

/** Kartu isi: container, radius 12, padding 24. */
const CARD = 'flex flex-col gap-3 p-6';

/** Kartu metrik: ikon + judul, angka besar + "dari N", bilah 8 px, lalu satu baris keterangan. */
function QuotaMetricCard({
  icon,
  label,
  used,
  total,
  caption,
}: {
  icon: IconComponent;
  label: string;
  used: number;
  total: number;
  caption: string;
}) {
  const { t } = useTranslation();
  const format = useFormatter();
  return (
    <MetricCard
      icon={icon}
      title={label}
      titleAs="h3"
      value={format.angka(used)}
      valueNote={t('quota.page.limit_of', { total })}
    >
      <LinearProgress size="large" value={toPercent(total ? used / total : 0)} aria-label={label} />
      <p className="typescale-body-medium text-on-surface-variant">{caption}</p>
    </MetricCard>
  );
}

function PoolQuota({ row }: { row: KuotaTracker }) {
  const { t } = useTranslation();
  const format = useFormatter();
  const used = row.kuota_efektif - row.sisa_periode;
  const usedFraction = row.kuota_efektif ? used / row.kuota_efektif : 0;
  // `porsi_sync_maks` is an absolute count of sync requests per hour
  // (floor(rate_limit_per_jam * porsi_sync_maks) on the server), not a fraction.
  const syncLimit = row.porsi_sync_maks;
  const syncFraction = syncLimit ? row.terpakai_sync_jam_berjalan / syncLimit : 0;
  const level = levelOf(row.terpakai_sync_jam_berjalan, syncLimit);
  const hourLeft = Math.max(0, row.rate_limit_per_jam - row.terpakai_jam_berjalan);
  const hourFraction = row.rate_limit_per_jam
    ? row.terpakai_jam_berjalan / row.rate_limit_per_jam
    : 0;
  // The hour counters are for the hour that contains `dihitung_pada`. `periode_mulai` is the start
  // of the quota day, so using it showed 00.00-01.00 in the afternoon. Whole-hour zones (WIB is
  // UTC+7) share their hour boundaries with UTC, so flooring the instant is enough.
  const startOfHour = new Date(Math.floor(Date.parse(row.dihitung_pada) / 3600_000) * 3600_000);
  const endOfHour = new Date(startOfHour.getTime() + 3600_000);

  return (
    <div className="flex flex-col gap-6">
      <div className="grid grid-cols-1 gap-6 expanded:grid-cols-2">
        <QuotaMetricCard
          icon={icons.dataUsage}
          label={t('quota.page.today')}
          used={used}
          total={row.kuota_efektif}
          caption={`${t('quota.page.used_left', {
            persen: Math.round(usedFraction * 100),
            sisa: row.sisa_periode,
          })} · ${t('quota.page.reset_at', { waktu: format.jam(row.periode_selesai) })}`}
        />
        <QuotaMetricCard
          icon={icons.refresh}
          label={t('quota.page.hour', { rentang: format.hourRange(startOfHour, endOfHour) })}
          used={row.terpakai_jam_berjalan}
          total={row.rate_limit_per_jam}
          caption={t('quota.page.used_left', {
            persen: Math.round(hourFraction * 100),
            sisa: hourLeft,
          })}
        />
      </div>

      <div className="grid grid-cols-1 items-stretch gap-6">
        <Card variant="container" className={CARD}>
          <div className="flex items-center justify-between gap-2">
            <h3 className="typescale-title-medium text-on-surface">
              {t('quota.page.sync_heading')}
            </h3>
            <StatusLabel tone={TONE[level]} icon={null}>
              {t(`quota.level.${level}` as MessageId)}
            </StatusLabel>
          </div>
          <p className="typescale-body-medium text-on-surface-variant">
            {t('quota.page.sync_used', {
              terpakai: row.terpakai_sync_jam_berjalan,
              batas: syncLimit,
              // One decimal so a small share (6 of 1.800) reads 0,3% instead of a misleading 0%.
              persen: Math.round(syncFraction * 1000) / 10,
            })}
          </p>
          <LinearProgress
            size="large"
            value={toPercent(syncFraction)}
            aria-label={t('quota.page.sync_heading')}
          />
          <p className="typescale-body-medium text-on-surface-variant">{t('quota.page.note')}</p>
        </Card>
      </div>
    </div>
  );
}

export interface QuotaScreenProps {
  client?: ApiClient;
}

/**
 * Quota tracker (US-12, KP-07). Read-only and computed from the database, not Redis; the screen
 * therefore says so in the footnote and never offers a refresh interval of its own beyond the
 * explicit "Muat ulang".
 */
export function QuotaScreen({ client = api }: QuotaScreenProps): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  useDocumentTitle(t('title.page.quota'));

  const [poolId, setPoolId] = useState<string>('semua');

  const pools = useQuery<UpstreamPool[]>((signal) => client.upstreamPools({ signal }), 'pools');
  // The pool contract has no name; the provider it points at is the closest label (as
  // DownstreamListScreen does for upstream names). A failed lookup falls back to the short id.
  const providers = useQuery<Provider[]>(
    async (signal) => client.listProviders({ signal }),
    'quota-providers',
  );
  // Both lists only feed labels: anything but an array (failed load, odd body) means "no names".
  const poolOptions = pools.status === 'success' && Array.isArray(pools.data) ? pools.data : [];
  const providerNames = new Map(
    (providers.status === 'success' && Array.isArray(providers.data) ? providers.data : []).map(
      (p) => [p.provider_id, p.nama],
    ),
  );
  const poolLabel = (poolId: string): string => {
    const pool = poolOptions.find((p) => p.upstream_pool_id === poolId);
    return (pool && providerNames.get(pool.provider_id)) || poolId.slice(0, 8);
  };
  const quota = useQuery<KuotaTracker[]>(
    (signal) => client.kuota(poolId === 'semua' ? undefined : poolId, { signal }),
    `quota:${poolId}`,
  );

  /**
   * Section 7: a failed reload keeps the last good numbers on screen with the timestamp they were
   * read at. `useQuery` clears `data` on error, so the last successful result is remembered here.
   */
  const [snapshot, setSnapshot] = useState<{ rows: KuotaTracker[]; at: string } | null>(null);
  const liveRows = quota.status === 'success' ? quota.data : [];
  // Adjusting state while rendering (React's documented pattern) avoids an effect that would flash
  // the error state for one frame before the snapshot is restored.
  if (quota.status === 'success' && liveRows !== snapshot?.rows) {
    setSnapshot({ rows: liveRows, at: new Date().toISOString() });
  }
  const staleSince = quota.status === 'error' && snapshot ? snapshot.at : null;
  const rows = liveRows.length > 0 ? liveRows : (snapshot?.rows ?? []);

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={t('quota.page.title')}
        subtitle={
          rows.length === 1
            ? t('quota.page.meta', {
                nama_pool: poolLabel(rows[0]!.upstream_pool_id),
                waktu: format.tanggalWaktu(rows[0]!.dihitung_pada),
              })
            : undefined
        }
        titleRef={titleRef}
        actions={
          <Button
            variant="outlined"
            onPress={() => {
              pools.reload();
              quota.reload();
            }}
          >
            <Icon icon={icons.refresh} aria-hidden="true" />
            {t('quota.page.reload')}
          </Button>
        }
      />

      {/* Spec §6: pemilih pool di baris filter dalam kartu, bukan melayang di bawah judul. */}
      <Card variant="container" className="p-4 large:p-6">
        <FilterBar>
          <Select
            className={`expanded:w-60 ${SELECT_FILL}`}
            label={t('quota.page.pool_filter')}
            selectedKey={poolId}
            onSelectionChange={(key) => {
              if (key !== null) setPoolId(String(key));
            }}
          >
            <SelectItem id="semua">{t('common.action.all')}</SelectItem>
            {poolOptions.map((pool) => (
              <SelectItem key={pool.upstream_pool_id} id={pool.upstream_pool_id}>
                {poolLabel(pool.upstream_pool_id)}
              </SelectItem>
            ))}
          </Select>
        </FilterBar>
      </Card>

      {quota.status === 'loading' ? <LoadingState label={t('common.state.loading')} /> : null}
      {quota.status === 'error' ? <QueryError error={quota.error} onRetry={quota.reload} /> : null}

      {/* Stale data after a failed reload: the numbers stay, with the time they were last read. */}
      {quota.status === 'error' && staleSince !== null && rows.length > 0 ? (
        <p role="status" className="typescale-body-medium text-on-surface-variant">
          {t('quota.page.stale', { waktu: format.tanggalWaktu(staleSince) })}
        </p>
      ) : null}

      {rows.length > 0 ? (
        <div className="flex flex-col gap-8">
          {rows.map((row) => (
            <div
              key={`${row.upstream_pool_id}-${row.periode_mulai}`}
              className="flex flex-col gap-4"
            >
              {rows.length > 1 ? (
                <h2 className="typescale-title-large text-brand-navy">
                  {t('quota.page.meta', {
                    nama_pool: poolLabel(row.upstream_pool_id),
                    waktu: format.tanggalWaktu(row.dihitung_pada),
                  })}
                </h2>
              ) : null}
              <PoolQuota row={row} />
            </div>
          ))}
        </div>
      ) : quota.status === 'success' ? (
        <div className="flex flex-col gap-2">
          <EmptyState title={t('upstream.empty.title')} body={t('upstream.empty.body')} />
          {/* Section 7 empty state: point at the screen that creates the missing pool (S06). */}
          <div>
            <Link
              href="/upstream"
              className="m3-focus typescale-label-large rounded-small text-accent underline-offset-2 hover:underline m3-link-target"
            >
              {t('quota.page.empty_action')}
            </Link>
          </div>
        </div>
      ) : null}
    </section>
  );
}
