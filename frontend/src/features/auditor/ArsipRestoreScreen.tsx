import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-aria-components';
import { parseDate } from '@internationalized/date';
import {
  ApiError,
  api,
  type ApiClient,
  type ArsipRestoreItem,
  type ArsipRestoreRequest,
  type StatusRestore,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { DateRangePicker } from '../../components/m3/DatePicker';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Select, SelectItem } from '../../components/m3/Select';
import { StatusLabel, type StatusLabelTone } from '../../components/m3/StatusLabel';
import { TextField } from '../../components/m3/TextField';
import { enumLabel } from '../../i18n/enums';
import { useFormatter } from '../../i18n/useFormatter';
import { useMfaSegar } from '../auth/useMfaSegar';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { todayRange, type DayRange } from '../common/dayRange';
import { Identifier } from '../common/Identifier';
import { EmptyState, errorMessage, LoadingState, PageHeader, QueryError } from '../common/page';
import { REASON_MAX, REASON_MIN } from '../common/ReasonDialog';
import { RequestError } from '../common/RequestError';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import {
  BATAS_BULAN_DENGAN_NIK,
  BATAS_HARI_TANPA_NIK,
  checkRentang,
  nikValid,
  STATUS_FILTER,
  type ArsipPrefill,
} from './arsipForm';
import { POLL_MS, useArsipDaftar } from './useArsipDaftar';
import { useProviderAuditor } from './useProviderAuditor';
import { batasDari, fieldDari, kodeDari } from '../../api/galat';

/** Key of the "all statuses" item of the filter (the API has no such value: it means no `status` parameter). */
const SEMUA_STATUS = 'semua';

const NIK_LENGTH = 16;
const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-middle';

const STATUS_TONE: Record<StatusRestore, StatusLabelTone> = {
  antre: 'neutral',
  berjalan: 'info',
  siap: 'success',
  gagal: 'error',
  kedaluwarsa: 'neutral',
};

/** What a 422 said about each field; cleared again as soon as the auditor edits that field. */
interface ServerFaults {
  nik?: true;
  alasan?: true;
  sampai?: { kode: string; batas?: number };
}

function mapServerFaults(error: unknown): ServerFaults | null {
  if (!(error instanceof ApiError) || error.status !== 422) return null;
  const faults: ServerFaults = {};
  for (const e of error.problem?.errors ?? []) {
    const field = fieldDari(e).replace(/^\/+/, '');
    if (field === 'nik') faults.nik = true;
    else if (field === 'alasan') faults.alasan = true;
    else if (field === 'sampai') {
      faults.sampai = {
        kode: kodeDari(e),
        ...(typeof batasDari(e) === 'number' ? { batas: batasDari(e) } : {}),
      };
    }
  }
  return faults.nik || faults.alasan || faults.sampai ? faults : null;
}

function withoutField(faults: ServerFaults, field: keyof ServerFaults): ServerFaults {
  const next = { ...faults };
  delete next[field];
  return next;
}

function initialRange(prefill: ArsipPrefill | undefined): DayRange {
  const dari = prefill?.dari ?? prefill?.sampai;
  const sampai = prefill?.sampai ?? prefill?.dari;
  if (dari && sampai) return { start: parseDate(dari), end: parseDate(sampai) };
  return todayRange();
}

function BarisRestore({ row }: { row: ArsipRestoreItem }): ReactNode {
  const { t, i18n } = useTranslation();
  const format = useFormatter();
  return (
    <tr className="border-b border-outline-variant text-on-surface">
      <td data-label={t('arsip.col.range')} className={TD}>
        {row.dari === row.sampai
          ? format.tanggal(row.dari)
          : `${format.tanggal(row.dari)} – ${format.tanggal(row.sampai)}`}
      </td>
      <td data-label={t('arsip.col.provider')} className={`hide-md ${TD}`}>
        <Identifier>{row.provider_id}</Identifier>
      </td>
      <td data-label={t('arsip.col.nik')} className={TD}>
        {row.nik_tersamar ? (
          <span className="font-code">{row.nik_tersamar}</span>
        ) : (
          t('arsip.col.nik_all')
        )}
      </td>
      <td data-label={t('arsip.col.status')} className={TD}>
        <div className="flex flex-col items-start gap-1">
          <StatusLabel tone={STATUS_TONE[row.status]}>
            {enumLabel(i18n, 'status_restore', row.status)}
          </StatusLabel>
          {row.error_terakhir ? (
            <span className="typescale-body-small text-on-surface-variant">
              {t('arsip.col.error_code')}: <span className="font-code">{row.error_terakhir}</span>
            </span>
          ) : null}
        </div>
      </td>
      <td data-label={t('arsip.col.requested')} className={`hide-md ${TD}`}>
        {format.tanggalWaktu(row.diminta_at)}
      </td>
      <td data-label={t('arsip.col.expires')} className={`hide-md ${TD}`}>
        {row.kedaluwarsa_at ? format.tanggalWaktu(row.kedaluwarsa_at) : t('arsip.col.empty')}
      </td>
      <td data-label={t('arsip.col.rows')} className={`hide-md ${TD}`}>
        {typeof row.jumlah_baris_pulih === 'number'
          ? format.angka(row.jumlah_baris_pulih)
          : t('arsip.col.empty')}
      </td>
    </tr>
  );
}

export interface ArsipRestoreScreenProps {
  client?: ApiClient;
  /** Dates and provider carried by the link from `/nik`; never a NIK. */
  prefill?: ArsipPrefill;
}

/**
 * Restore arsip log (auditor only, ADR-0006 section 8). The form asks for archived rows of one
 * provider to be copied into the auditor's own temporary store; the list below follows each request
 * until it is `siap`. The NIK is optional, lives only in this component's state, and is cleared the
 * moment the request leaves: it never reaches the URL, storage or a log line.
 */
export function ArsipRestoreScreen({
  client: clientProp = api,
  prefill,
}: ArsipRestoreScreenProps): ReactNode {
  const { t, i18n } = useTranslation();
  const role = useRole();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.arsip'));
  const allowed = role === null || role === 'auditor';

  const [provider, setProvider] = useState(prefill?.provider ?? '');
  const [saringStatus, setSaringStatus] = useState<StatusRestore | null>(prefill?.status ?? null);
  const [range, setRange] = useState<DayRange | null>(() => initialRange(prefill));
  const [nik, setNik] = useState('');
  const [alasan, setAlasan] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [server, setServer] = useState<ServerFaults>({});
  /** Whether the request that produced `server.sampai` carried a NIK: decides months or days in the copy. */
  const [serverDenganNik, setServerDenganNik] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);

  // Plain reads go through the client as it is: neither the list nor the provider choice is a step-up operation.
  const daftar = useArsipDaftar(clientProp, allowed, saringStatus);
  const providers = useProviderAuditor(clientProp, allowed);
  // The chosen provider must be one the list offers: an id carried by a link that is not in the list selects nothing.
  const providerPilihan = providers.daftar?.find((p) => p.provider_id === provider.trim()) ?? null;

  const denganNik = nik.trim() !== '';
  const providerError =
    attempted && providerPilihan === null ? t('arsip.form.provider_error') : null;
  const nikError =
    server.nik || (attempted && denganNik && !nikValid(nik)) ? t('arsip.form.nik_error') : null;
  const alasanLen = alasan.trim().length;
  const alasanError =
    server.alasan || (attempted && (alasanLen < REASON_MIN || alasanLen > REASON_MAX))
      ? t('arsip.form.alasan_error', { min: REASON_MIN, maks: REASON_MAX })
      : null;

  let rangeError: string | null = null;
  if (server.sampai) {
    const { kode, batas } = server.sampai;
    if (kode === 'rentang_terlalu_panjang') {
      if (typeof batas !== 'number') rangeError = t('arsip.form.range_long');
      else {
        rangeError = serverDenganNik
          ? t('arsip.form.range_long_nik', { batas })
          : t('arsip.form.range_long_all', { batas });
      }
    } else rangeError = t('common.date.order_error');
  } else if (attempted) {
    if (!range) rangeError = t('common.date.only_note');
    else {
      const fault = checkRentang(range.start, range.end, denganNik);
      if (fault === 'urutan') rangeError = t('common.date.order_error');
      else if (fault === 'terlalu_panjang') {
        rangeError = denganNik
          ? t('arsip.form.range_long_nik', { batas: BATAS_BULAN_DENGAN_NIK })
          : t('arsip.form.range_long_all', { batas: BATAS_HARI_TANPA_NIK });
      }
    }
  }

  function failureMessage(error: unknown): string {
    if (error instanceof ApiError) {
      if (error.status === 404) return t('arsip.error.provider_tidak_ditemukan');
      if (error.status === 409 && error.code === 'active_restore_limit_reached') {
        return t('arsip.error.batas_aktif');
      }
      if (error.status === 409 && error.code === 'hmac_key_unavailable') {
        return t('arsip.error.kunci_hmac');
      }
      if (error.status === 503) return t('arsip.error.layanan');
    }
    return errorMessage(t, i18n, error).message;
  }

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (saving) return;
    if (
      providerPilihan === null ||
      (denganNik && !nikValid(nik)) ||
      !range ||
      checkRentang(range.start, range.end, denganNik) !== null ||
      alasanLen < REASON_MIN ||
      alasanLen > REASON_MAX
    ) {
      return;
    }
    const body: ArsipRestoreRequest = {
      provider_id: providerPilihan.provider_id,
      dari: range.start.toString(),
      sampai: range.end.toString(),
      alasan: alasan.trim(),
      ...(denganNik ? { nik: nik.trim() } : {}),
    };
    const kirimDenganNik = denganNik;
    // The NIK is in the request body now; the field does not keep it, whatever the answer is.
    setNik('');
    setSaving(true);
    setFailure(null);
    setServer({});
    // Local checks passed: from here only what the server says is shown.
    setAttempted(false);
    try {
      await client.createArsipRestore(body);
      setAlasan('');
      setAttempted(false);
      snackbar.notify(t('arsip.snackbar.queued'));
      // The new request is `antre`: with a status filter on it would not show, so the list goes back to every status.
      setSaringStatus(null);
      daftar.muat();
    } catch (error) {
      const mapped = mapServerFaults(error);
      if (mapped) {
        setServer(mapped);
        setServerDenganNik(kirimDenganNik);
      } else setFailure(error);
    } finally {
      setSaving(false);
    }
  }

  if (!allowed) return <Forbidden />;

  const rows = daftar.rows ?? [];
  const polling = rows.some((r) => r.status === 'antre' || r.status === 'berjalan');

  return (
    <section className="flex flex-col gap-6">
      {dialogMfa}
      <PageHeader
        title={t('arsip.page.title')}
        subtitle={t('arsip.page.subtitle')}
        titleRef={titleRef}
      />

      <Card variant="container" className="p-4 large:p-6">
        <form noValidate className="flex flex-col gap-4" onSubmit={(e) => void submit(e)}>
          <h2 className="typescale-title-medium text-on-surface">{t('arsip.form.title')}</h2>
          {failure !== null ? <RequestError>{failureMessage(failure)}</RequestError> : null}
          <div className="grid gap-4 expanded:grid-cols-2">
            <div className="flex flex-col gap-1">
              <Select
                label={t('arsip.form.provider')}
                placeholder={t('arsip.form.provider_placeholder')}
                selectedKey={providerPilihan?.provider_id ?? null}
                onSelectionChange={(key) => setProvider(key === null ? '' : String(key))}
                isRequired
                isInvalid={providerError !== null}
                isDisabled={providers.daftar === null}
                className="[&>button]:w-full"
              >
                {(providers.daftar ?? []).map((p) => (
                  <SelectItem key={p.provider_id} id={p.provider_id} textValue={p.nama}>
                    {p.nama}
                  </SelectItem>
                ))}
              </Select>
              {providerError ? (
                <p role="alert" className="typescale-body-small text-error">
                  {providerError}
                </p>
              ) : (
                <p className="typescale-body-small text-on-surface-variant">
                  {t('arsip.form.provider_help')}
                </p>
              )}
              {providers.galat !== null ? (
                <QueryError error={providers.galat} onRetry={providers.muat} />
              ) : null}
            </div>
            <div className="flex flex-col gap-1">
              <DateRangePicker
                label={t('arsip.form.range')}
                calendarLabel={t('log.filter.range_picker')}
                separator="–"
                value={range}
                onChange={(next) => {
                  setRange(next);
                  setServer((prev) => withoutField(prev, 'sampai'));
                }}
                isInvalid={rangeError !== null}
              />
              {rangeError ? (
                <p role="alert" className="typescale-body-small text-error">
                  {rangeError}
                </p>
              ) : (
                <p className="typescale-body-small text-on-surface-variant">
                  {t('arsip.form.range_help', {
                    bulan: BATAS_BULAN_DENGAN_NIK,
                    hari: BATAS_HARI_TANPA_NIK,
                  })}
                </p>
              )}
            </div>
            <TextField
              label={t('arsip.form.nik')}
              description={t('arsip.form.nik_help')}
              value={nik}
              inputMode="numeric"
              autoComplete="off"
              isInvalid={nikError !== null}
              errorMessage={nikError}
              onChange={(value) => {
                // Same cleaning as the NIK search: a pasted "3175 0000 0000 0001" keeps all 16 digits.
                setNik(value.replace(/\D/g, '').slice(0, NIK_LENGTH));
                setServer((prev) => withoutField(prev, 'nik'));
              }}
            />
            <TextField
              label={t('arsip.form.alasan')}
              description={t('arsip.form.alasan_help')}
              value={alasan}
              onChange={(value) => {
                setAlasan(value);
                setServer((prev) => withoutField(prev, 'alasan'));
              }}
              autoComplete="off"
              isRequired
              isInvalid={alasanError !== null}
              errorMessage={alasanError}
            />
          </div>
          <div className="flex justify-end">
            <Button variant="filled" type="submit" isDisabled={saving}>
              {saving ? t('arsip.form.sending') : t('arsip.form.submit')}
            </Button>
          </div>
        </form>
      </Card>

      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-end justify-between gap-3">
          <h2 className="typescale-title-medium text-on-surface">{t('arsip.list.title')}</h2>
          <Select
            label={t('arsip.list.filter')}
            selectedKey={saringStatus ?? SEMUA_STATUS}
            onSelectionChange={(key) =>
              setSaringStatus(STATUS_FILTER.find((s) => s === key) ?? null)
            }
          >
            <SelectItem id={SEMUA_STATUS}>{t('arsip.list.filter_all')}</SelectItem>
            {STATUS_FILTER.map((s) => (
              <SelectItem key={s} id={s} textValue={enumLabel(i18n, 'status_restore', s)}>
                {enumLabel(i18n, 'status_restore', s)}
              </SelectItem>
            ))}
          </Select>
        </div>

        {daftar.galat !== null ? <QueryError error={daftar.galat} onRetry={daftar.muat} /> : null}
        {daftar.memuat && daftar.rows === null ? (
          <LoadingState label={t('common.state.loading')} />
        ) : null}

        {daftar.rows !== null && rows.length === 0 ? (
          <Card variant="container" className="p-6">
            <EmptyState
              title={t('arsip.list.empty_title')}
              body={saringStatus ? t('arsip.list.empty_filtered') : t('arsip.list.empty_body')}
              icon="search"
            />
          </Card>
        ) : null}

        {rows.length > 0 ? (
          <Card variant="container" className="overflow-hidden">
            <ScrollArea label={t('arsip.list.title')}>
              <div className="table-card">
                <table className="w-full border-collapse text-left">
                  <caption className="sr-only">{t('arsip.list.title')}</caption>
                  <thead>
                    <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                      <th scope="col" className={TH}>
                        {t('arsip.col.range')}
                      </th>
                      <th scope="col" className={`hide-md ${TH}`}>
                        {t('arsip.col.provider')}
                      </th>
                      <th scope="col" className={TH}>
                        {t('arsip.col.nik')}
                      </th>
                      <th scope="col" className={TH}>
                        {t('arsip.col.status')}
                      </th>
                      <th scope="col" className={`hide-md ${TH}`}>
                        {t('arsip.col.requested')}
                      </th>
                      <th scope="col" className={`hide-md ${TH}`}>
                        {t('arsip.col.expires')}
                      </th>
                      <th scope="col" className={`hide-md ${TH}`}>
                        {t('arsip.col.rows')}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((row) => (
                      <BarisRestore key={row.restore_id} row={row} />
                    ))}
                  </tbody>
                </table>
              </div>
            </ScrollArea>
          </Card>
        ) : null}

        {daftar.adaLagi ? (
          <Button
            variant="outlined"
            className="self-center"
            isDisabled={daftar.memuat}
            onPress={daftar.muatLagi}
          >
            {t('arsip.list.more')}
          </Button>
        ) : null}

        {polling && daftar.galat === null ? (
          <p className="typescale-body-small text-on-surface-variant">
            {t('arsip.list.polling', { detik: POLL_MS / 1000 })}
          </p>
        ) : null}

        <InlineAlert tone="info">
          {t('arsip.list.next_step')}{' '}
          <Link
            href="/nik"
            className="m3-focus rounded-small text-accent underline-offset-2 m3-link-target hover:underline"
          >
            {t('nav.drawer.nik_search')}
          </Link>
        </InlineAlert>
      </div>

      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}
