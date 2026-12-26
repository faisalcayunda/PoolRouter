import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  api,
  ApiError,
  type AmbangAlert,
  type AmbangAlertNama,
  type ApiClient,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { TextField } from '../../components/m3/TextField';
import { useFormatter } from '../../i18n/useFormatter';
import type { MessageId } from '../../i18n/types';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { EmptyState, errorMessage, LoadingState, PageHeader, QueryError } from '../common/page';
import { REASON_MAX, REASON_MIN } from '../common/ReasonDialog';
import { RequestError } from '../common/RequestError';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import { alasanValid, checkNilai, type NilaiFault } from './thresholdForm';
import { batasDari, fieldDari, kodeDari } from '../../api/galat';

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-middle';

/** What a 422 said about each field; cleared again as soon as the admin edits that field. */
interface ServerFaults {
  nilai?: { kode: string; batas?: number };
  alasan?: boolean;
}

function mapServerFaults(error: unknown): ServerFaults | null {
  if (!(error instanceof ApiError) || error.status !== 422) return null;
  const faults: ServerFaults = {};
  for (const e of error.problem?.errors ?? []) {
    const field = fieldDari(e).replace(/^\/+/, '');
    if (field === 'nilai') {
      faults.nilai = {
        kode: kodeDari(e),
        ...(typeof batasDari(e) === 'number' ? { batas: batasDari(e) } : {}),
      };
    } else if (field === 'alasan') {
      faults.alasan = true;
    }
  }
  return faults.nilai || faults.alasan ? faults : null;
}

function withoutField(faults: ServerFaults, field: keyof ServerFaults): ServerFaults {
  const next: ServerFaults = {};
  if (field !== 'nilai' && faults.nilai) next.nilai = faults.nilai;
  if (field !== 'alasan' && faults.alasan) next.alasan = faults.alasan;
  return next;
}

function nilaiMessage(
  t: ReturnType<typeof useTranslation>['t'],
  fault: NilaiFault,
  lain: string,
  min: string,
  maks: string,
): string {
  switch (fault) {
    case 'empty':
      return t('alert.error.value_required');
    case 'format_int':
      return t('alert.error.format_int');
    case 'format_ratio':
      return t('alert.error.format_ratio');
    case 'range':
      return t('alert.error.range', { min, maks });
    case 'order_peringatan':
      return t('alert.error.order_warning', { lain });
    case 'order_kritis':
      return t('alert.error.order_critical', { lain });
  }
}

function EditDialog({
  client,
  row,
  rows,
  onClose,
  onSaved,
  onStale,
}: {
  client: ApiClient;
  row: AmbangAlert;
  rows: readonly AmbangAlert[];
  onClose: () => void;
  onSaved: (row: AmbangAlert) => void;
  /** The server judged the pair order against a value this screen does not have: reload the list. */
  onStale: () => void;
}) {
  const { t, i18n } = useTranslation();
  const format = useFormatter();
  const [raw, setRaw] = useState(() =>
    format.lng === 'id' ? String(row.nilai).replace('.', ',') : String(row.nilai),
  );
  const [alasan, setAlasan] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [server, setServer] = useState<ServerFaults>({});
  const [failure, setFailure] = useState<unknown>(null);

  const name = t(`alert.name.${row.nama}` as MessageId);
  const local = checkNilai(raw, row, rows);
  const pair = rows.find((r) =>
    row.nama === 'kuota_peringatan'
      ? r.nama === 'kuota_kritis'
      : row.nama === 'kuota_kritis'
        ? r.nama === 'kuota_peringatan'
        : false,
  );
  const lainLocal = pair ? format.angka(pair.nilai) : '';
  const min = format.angka(row.batas_min);
  const maks = format.angka(row.batas_maks);

  let nilaiError: string | null = null;
  if (server.nilai) {
    const { kode, batas } = server.nilai;
    if (kode === 'urutan') {
      const lain = typeof batas === 'number' ? format.angka(batas) : lainLocal;
      nilaiError = nilaiMessage(
        t,
        row.nama === 'kuota_peringatan' ? 'order_peringatan' : 'order_kritis',
        lain,
        min,
        maks,
      );
    } else if (kode === 'format') {
      nilaiError = nilaiMessage(
        t,
        row.satuan === 'rasio' ? 'format_ratio' : 'format_int',
        lainLocal,
        min,
        maks,
      );
    } else {
      nilaiError = nilaiMessage(t, 'range', lainLocal, min, maks);
    }
  } else if (attempted && local.fault) {
    nilaiError = nilaiMessage(t, local.fault, lainLocal, min, maks);
  }
  const alasanError =
    server.alasan || (attempted && !alasanValid(alasan))
      ? t('alert.error.reason', { min: REASON_MIN, maks: REASON_MAX })
      : null;

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (saving || local.fault !== null || local.nilai === null || !alasanValid(alasan)) return;
    setSaving(true);
    setFailure(null);
    setServer({});
    try {
      const saved = await client.updateAlertThreshold(row.nama, {
        nilai: local.nilai,
        alasan: alasan.trim(),
      });
      onSaved(saved);
    } catch (error) {
      const mapped = mapServerFaults(error);
      if (mapped) {
        setServer(mapped);
        // `urutan` means the other threshold of the pair moved since this list loaded.
        if (mapped.nilai?.kode === 'urutan') onStale();
      } else setFailure(error);
      setSaving(false);
    }
  }

  const unit = t(`alert.unit.${row.satuan}`);
  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('alert.edit.title', { nama: name })}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button isDisabled={saving} onPress={() => void submit()}>
            {saving ? t('provider.form.saving') : t('alert.edit.confirm')}
          </Button>
        </>
      }
    >
      <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-4 pt-2">
        {/* The real submit button lives in the dialog footer, outside this form; without a submit
            button in the form, Enter in a two-field form would submit nothing. */}
        <button type="submit" hidden tabIndex={-1} aria-hidden="true" />
        {failure !== null ? (
          <RequestError>{errorMessage(t, i18n, failure).message}</RequestError>
        ) : null}
        <p className="typescale-body-medium text-on-surface-variant">{t('alert.edit.effect')}</p>
        <TextField
          label={t('alert.edit.value', { satuan: unit })}
          description={t(
            row.satuan === 'rasio' ? 'alert.edit.value_help_ratio' : 'alert.edit.value_help_int',
            { min, maks },
          )}
          value={raw}
          onChange={(v) => {
            setRaw(v);
            setServer((prev) => withoutField(prev, 'nilai'));
          }}
          inputMode="decimal"
          autoComplete="off"
          isInvalid={nilaiError !== null}
          errorMessage={nilaiError}
          isRequired
        />
        <TextField
          label={t('alert.edit.reason')}
          description={t('alert.edit.reason_help', { min: REASON_MIN, maks: REASON_MAX })}
          value={alasan}
          onChange={(v) => {
            setAlasan(v);
            setServer((prev) => withoutField(prev, 'alasan'));
          }}
          autoComplete="off"
          isInvalid={alasanError !== null}
          errorMessage={alasanError}
          isRequired
        />
      </form>
    </Dialog>
  );
}

export interface AlertThresholdScreenProps {
  client?: ApiClient;
}

/**
 * Alert thresholds (ADR-0006 section 7 item 3). Platform admin and operator read the table;
 * only platform admin edits, through the MFA-guarded PUT. The page says plainly that editing only
 * changes what the alert rules read: this build has no notification channel.
 */
export function AlertThresholdScreen({ client = api }: AlertThresholdScreenProps): ReactNode {
  const { t } = useTranslation();
  const format = useFormatter();
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.alert'));
  const allowed = role === null || role === 'platform_admin' || role === 'operator';
  const canEdit = role === null || role === 'platform_admin';
  const [editing, setEditing] = useState<AmbangAlertNama | null>(null);

  const list = useQuery<AmbangAlert[]>(
    (signal) => client.listAlertThresholds({ signal }),
    'alert-ambang',
    {
      enabled: allowed,
    },
  );

  // Keep the last loaded rows while a reload runs so the table does not flash empty after a save;
  // an error drops them (no stale numbers beside an error).
  // `synced` is the last server list copied into `shown`, so a row patched from a save response is
  // not overwritten by the older list that is still the current query result.
  const [shown, setShown] = useState<AmbangAlert[] | null>(null);
  const [synced, setSynced] = useState<AmbangAlert[] | null>(null);
  if (list.status === 'success' && list.data !== synced) {
    setSynced(list.data);
    setShown(list.data);
  }
  if (list.status === 'error' && shown !== null) {
    setSynced(null);
    setShown(null);
  }

  if (!allowed) return <Forbidden />;

  const rows = shown ?? [];
  const editingRow = editing ? rows.find((r) => r.nama === editing) : undefined;

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={t('alert.page.title')}
        subtitle={t('alert.page.subtitle')}
        titleRef={titleRef}
      />

      <InlineAlert tone="info" heading={t('alert.notice.title')}>
        {t('alert.notice.body')}
      </InlineAlert>

      {list.status === 'loading' && shown === null ? (
        <LoadingState label={t('common.state.loading')} />
      ) : null}
      {list.status === 'error' ? <QueryError error={list.error} onRetry={list.reload} /> : null}

      {shown !== null && rows.length === 0 ? (
        <Card variant="container" className="p-6">
          <EmptyState title={t('alert.empty.title')} body={t('alert.empty.body')} icon="warning" />
        </Card>
      ) : null}

      {rows.length > 0 ? (
        <Card variant="container" className="overflow-hidden">
          <ScrollArea label={t('alert.page.title')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('alert.page.title')}</caption>
                <thead>
                  <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                    <th scope="col" className={TH}>
                      {t('alert.col.name')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('alert.col.value')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('alert.col.unit')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('alert.col.min')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('alert.col.max')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('alert.col.changed')}
                    </th>
                    {canEdit ? (
                      <th scope="col" className={TH}>
                        {t('alert.col.actions')}
                      </th>
                    ) : null}
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => {
                    const label = t(`alert.name.${row.nama}` as MessageId);
                    return (
                      <tr
                        key={row.nama}
                        className="border-b border-outline-variant text-on-surface"
                      >
                        <td data-label={t('alert.col.name')} className={TD}>
                          {label}
                        </td>
                        <td data-label={t('alert.col.value')} className={TD}>
                          {format.angka(row.nilai)}
                        </td>
                        <td data-label={t('alert.col.unit')} className={TD}>
                          {t(`alert.unit.${row.satuan}`)}
                        </td>
                        <td data-label={t('alert.col.min')} className={TD}>
                          {format.angka(row.batas_min)}
                        </td>
                        <td data-label={t('alert.col.max')} className={TD}>
                          {format.angka(row.batas_maks)}
                        </td>
                        <td data-label={t('alert.col.changed')} className={TD}>
                          {format.tanggalWaktu(row.diubah_at)}
                        </td>
                        {canEdit ? (
                          <td data-label={t('alert.col.actions')} className={TD}>
                            <Button
                              variant="text"
                              aria-label={t('alert.row.edit_aria', { nama: label })}
                              isDisabled={list.status !== 'success'}
                              onPress={() => setEditing(row.nama)}
                            >
                              {t('common.action.edit')}
                            </Button>
                          </td>
                        ) : null}
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        </Card>
      ) : null}

      {editingRow && canEdit ? (
        <EditDialog
          client={client}
          row={editingRow}
          rows={rows}
          onClose={() => setEditing(null)}
          onStale={list.reload}
          onSaved={(saved) => {
            setEditing(null);
            // Show the saved value at once; the reload below replaces it with the server list.
            setShown((prev) => prev && prev.map((r) => (r.nama === saved.nama ? saved : r)));
            snackbar.notify(
              t('alert.snackbar.saved', { nama: t(`alert.name.${saved.nama}` as MessageId) }),
            );
            list.reload();
          }}
        />
      ) : null}
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}
