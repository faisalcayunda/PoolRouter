import { useMemo, useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-aria-components';
import {
  api,
  ApiError,
  type ApiClient,
  type LogBaris,
  type LogCariRequest,
  type LogPage,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { Chip } from '../../components/m3/Chip';
import { DateRangePicker } from '../../components/m3/DatePicker';
import { IconButton } from '../../components/m3/IconButton';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Pagination } from '../../components/m3/Pagination';
import { Select, SelectItem } from '../../components/m3/Select';
import { Skeleton } from '../../components/m3/Skeleton';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { TextField } from '../../components/m3/TextField';
import { Icon, icons } from '../../icons';
import { useFormatter } from '../../i18n/useFormatter';
import { FilterBar } from '../common/layout';
import { EmptyState, errorMessage, PageHeader, QueryError } from '../common/page';
import { useQuery } from '../common/useQuery';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { MaskedNik } from '../common/MaskedNik';
import { ScrollArea } from '../common/ScrollArea';
import { useRole } from '../common/RoleContext';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { dayRangeBounds, todayRange, type DayRange } from '../common/dayRange';
import { accessLabel, accessTone } from './accessTone';
import { PayloadDialog } from './PayloadDialog';

/**
 * `queue_id` dan `kode_transaksi` sama-sama UUID, dan server menggabungkan filter dengan AND. Isian
 * berbentuk UUID karena itu dicari dua kali (sebagai kode transaksi dan sebagai queue_id) lalu
 * hasilnya digabung; mengirim kedua field dalam satu permintaan tidak akan menemukan apa pun.
 */
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function isHttpStatusInputValid(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return true;
  if (!/^\d{3}$/.test(trimmed)) return false;
  const num = Number(trimmed);
  return num >= 100 && num <= 599;
}

function mergeClients(prev: ClientOption[], rows: LogBaris[]): ClientOption[] {
  const additions = rows.filter((r) => !prev.some((c) => c.id === r.client_id));
  if (additions.length === 0) return prev;
  const next = [...prev];
  for (const row of additions) {
    if (!next.some((c) => c.id === row.client_id)) {
      next.push({ id: row.client_id, nama: row.client_nama });
    }
  }
  return next;
}

function mergePools(prev: ClientOption[], rows: LogBaris[]): ClientOption[] {
  const additions = rows.filter(
    (r) =>
      r.upstream_pool_id && r.upstream_pool_nama && !prev.some((p) => p.id === r.upstream_pool_id),
  );
  if (additions.length === 0) return prev;
  const next = [...prev];
  for (const row of additions) {
    if (
      row.upstream_pool_id &&
      row.upstream_pool_nama &&
      !next.some((p) => p.id === row.upstream_pool_id)
    ) {
      next.push({ id: row.upstream_pool_id, nama: row.upstream_pool_nama });
    }
  }
  return next;
}

/** Menjalankan pencarian; isian UUID juga dicari sebagai queue_id dan hasilnya digabung per kode. */
async function cariGabungan(
  client: ApiClient,
  req: LogCariRequest,
  signal: AbortSignal,
): Promise<LogPage> {
  const q = req.kode_transaksi;
  if (!q || !UUID.test(q)) return client.cariLog(req, { signal });
  const tanpaKode: LogCariRequest = { ...req };
  delete tanpaKode.kode_transaksi;
  const [byCode, byQueue] = await Promise.all([
    client.cariLog(req, { signal }),
    client.cariLog({ ...tanpaKode, queue_id: q }, { signal }),
  ]);
  const seen = new Set<string>();
  const baris = [...byCode.baris, ...byQueue.baris]
    .filter((r) => !seen.has(r.kode_transaksi) && seen.add(r.kode_transaksi))
    .sort((a, b) => b.requested_at.localeCompare(a.requested_at));
  return {
    ...byCode,
    baris,
    kursor: null,
    di_luar_retensi_online: byCode.di_luar_retensi_online || byQueue.di_luar_retensi_online,
  };
}

const ERROR_CLASSES = [
  'timeout',
  'koneksi',
  'tls',
  'respons_tidak_valid',
  'auth_ditolak',
  'kuota_provider_habis',
  'rate_limit_provider',
  'provider_sementara',
  'lainnya',
] as const;

function buildRequest(
  term: string,
  clientId: string | null,
  poolId: string | null,
  errorClass: string | null,
  httpStatusText: string,
  range: DayRange,
): LogCariRequest {
  const body: LogCariRequest = dayRangeBounds(range);
  const q = term.trim();
  if (q) body.kode_transaksi = q;
  if (clientId) body.client_id = clientId;
  if (poolId) body.upstream_pool_id = poolId;
  if (errorClass) body.error_class = errorClass;
  const httpTrim = httpStatusText.trim();
  if (/^\d{3}$/.test(httpTrim)) {
    const num = Number(httpTrim);
    if (num >= 100 && num <= 599) body.provider_http_status = num;
  }
  return body;
}

/** Kode panjang tampil ringkas seperti di frame ("018f…c4e1"); kode lengkap ada di tautan Detail. */
function shortCode(code: string): string {
  return code.length > 12 ? `${code.slice(0, 4)}…${code.slice(-4)}` : code;
}

/** A client offered by the filter. */
interface ClientOption {
  id: string;
  nama: string;
}

/** Baris per halaman; frame Penpot tidak punya pilihan ukuran halaman ("1–25 dari ..."). */
const PAGE_SIZE = 25;

export interface LogPageScreenProps {
  client?: ApiClient;
  /** `auditor` unlocks the payload column (section 18.3); every other role never sees it. */
  canOpenPayload?: boolean;
  onOpenPayload?: (row: LogBaris) => void;
  /** Read once from a link (`?kode=`) so a code can be deep-linked without a NIK in the URL. */
  initialCode?: string;
}

/**
 * S11 — Log transaksi (operator, auditor), disusun mengikuti frame Penpot "F0 / S11-log-transaksi".
 * Filters go in the POST body so they never reach the access log (section 18.3); the table shows
 * the NIK masked by the server and the operator never gets a payload affordance.
 *
 * Responsive rules (section 4): below 600 px every row becomes a card, in the medium class
 * (600–839 px) the low-priority column (Client) is hidden so the masked NIK and the time still
 * fit, and above 840 px the full table shows. The markup stays a semantic table at every width.
 */
export function LogPageScreen({
  client = api,
  canOpenPayload,
  onOpenPayload,
  initialCode = '',
}: LogPageScreenProps): ReactNode {
  const { t, i18n } = useTranslation();
  const format = useFormatter();
  const role = useRole();
  // Section 18.3: only an auditor gets the payload column. An explicit prop still wins so the
  // preview harness and tests can pin the state before the session hook lands.
  const payloadAllowed = canOpenPayload ?? role === 'auditor';
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  useDocumentTitle(t('title.page.log'));
  const snackbar = useSnackbar();

  const [term, setTerm] = useState(initialCode);
  const [clientId, setClientId] = useState<string | null>(null);
  const [poolId, setPoolId] = useState<string | null>(null);
  const [errorClass, setErrorClass] = useState<string | null>(null);
  const [httpStatusText, setHttpStatusText] = useState('');
  const [range, setRange] = useState<DayRange>(todayRange);
  const [payloadFor, setPayloadFor] = useState<LogBaris | null>(null);
  const [page, setPage] = useState(1);
  const [exporting, setExporting] = useState(false);
  const [exportError, setExportError] = useState<string | null>(null);

  const [applied, setApplied] = useState<LogCariRequest>(() =>
    buildRequest(initialCode, null, null, null, '', todayRange()),
  );
  /** Bumped whenever the operator asks for the same filters again, so Enter re-reads the window. */
  const [run, setRun] = useState(0);
  const [known, setKnown] = useState<ClientOption[]>([]);
  const [knownPools, setKnownPools] = useState<ClientOption[]>([]);

  const filters = useQuery<LogPage>(
    async (signal) => {
      const res = await cariGabungan(client, applied, signal);
      setKnown((prev) => mergeClients(prev, res.baris));
      setKnownPools((prev) => mergePools(prev, res.baris));
      return res;
    },
    `${JSON.stringify(applied)}#${run}`,
  );

  const rows = useMemo(() => filters.data?.baris ?? [], [filters.data]);
  const selectedClient = known.find((c) => c.id === clientId) ?? null;

  const [rangeError, setRangeError] = useState<string | null>(null);
  const [httpStatusError, setHttpStatusError] = useState<string | null>(null);

  function submit(event: FormEvent) {
    event.preventDefault();
    if (!isHttpStatusInputValid(httpStatusText)) {
      setHttpStatusError(t('log.filter.http_status_invalid'));
      return;
    }
    setHttpStatusError(null);
    setPage(1);
    setApplied(buildRequest(term, clientId, poolId, errorClass, httpStatusText, range));
    setRun((n) => n + 1);
  }

  function changeClient(next: string | null) {
    setClientId(next);
    setPage(1);
    setApplied(buildRequest(term, next, poolId, errorClass, httpStatusText, range));
  }

  function changePool(next: string | null) {
    setPoolId(next);
    setPage(1);
    setApplied(buildRequest(term, clientId, next, errorClass, httpStatusText, range));
  }

  function changeErrorClass(next: string | null) {
    setErrorClass(next);
    setPage(1);
    setApplied(buildRequest(term, clientId, poolId, next, httpStatusText, range));
  }

  function changeRange(next: DayRange | null) {
    if (!next) return;
    // A picked end before the start never reaches the request; the field says why.
    if (next.end.compare(next.start) < 0) {
      setRangeError(t('common.date.order_error'));
      return;
    }
    setRangeError(null);
    setRange(next);
    setPage(1);
    setApplied(buildRequest(term, clientId, poolId, errorClass, httpStatusText, next));
  }

  function clearFilters() {
    setTerm('');
    setClientId(null);
    setPoolId(null);
    setErrorClass(null);
    setHttpStatusText('');
    setHttpStatusError(null);
    setRangeError(null);
    setExportError(null);
    setPage(1);
    setApplied(buildRequest('', null, null, null, '', range));
    setRun((n) => n + 1);
  }

  async function handleExportCsv() {
    if (!isHttpStatusInputValid(httpStatusText)) {
      setHttpStatusError(t('log.filter.http_status_invalid'));
      return;
    }
    setHttpStatusError(null);
    setExporting(true);
    setExportError(null);
    try {
      const req: LogCariRequest = buildRequest(
        term,
        clientId,
        poolId,
        errorClass,
        httpStatusText,
        range,
      );
      const { blob, filename } = await client.eksporLogOperasional(req);
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = filename || 'transaction-log.csv';
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
      snackbar.notify(t('log.export.success'));
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.problem?.code === 'export_too_large') {
          setExportError(t('log.export.error.too_large'));
        } else if (err.problem?.code === 'nik_search_forbidden') {
          setExportError(t('log.export.error.nik_forbidden'));
        } else {
          setExportError(errorMessage(t, i18n, err).message);
        }
      } else {
        setExportError(t('log.export.error.generic'));
      }
    } finally {
      setExporting(false);
    }
  }

  const pageStart = (page - 1) * PAGE_SIZE;
  const visible = rows.slice(pageStart, pageStart + PAGE_SIZE);
  const pageCount = Math.max(1, Math.ceil(rows.length / PAGE_SIZE));
  const rangeLabel =
    rows.length === 0
      ? t('common.pagination.page_range', { dari: 0, sampai: 0, total: 0 })
      : t('common.pagination.page_range', {
          dari: pageStart + 1,
          sampai: Math.min(pageStart + PAGE_SIZE, rows.length),
          total: rows.length,
        });

  const hasFilters =
    term !== '' ||
    clientId !== null ||
    poolId !== null ||
    errorClass !== null ||
    httpStatusText.trim() !== '';
  const thClass =
    'typescale-label-large border-b border-outline-variant bg-surface-container-low px-4 py-1.5 text-left text-brand-navy';
  const tdClass = 'typescale-body-medium px-4 py-1.5 align-middle';

  return (
    <section className="flex w-full flex-col gap-6">
      {/* Judul tanpa bingkai fokus: frame Penpot tidak menggambarnya. Fokus programatik tetap
          dipindah ke sini saat layar dibuka supaya pembaca layar mulai dari judul. */}
      <PageHeader
        title={t('log.page.title')}
        titleRef={titleRef}
        subtitle={t('log.page.subtitle')}
        actions={
          <Button variant="outlined" onPress={handleExportCsv} isDisabled={exporting}>
            <Icon icon={icons.download} aria-hidden="true" />
            {exporting ? t('log.export.loading') : t('log.export.button')}
          </Button>
        }
      />

      {exportError ? (
        <InlineAlert tone="error" live="polite" heading={t('log.export.error.heading')}>
          {exportError}
        </InlineAlert>
      ) : null}

      <Card variant="container" className="flex flex-col overflow-hidden">
        <form className="p-4 large:p-6" onSubmit={submit}>
          <FilterBar className="expanded:items-start">
            {/* Frame Penpot tidak punya tombol "Cari": Enter di kolom cari mengirim form. Tombol
              tersembunyi ini menjadikan pengiriman dengan Enter pasti, apa pun isi form-nya. */}
            <button type="submit" hidden />
            <TextField
              label={t('common.action.search')}
              placeholder={t('log.filter.search_placeholder')}
              value={term}
              onChange={setTerm}
              className="expanded:w-80"
            />
            <Select
              label={t('log.filter.client')}
              selectedKey={clientId ?? 'semua'}
              onSelectionChange={(key) => {
                if (key === null) return;
                changeClient(String(key) === 'semua' ? null : String(key));
              }}
              className="expanded:w-60 [&>button]:w-full"
            >
              {/* A select whose empty state has no option of its own shows the framework's English
                "Select an item"; the catalog names the "all" option. */}
              <SelectItem id="semua">{t('log.filter.client_all')}</SelectItem>
              {known.map((c) => (
                <SelectItem key={c.id} id={c.id}>
                  {c.nama}
                </SelectItem>
              ))}
            </Select>
            <div className="flex flex-col gap-1 expanded:w-[280px]">
              <DateRangePicker
                label={t('log.filter.range')}
                calendarLabel={t('log.filter.range_picker')}
                separator="–"
                value={range}
                onChange={changeRange}
                isInvalid={rangeError !== null}
              />
              {rangeError ? (
                <p role="alert" className="typescale-body-small text-error">
                  {rangeError}
                </p>
              ) : null}
            </div>
            <Select
              label={t('log.filter.pool')}
              selectedKey={poolId ?? 'semua'}
              onSelectionChange={(key) => {
                if (key === null) return;
                changePool(String(key) === 'semua' ? null : String(key));
              }}
              className="expanded:w-52 [&>button]:w-full"
            >
              <SelectItem id="semua">{t('log.filter.pool_all')}</SelectItem>
              {knownPools.map((p) => (
                <SelectItem key={p.id} id={p.id}>
                  {p.nama}
                </SelectItem>
              ))}
            </Select>
            <Select
              label={t('log.filter.error_class')}
              selectedKey={errorClass ?? 'semua'}
              onSelectionChange={(key) => {
                if (key === null) return;
                changeErrorClass(String(key) === 'semua' ? null : String(key));
              }}
              className="expanded:w-52 [&>button]:w-full"
            >
              <SelectItem id="semua">{t('log.filter.error_class_all')}</SelectItem>
              {ERROR_CLASSES.map((ec) => (
                <SelectItem key={ec} id={ec}>
                  {ec}
                </SelectItem>
              ))}
            </Select>
            <TextField
              label={t('log.filter.http_status')}
              placeholder="502"
              value={httpStatusText}
              onChange={(v) => {
                setHttpStatusText(v);
                if (httpStatusError && isHttpStatusInputValid(v)) setHttpStatusError(null);
              }}
              isInvalid={Boolean(httpStatusError)}
              errorMessage={httpStatusError ?? undefined}
              className="expanded:w-28"
            />
            <Button
              variant="outlined"
              onPress={clearFilters}
              className="shrink-0 self-start whitespace-nowrap expanded:mt-6"
            >
              {t('common.action.clear_filters')}
            </Button>
          </FilterBar>
        </form>

        {selectedClient ? (
          <div className="flex flex-wrap items-center gap-2 px-4 pb-4 large:px-6">
            <Chip
              variant="input"
              onRemove={() => changeClient(null)}
              removeLabel={t('common.action.clear_filters')}
            >
              {t('log.chip.client', { nama: selectedClient.nama })}
            </Chip>
          </div>
        ) : null}

        <div className="border-t border-surface-container-highest">
          {filters.status === 'loading' ? (
            <div className="flex flex-col gap-2 p-5">
              <p className="sr-only">{t('common.state.loading')}</p>
              {[0, 1, 2, 3, 4].map((i) => (
                <Skeleton key={i} className="h-10 w-full rounded-extra-small" />
              ))}
            </div>
          ) : null}

          {filters.status === 'error' ? (
            <div className="p-5">
              <QueryError error={filters.error} onRetry={filters.reload} />
            </div>
          ) : null}

          {filters.status === 'success' && rows.length === 0 ? (
            <>
              <EmptyState title={t('common.empty.logs.title')} body={t('common.empty.logs.body')} />
              {hasFilters ? (
                <div className="px-5 pb-5">
                  <Button variant="text" onPress={clearFilters}>
                    {t('common.action.clear_filters')}
                  </Button>
                </div>
              ) : null}
            </>
          ) : null}

          {rows.length > 0 ? (
            <>
              <ScrollArea label={t('log.page.title')}>
                <div className="table-card">
                  <table className="w-full border-collapse text-left">
                    <caption className="sr-only">{t('log.page.title')}</caption>
                    <thead>
                      <tr className="bg-surface text-on-surface-variant">
                        <th scope="col" className={thClass}>
                          {t('log.col.time')}
                        </th>
                        <th scope="col" className={thClass}>
                          {t('log.col.code')}
                        </th>
                        <th scope="col" className={`hide-md ${thClass}`}>
                          {t('log.col.client')}
                        </th>
                        <th scope="col" className={thClass}>
                          {t('log.col.nik')}
                        </th>
                        <th scope="col" className={thClass}>
                          {t('log.col.access')}
                        </th>
                        <th scope="col" className={`hide-md ${thClass}`}>
                          {t('log.col.pool')}
                        </th>
                        <th scope="col" className={`hide-md ${thClass}`}>
                          {t('log.col.http')}
                        </th>
                        <th scope="col" className={`hide-md ${thClass}`}>
                          {t('log.col.error_class')}
                        </th>
                        <th scope="col" className={`hide-md ${thClass}`}>
                          {t('log.col.latency')}
                        </th>
                        <th scope="col" className={thClass}>
                          <span className="sr-only">{t('log.action.detail')}</span>
                        </th>
                        {payloadAllowed ? (
                          <th scope="col" className={thClass}>
                            {t('log.payload.open')}
                          </th>
                        ) : null}
                      </tr>
                    </thead>
                    <tbody>
                      {visible.map((row) => {
                        const payloadRowId = `payload-${row.kode_transaksi}`;
                        return (
                          <tr
                            key={row.kode_transaksi}
                            className="min-h-14 border-b border-surface-container text-on-surface"
                          >
                            <td
                              data-label={t('log.col.time')}
                              className={`${tdClass} text-on-surface-variant`}
                            >
                              {format.tanggal(row.requested_at)}, {format.jam(row.requested_at)}
                            </td>
                            <td data-label={t('log.col.code')} className={tdClass}>
                              <span title={row.kode_transaksi}>
                                {shortCode(row.kode_transaksi)}
                              </span>
                            </td>
                            <td data-label={t('log.col.client')} className={`hide-md ${tdClass}`}>
                              {row.client_nama}
                            </td>
                            <td data-label={t('log.col.nik')} className={tdClass}>
                              <MaskedNik value={row.nik} />
                            </td>
                            <td data-label={t('log.col.access')} className={tdClass}>
                              <StatusLabel tone={accessTone(row.status_akses)}>
                                {accessLabel(i18n, row.status_akses)}
                              </StatusLabel>
                            </td>
                            <td data-label={t('log.col.pool')} className={`hide-md ${tdClass}`}>
                              {row.upstream_pool_nama ?? '—'}
                            </td>
                            <td data-label={t('log.col.http')} className={`hide-md ${tdClass}`}>
                              {row.provider_http_status ?? '—'}
                            </td>
                            <td
                              data-label={t('log.col.error_class')}
                              className={`hide-md ${tdClass}`}
                            >
                              <span className="font-code">{row.error_class ?? '—'}</span>
                            </td>
                            <td data-label={t('log.col.latency')} className={`hide-md ${tdClass}`}>
                              {row.duration_ms == null
                                ? '—'
                                : `${format.angka(row.duration_ms)} ms`}
                            </td>
                            {/* Tombol teks "Detail" di frame; namanya memuat kode lengkap. */}
                            <td className={`${tdClass} expanded:text-right`}>
                              <Link
                                href={`/log/${encodeURIComponent(row.kode_transaksi)}`}
                                aria-label={t('log.row.aria', { kode: row.kode_transaksi })}
                                className="m3-state m3-focus typescale-label-large inline-flex h-10 items-center justify-center rounded-small px-3 text-accent before:opacity-0! hover:text-accent-hover m3-hit"
                              >
                                {t('log.action.detail')}
                              </Link>
                            </td>
                            {/* The action cell carries no data-label: its single button names itself. */}
                            {payloadAllowed ? (
                              <td className={tdClass}>
                                <IconButton
                                  aria-label={`${t('log.payload.open')} — ${row.kode_transaksi}`}
                                  aria-describedby={payloadRowId}
                                  onPress={() =>
                                    onOpenPayload ? onOpenPayload(row) : setPayloadFor(row)
                                  }
                                >
                                  <Icon icon={icons.visibility} />
                                </IconButton>
                                <span id={payloadRowId} className="sr-only">
                                  {row.kode_transaksi}
                                </span>
                              </td>
                            ) : null}
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              </ScrollArea>

              <Pagination
                variant="text"
                className="border-t border-surface-container-highest p-5"
                page={page}
                pageCount={pageCount}
                onPageChange={setPage}
                prevLabel={t('log.page.prev')}
                nextLabel={t('log.page.next')}
                label={t('common.pagination.page_number', { ke: page, total: pageCount })}
                rangeText={rangeLabel}
              />
            </>
          ) : null}
        </div>
      </Card>

      {/* Section 7: an operator is told where a full-NIK search lives instead of hunting for it. */}
      {payloadAllowed ? null : (
        <p className="typescale-body-medium text-on-surface-variant">{t('log.page.nik_hint')}</p>
      )}

      {/* Section 18.3: the opening is confirmed in a snackbar and recorded in the access audit. */}
      <PayloadDialog
        isOpen={payloadFor !== null}
        kodeTransaksi={payloadFor?.kode_transaksi ?? ''}
        // Section 18.3: every opening needs its own reason — nothing carries over from S11.
        initialReason=""
        client={client}
        onOpened={() => snackbar.notify(t('log.payload.snackbar.opened'))}
        onClose={() => setPayloadFor(null)}
      />
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}
