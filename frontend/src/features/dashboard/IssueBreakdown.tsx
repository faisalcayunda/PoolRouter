import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { DashboardRincianMasalah } from '../../api/client';
import { Card } from '../../components/m3/Card';
import { useFormatter } from '../../i18n/useFormatter';
import { ScrollArea } from '../common/ScrollArea';

const TH = 'border-b border-outline-variant px-3 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-3 py-1.5 align-top';

export function IssueBreakdown({ data }: { data: DashboardRincianMasalah }): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();

  return (
    <div className="grid grid-cols-1 gap-4 medium:grid-cols-2 large:grid-cols-3">
      <Card variant="container" className="flex flex-col gap-3 p-5">
        <h3 className="typescale-title-medium text-brand-navy">
          {t('dashboard.breakdown.per_client')}
        </h3>
        {data.per_client.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">
            {t('dashboard.breakdown.empty')}
          </p>
        ) : (
          <ScrollArea label={t('dashboard.breakdown.per_client')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('dashboard.breakdown.per_client')}</caption>
                <thead>
                  <tr className="typescale-label-medium text-on-surface-variant">
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_client')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_upstream')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_gate')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_rate')}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {data.per_client.map((c) => (
                    <tr
                      key={c.client_id}
                      className="border-b border-outline-variant text-on-surface"
                    >
                      <td data-label={t('dashboard.breakdown.col_client')} className={TD}>
                        {c.client_nama}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_upstream')} className={TD}>
                        {format.angka(c.gagal_upstream)}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_gate')} className={TD}>
                        {format.angka(c.ditolak_gerbang)}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_rate')} className={TD}>
                        {c.tingkat_galat_persen.toFixed(1)}%
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        )}
      </Card>

      <Card variant="container" className="flex flex-col gap-3 p-5">
        <h3 className="typescale-title-medium text-brand-navy">
          {t('dashboard.breakdown.per_http')}
        </h3>
        {data.per_status_http.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">
            {t('dashboard.breakdown.empty')}
          </p>
        ) : (
          <ScrollArea label={t('dashboard.breakdown.per_http')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('dashboard.breakdown.per_http')}</caption>
                <thead>
                  <tr className="typescale-label-medium text-on-surface-variant">
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_http')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_error_class')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_count')}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {data.per_status_http.map((row, idx) => (
                    <tr
                      key={`${row.provider_http_status ?? 'none'}-${row.error_class ?? 'none'}-${idx}`}
                      className="border-b border-outline-variant text-on-surface"
                    >
                      <td data-label={t('dashboard.breakdown.col_http')} className={TD}>
                        {row.provider_http_status ?? t('dashboard.pools.no_http')}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_error_class')} className={TD}>
                        {row.error_class ?? '—'}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_count')} className={TD}>
                        {format.angka(row.jumlah)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        )}
      </Card>

      <Card variant="container" className="flex flex-col gap-3 p-5">
        <h3 className="typescale-title-medium text-brand-navy">
          {t('dashboard.breakdown.per_reject')}
        </h3>
        {data.per_alasan_tolak.length === 0 ? (
          <p className="typescale-body-medium text-on-surface-variant">
            {t('dashboard.breakdown.empty')}
          </p>
        ) : (
          <ScrollArea label={t('dashboard.breakdown.per_reject')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('dashboard.breakdown.per_reject')}</caption>
                <thead>
                  <tr className="typescale-label-medium text-on-surface-variant">
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_reason')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_http')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('dashboard.breakdown.col_count')}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {data.per_alasan_tolak.map((row) => (
                    <tr
                      key={`${row.reject_reason}-${row.reject_http_status ?? 'none'}`}
                      className="border-b border-outline-variant text-on-surface"
                    >
                      <td data-label={t('dashboard.breakdown.col_reason')} className={TD}>
                        {row.reject_reason}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_http')} className={TD}>
                        {row.reject_http_status ?? '—'}
                      </td>
                      <td data-label={t('dashboard.breakdown.col_count')} className={TD}>
                        {format.angka(row.jumlah)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        )}
      </Card>
    </div>
  );
}
