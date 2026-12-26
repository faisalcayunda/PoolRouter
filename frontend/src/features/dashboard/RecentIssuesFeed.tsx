import type { ReactNode } from 'react';
import { Link } from 'react-aria-components';
import { useTranslation } from 'react-i18next';
import type { DashboardMasalahItem } from '../../api/client';
import { Card } from '../../components/m3/Card';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { useFormatter } from '../../i18n/useFormatter';
import { ScrollArea } from '../common/ScrollArea';

const TH = 'border-b border-outline-variant px-3 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-3 py-1.5 align-top';

function shortCode(code: string): string {
  return code.length > 12 ? `${code.slice(0, 4)}…${code.slice(-4)}` : code;
}

export function RecentIssuesFeed({
  items,
  canDrillDownLog,
}: {
  items: DashboardMasalahItem[];
  canDrillDownLog: boolean;
}): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();

  return (
    <Card variant="container" className="flex flex-col gap-3 p-5">
      <h2 className="typescale-title-large text-brand-navy">
        {t('dashboard.recent_issues.heading')}
      </h2>
      {items.length === 0 ? (
        <p className="typescale-body-medium text-on-surface-variant">
          {t('dashboard.recent_issues.empty')}
        </p>
      ) : (
        <ScrollArea label={t('dashboard.recent_issues.heading')}>
          <div className="table-card">
            <table className="w-full border-collapse text-left">
              <caption className="sr-only">{t('dashboard.recent_issues.heading')}</caption>
              <thead>
                <tr className="typescale-label-medium text-on-surface-variant">
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_time')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_type')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_client')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_pool')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_http')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_detail')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_latency')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('dashboard.recent_issues.col_tx')}
                  </th>
                </tr>
              </thead>
              <tbody>
                {items.map((item, idx) => (
                  <tr
                    key={`${item.queue_id}-${item.kode_transaksi ?? idx}`}
                    className="border-b border-outline-variant text-on-surface"
                  >
                    <td data-label={t('dashboard.recent_issues.col_time')} className={TD}>
                      {format.tanggalWaktu(item.waktu)}
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_type')} className={TD}>
                      <StatusLabel tone={item.jenis === 'upstream' ? 'warning' : 'error'}>
                        {item.jenis === 'upstream'
                          ? t('dashboard.recent_issues.type_upstream')
                          : t('dashboard.recent_issues.type_gate')}
                      </StatusLabel>
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_client')} className={TD}>
                      {item.client_nama}
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_pool')} className={TD}>
                      {item.upstream_pool_nama ?? '—'}
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_http')} className={TD}>
                      {item.http_status ?? '—'}
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_detail')} className={TD}>
                      <span className="font-code">{item.ringkasan_galat}</span>
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_latency')} className={TD}>
                      {item.duration_ms === null ? '—' : `${format.angka(item.duration_ms)} ms`}
                    </td>
                    <td data-label={t('dashboard.recent_issues.col_tx')} className={TD}>
                      {item.kode_transaksi ? (
                        canDrillDownLog ? (
                          <Link
                            href={`/log/${encodeURIComponent(item.kode_transaksi)}`}
                            aria-label={item.kode_transaksi}
                            className="m3-focus m3-link-target font-code text-primary underline"
                          >
                            <span title={item.kode_transaksi}>
                              {shortCode(item.kode_transaksi)}
                            </span>
                          </Link>
                        ) : (
                          <span className="font-code">{shortCode(item.kode_transaksi)}</span>
                        )
                      ) : (
                        '—'
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </ScrollArea>
      )}
    </Card>
  );
}
