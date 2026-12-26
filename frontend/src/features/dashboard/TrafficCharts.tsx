import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { DashboardTitikWaktu } from '../../api/client';
import { Card } from '../../components/m3/Card';
import { useFormatter } from '../../i18n/useFormatter';

const W = 640;
const H = 180;
const PAD_L = 40;
const PAD_R = 12;
const PAD_T = 12;
const PAD_B = 26;
const PLOT_W = W - PAD_L - PAD_R;
const PLOT_H = H - PAD_T - PAD_B;

interface LatencyPoint {
  x: number;
  y: number;
}

function buildSegments(
  series: DashboardTitikWaktu[],
  pick: (p: DashboardTitikWaktu) => number | null,
  barStep: number,
  maxLatency: number,
): LatencyPoint[][] {
  const segs: LatencyPoint[][] = [];
  let cur: LatencyPoint[] = [];
  series.forEach((p, i) => {
    const val = pick(p);
    if (val === null) {
      if (cur.length > 0) {
        segs.push(cur);
        cur = [];
      }
      return;
    }
    const x = PAD_L + i * barStep + barStep / 2;
    const y = PAD_T + PLOT_H - (val / maxLatency) * PLOT_H;
    cur.push({ x: Number(x.toFixed(1)), y: Number(y.toFixed(1)) });
  });
  if (cur.length > 0) segs.push(cur);
  return segs;
}

export function TrafficCharts({ series }: { series: DashboardTitikWaktu[] }): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();

  const maxTraffic = Math.max(
    1,
    ...series.map((p) => p.berhasil + p.gagal_provider + p.gagal_jaringan + p.ditolak_gerbang),
  );
  const maxLatency = Math.max(
    1,
    ...series.flatMap((p) => [p.latensi_p50_ms ?? 0, p.latensi_p95_ms ?? 0]),
  );

  const barStep = series.length > 0 ? PLOT_W / series.length : PLOT_W;
  const barW = Math.max(2, barStep * 0.72);
  const barOffset = (barStep - barW) / 2;

  const p50Segs = buildSegments(series, (p) => p.latensi_p50_ms, barStep, maxLatency);
  const p95Segs = buildSegments(series, (p) => p.latensi_p95_ms, barStep, maxLatency);

  const shortTime = (iso: string): string => {
    const d = new Date(iso);
    return Number.isNaN(d.getTime()) ? '' : format.jam(iso);
  };

  const firstLabel = series[0] ? shortTime(series[0].bucket_at) : '';
  const midLabel =
    series.length >= 3 ? shortTime(series[Math.floor(series.length / 2)]!.bucket_at) : '';
  const lastLabel = series.length >= 2 ? shortTime(series[series.length - 1]!.bucket_at) : '';

  return (
    <div className="grid grid-cols-1 gap-4 expanded:grid-cols-2">
      <Card variant="container" className="flex flex-col gap-3 p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="typescale-title-medium text-brand-navy">
            {t('dashboard.charts.traffic_title')}
          </h3>
          <div className="typescale-label-small flex flex-wrap gap-3 text-on-surface-variant">
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-success" />
              {t('dashboard.charts.legend_ok')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-warning" />
              {t('dashboard.charts.legend_provider')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-error" />
              {t('dashboard.charts.legend_network')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-on-surface-variant" />
              {t('dashboard.charts.legend_gate')}
            </span>
          </div>
        </div>
        {series.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">{t('dashboard.no_data')}</p>
        ) : (
          <svg
            viewBox={`0 0 ${W} ${H}`}
            role="img"
            aria-label={t('dashboard.charts.traffic_title')}
            className="h-44 w-full"
          >
            <title>{t('dashboard.charts.traffic_title')}</title>
            <line
              x1={PAD_L}
              y1={PAD_T + PLOT_H}
              x2={W - PAD_R}
              y2={PAD_T + PLOT_H}
              className="stroke-outline-variant"
              strokeWidth={1}
            />
            <text
              x={PAD_L - 4}
              y={PAD_T + 10}
              textAnchor="end"
              className="fill-on-surface-variant text-[10px]"
            >
              {format.angka(maxTraffic)}
            </text>
            <text
              x={PAD_L - 4}
              y={PAD_T + PLOT_H}
              textAnchor="end"
              className="fill-on-surface-variant text-[10px]"
            >
              0
            </text>
            {series.map((p, i) => {
              const x = PAD_L + i * barStep + barOffset;
              let yCursor = PAD_T + PLOT_H;
              const segs: Array<[number, string]> = [
                [p.berhasil, 'fill-success'],
                [p.gagal_provider, 'fill-warning'],
                [p.gagal_jaringan, 'fill-error'],
                [p.ditolak_gerbang, 'fill-on-surface-variant'],
              ];
              return segs.map(([val, cls], si) => {
                if (val <= 0) return null;
                const barH = Math.max(1, (val / maxTraffic) * PLOT_H);
                yCursor -= barH;
                return (
                  <rect
                    key={`${p.bucket_at}-${si}`}
                    x={x}
                    y={yCursor}
                    width={barW}
                    height={barH}
                    className={cls}
                  />
                );
              });
            })}
            <text
              x={PAD_L}
              y={H - 6}
              textAnchor="start"
              className="fill-on-surface-variant text-[10px]"
            >
              {firstLabel}
            </text>
            {midLabel ? (
              <text
                x={PAD_L + PLOT_W / 2}
                y={H - 6}
                textAnchor="middle"
                className="fill-on-surface-variant text-[10px]"
              >
                {midLabel}
              </text>
            ) : null}
            {lastLabel ? (
              <text
                x={W - PAD_R}
                y={H - 6}
                textAnchor="end"
                className="fill-on-surface-variant text-[10px]"
              >
                {lastLabel}
              </text>
            ) : null}
          </svg>
        )}
      </Card>

      <Card variant="container" className="flex flex-col gap-3 p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="typescale-title-medium text-brand-navy">
            {t('dashboard.charts.latency_title')}
          </h3>
          <div className="typescale-label-small flex flex-wrap gap-3 text-on-surface-variant">
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-info" />
              {t('dashboard.charts.legend_p50')}
            </span>
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-2.5 rounded-extra-small bg-brand-navy" />
              {t('dashboard.charts.legend_p95')}
            </span>
          </div>
        </div>
        {series.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">{t('dashboard.no_data')}</p>
        ) : (
          <svg
            viewBox={`0 0 ${W} ${H}`}
            role="img"
            aria-label={t('dashboard.charts.latency_title')}
            className="h-44 w-full"
          >
            <title>{t('dashboard.charts.latency_title')}</title>
            <line
              x1={PAD_L}
              y1={PAD_T + PLOT_H}
              x2={W - PAD_R}
              y2={PAD_T + PLOT_H}
              className="stroke-outline-variant"
              strokeWidth={1}
            />
            <text
              x={PAD_L - 4}
              y={PAD_T + 10}
              textAnchor="end"
              className="fill-on-surface-variant text-[10px]"
            >
              {format.angka(maxLatency)}ms
            </text>
            <text
              x={PAD_L - 4}
              y={PAD_T + PLOT_H}
              textAnchor="end"
              className="fill-on-surface-variant text-[10px]"
            >
              0
            </text>
            {p50Segs.map((seg, idx) =>
              seg.length >= 2 ? (
                <polyline
                  key={`p50-${idx}`}
                  fill="none"
                  strokeWidth={2}
                  className="stroke-info"
                  points={seg.map((pt) => `${pt.x},${pt.y}`).join(' ')}
                />
              ) : (
                <circle
                  key={`p50-${idx}`}
                  cx={seg[0]!.x}
                  cy={seg[0]!.y}
                  r={3}
                  className="fill-info"
                />
              ),
            )}
            {p95Segs.map((seg, idx) =>
              seg.length >= 2 ? (
                <polyline
                  key={`p95-${idx}`}
                  fill="none"
                  strokeWidth={2}
                  className="stroke-brand-navy"
                  points={seg.map((pt) => `${pt.x},${pt.y}`).join(' ')}
                />
              ) : (
                <circle
                  key={`p95-${idx}`}
                  cx={seg[0]!.x}
                  cy={seg[0]!.y}
                  r={3}
                  className="fill-brand-navy"
                />
              ),
            )}
            <text
              x={PAD_L}
              y={H - 6}
              textAnchor="start"
              className="fill-on-surface-variant text-[10px]"
            >
              {firstLabel}
            </text>
            {midLabel ? (
              <text
                x={PAD_L + PLOT_W / 2}
                y={H - 6}
                textAnchor="middle"
                className="fill-on-surface-variant text-[10px]"
              >
                {midLabel}
              </text>
            ) : null}
            {lastLabel ? (
              <text
                x={W - PAD_R}
                y={H - 6}
                textAnchor="end"
                className="fill-on-surface-variant text-[10px]"
              >
                {lastLabel}
              </text>
            ) : null}
          </svg>
        )}
      </Card>
    </div>
  );
}
