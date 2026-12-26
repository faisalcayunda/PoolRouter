import { useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Trans, useTranslation } from 'react-i18next';
import type { HasilK20, PratinjauK20 } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { TextField } from '../../components/m3/TextField';
import { useFormatter } from '../../i18n/useFormatter';
import { errorMessage, QueryError } from '../common/page';
import { RequestError } from '../common/RequestError';
import { useQuery } from '../common/useQuery';

/** Batas `AlasanK20.alasan` di kontrak (minLength 10, maxLength 500). */
export const ALASAN_K20_MIN = 10;
export const ALASAN_K20_MAKS = 500;

/**
 * Jenis entitas yang fakta dialognya berbeda dari K-20 umum. Tanpa `kind` dialog memakai kalimat K-20
 * yang berlaku untuk downstream pool (request menunggu dibatalkan). `upstream`: ADR-0001 3a.10 (EN-04),
 * request yang belum diteruskan TIDAK dibatalkan. `provider`: katalog `risk.provider.*`.
 */
export type JenisDialogK20 = 'upstream' | 'provider';

export interface NonaktifkanDialogProps {
  kind?: JenisDialogK20;
  /** Judul dialog (kalimat katalog milik pemanggil, mis. "Nonaktifkan upstream pool?"). */
  title: string;
  /** Tujuan request (nama provider) yang disebut di kalimat dampak; tidak dipakai oleh `kind`. */
  tujuan?: string;
  /** GET `pratinjau-nonaktif`; dibaca sekali begitu dialog dibuka. */
  loadPreview: (signal: AbortSignal) => Promise<PratinjauK20>;
  /** POST `nonaktifkan` dengan alasan yang sudah dipangkas. */
  onConfirm: (alasan: string) => Promise<HasilK20>;
  onClose: () => void;
  /** Dipanggil setelah server menjawab sukses; pemanggil menutup dialog dan memuat ulang daftar. */
  onDone: (hasil: HasilK20) => void;
}

/**
 * S14 dialog nonaktifkan K-20 (section 3a): pratinjau dampak dulu, baru alasan dan konfirmasi.
 * Dialog tidak tahu jenis objeknya; upstream pool, downstream pool, dan (nanti) provider atau
 * endpoint memakai bentuk yang sama. Konfirmasi baru aktif sesudah pratinjau terbaca, supaya
 * admin selalu melihat dampak sebelum menekan tombol. Alasan tidak diingat antar pembukaan.
 */
export function NonaktifkanDialog({
  kind,
  title,
  tujuan = '',
  loadPreview,
  onConfirm,
  onClose,
  onDone,
}: NonaktifkanDialogProps): ReactNode {
  const { t, i18n } = useTranslation();
  const fmt = useFormatter();
  const preview = useQuery<PratinjauK20>(loadPreview, 'k20-preview');
  const [alasan, setAlasan] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const pressing = useRef(false);

  const trimmed = alasan.trim();
  const invalid = trimmed.length < ALASAN_K20_MIN || trimmed.length > ALASAN_K20_MAKS;
  const ready = preview.status === 'success';

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (!ready || invalid || saving || pressing.current) return;
    pressing.current = true;
    setSaving(true);
    setFailure(null);
    try {
      onDone(await onConfirm(trimmed));
    } catch (error) {
      setFailure(error);
      setSaving(false);
      pressing.current = false;
    }
  }

  const data = preview.status === 'success' ? preview.data : null;
  const terakhir = data?.upstream_aktif_terakhir_untuk ?? [];

  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={title}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      controls={
        <form noValidate onSubmit={(e) => void submit(e)}>
          <TextField
            label={t('k20.reason.label')}
            description={t('k20.reason.help', { min: ALASAN_K20_MIN, maks: ALASAN_K20_MAKS })}
            value={alasan}
            onChange={setAlasan}
            autoComplete="off"
            isInvalid={attempted && invalid}
            errorMessage={
              attempted && invalid
                ? t('k20.reason.error', { min: ALASAN_K20_MIN, maks: ALASAN_K20_MAKS })
                : undefined
            }
          />
        </form>
      }
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button destructive isDisabled={saving || !ready} onPress={() => void submit()}>
            {saving
              ? t('k20.submitting')
              : kind === 'provider'
                ? t('risk.provider.confirm')
                : t('k20.confirm')}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4 pt-2">
        {failure !== null ? (
          <RequestError>{errorMessage(t, i18n, failure).message}</RequestError>
        ) : null}
        {preview.status === 'loading' ? (
          <p role="status" aria-live="polite">
            {t('common.state.loading')}
          </p>
        ) : null}
        {preview.status === 'error' ? (
          <QueryError error={preview.error} onRetry={preview.reload} />
        ) : null}

        {data && kind === 'upstream' ? (
          <section aria-labelledby="k20-dampak" className="flex flex-col gap-2">
            <h3 id="k20-dampak" className="typescale-title-small text-on-surface">
              {t('risk.common.preview_heading')}
            </h3>
            <UpstreamFacts data={data} terakhir={terakhir} />
            <p className="typescale-body-small text-on-surface-variant">
              {t('risk.common.estimate_note')}
            </p>
            <p className="typescale-body-small">
              {t('k20.preview.computed', { waktu: fmt.tanggalWaktu(data.dihitung_pada) })}
            </p>
          </section>
        ) : null}

        {data && kind === 'provider' ? (
          <section aria-labelledby="k20-dampak" className="flex flex-col gap-2">
            <h3 id="k20-dampak" className="typescale-title-small text-on-surface">
              {t('risk.common.preview_heading')}
            </h3>
            <p>{t('risk.provider.scope')}</p>
            <ul className="list-disc pl-5">
              {data.akan_cancelled === 0 && data.akan_failed === 0 ? (
                <li>{t('risk.common.body_zero')}</li>
              ) : null}
              {data.akan_cancelled > 0 ? (
                <li>{t('risk.common.cancelled', { count: data.akan_cancelled })}</li>
              ) : null}
              {data.akan_failed > 0 ? (
                <li>{t('risk.common.failed', { count: data.akan_failed })}</li>
              ) : null}
            </ul>
            <p>{t('risk.provider.new_requests')}</p>
            <p>{t('risk.provider.recover')}</p>
            <p>{t('risk.common.timing_window')}</p>
            <p className="typescale-body-small text-on-surface-variant">
              {t('risk.common.estimate_note')}
            </p>
            <p className="typescale-body-small">
              {t('k20.preview.computed', { waktu: fmt.tanggalWaktu(data.dihitung_pada) })}
            </p>
          </section>
        ) : null}

        {data && kind === undefined ? (
          <section aria-labelledby="k20-dampak" className="flex flex-col gap-2">
            <h3 id="k20-dampak" className="typescale-title-small text-on-surface">
              {t('k20.preview.heading')}
            </h3>
            <p>
              <Trans
                i18nKey="k20.impact.queued"
                values={{ jumlah: data.akan_cancelled, tujuan }}
                components={{ b: <strong /> }}
              />
            </p>
            <p>
              <Trans i18nKey="k20.impact.sent" values={{ tujuan }} components={{ b: <strong /> }} />
            </p>
            <ul className="list-disc pl-5">
              <li>{t('k20.preview.failed', { jumlah: data.akan_failed })}</li>
              {typeof data.dipakai_oleh_downstream_pool_count === 'number' ? (
                <li>
                  {t('k20.preview.downstream_count', {
                    jumlah: data.dipakai_oleh_downstream_pool_count,
                  })}
                </li>
              ) : null}
            </ul>
            <p className="typescale-body-small">
              {t('k20.preview.computed', { waktu: fmt.tanggalWaktu(data.dihitung_pada) })}
            </p>
            {terakhir.length > 0 ? (
              <InlineAlert tone="warning" heading={t('k20.preview.last_active_heading')}>
                <ul className="list-disc pl-5">
                  {terakhir.map((pool) => (
                    <li key={pool.downstream_pool_id}>{pool.nama}</li>
                  ))}
                </ul>
              </InlineAlert>
            ) : null}
          </section>
        ) : null}
      </div>
    </Dialog>
  );
}

/** Fakta upstream pool menurut ADR-0001 3a.10 (EN-04): hanya request yang sudah diteruskan ke pool ini berhenti. */
function UpstreamFacts({
  data,
  terakhir,
}: {
  data: PratinjauK20;
  terakhir: NonNullable<PratinjauK20['upstream_aktif_terakhir_untuk']>;
}): ReactNode {
  const { t } = useTranslation();
  const dipindah = data.akan_dipindah ?? 0;
  const nothing = data.akan_cancelled === 0 && data.akan_failed === 0 && dipindah === 0;
  const unused = data.dipakai_oleh_downstream_pool_count === 0;
  return (
    <>
      <p>{t('risk.upstream.scope')}</p>
      <ul className="list-disc pl-5">
        {nothing ? <li>{t('risk.upstream.body_zero')}</li> : null}
        {data.akan_cancelled > 0 ? (
          <li>{t('risk.upstream.cancelled', { count: data.akan_cancelled })}</li>
        ) : null}
        {data.akan_failed > 0 ? (
          <li>{t('risk.common.failed', { count: data.akan_failed })}</li>
        ) : null}
        {dipindah > 0 ? <li>{t('risk.upstream.moved', { count: dipindah })}</li> : null}
        {typeof data.dipakai_oleh_downstream_pool_count === 'number' &&
        data.dipakai_oleh_downstream_pool_count > 0 ? (
          <li>
            {t('k20.preview.downstream_count', { jumlah: data.dipakai_oleh_downstream_pool_count })}
          </li>
        ) : null}
      </ul>
      <p>{unused ? t('risk.upstream.unused') : t('risk.upstream.new_requests_rerouted')}</p>
      <p>{t('risk.upstream.timing_window')}</p>
      {terakhir.length > 0 ? (
        <InlineAlert tone="warning" heading={t('k20.preview.last_active_heading')}>
          <p>{t('risk.upstream.last_active')}</p>
          <p>{t('risk.upstream.last_active_waiting')}</p>
          <p>{t('risk.upstream.last_active_stop')}</p>
          <ul className="list-disc pl-5">
            {terakhir.map((pool) => (
              <li key={pool.downstream_pool_id}>{pool.nama}</li>
            ))}
          </ul>
        </InlineAlert>
      ) : null}
    </>
  );
}
