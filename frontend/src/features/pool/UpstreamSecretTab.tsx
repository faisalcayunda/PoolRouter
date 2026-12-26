import { useRef, useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ApiError,
  type ApiClient,
  type UpstreamPoolSecret,
  type UpstreamPoolSecretDaftar,
} from '../../api/client';
import { fieldDari } from '../../api/galat';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { TextField } from '../../components/m3/TextField';
import { useFormatter } from '../../i18n/useFormatter';
import { errorMessage, LoadingState, QueryError } from '../common/page';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';

/**
 * Tab "Secret akun" (ADR-0014 D2 dan D11 butir 6): nama secret yang dirujuk template provider,
 * dan override per akun. Layar hanya menulis dan menghapus: server tidak pernah mengirim nilai, jadi
 * tidak ada aksi Lihat atau Salin. Nilai hidup di state dialog dan hilang saat dialog ditutup.
 *
 * Penulisan dan penghapusan butuh MFA segar: `client` di sini sudah dibungkus `useMfaSegar` oleh
 * layar induk, yang juga merender dialog kodenya.
 */

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-middle';

type Dialogs = { jenis: 'ganti' | 'hapus'; nama: string } | null;

interface Baris {
  nama: string;
  override: UpstreamPoolSecret | null;
}

/** Gabungan nama yang dirujuk template dan nama yang ditimpa, urut abjad. */
export function susunBaris(daftar: UpstreamPoolSecretDaftar): Baris[] {
  const timpaan = new Map(daftar.ditimpa.map((s) => [s.nama_secret, s]));
  const nama = [...new Set([...daftar.dirujuk_template, ...timpaan.keys()])].sort();
  return nama.map((n) => ({ nama: n, override: timpaan.get(n) ?? null }));
}

function GantiDialog({
  client,
  poolId,
  nama,
  onClose,
  onSaved,
}: {
  client: ApiClient;
  poolId: string;
  nama: string;
  onClose: () => void;
  onSaved: (nama: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [nilai, setNilai] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [namaHilang, setNamaHilang] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const nilaiError = nilai === '' ? t('secret.error.value_required') : null;

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    // Dialog dirender di dalam form layar induk: submit tidak boleh naik dan menyimpan konfigurasi pool.
    event?.stopPropagation();
    setAttempted(true);
    if (saving || nilaiError) return;
    setSaving(true);
    setFailure(null);
    try {
      await client.putUpstreamPoolSecret(poolId, nama, nilai);
      setNilai('');
      onSaved(nama);
    } catch (error) {
      if (
        error instanceof ApiError &&
        error.status === 422 &&
        error.problem?.errors?.some((e) => fieldDari(e).replace(/^\//, '') === 'nama')
      ) {
        setNamaHilang(true);
      } else {
        setFailure(error);
      }
      setSaving(false);
    }
  }

  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('upstream.secret.replace.title', { nama })}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button isDisabled={saving} onPress={() => void submit()}>
            {saving ? t('provider.form.saving') : t('secret.replace.confirm')}
          </Button>
        </>
      }
    >
      <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-4 pt-2">
        {namaHilang ? (
          <InlineAlert tone="error">{t('upstream.secret.error.name_gone')}</InlineAlert>
        ) : failure !== null ? (
          <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
        ) : null}
        <TextField
          label={t('secret.replace.new_value')}
          description={t('upstream.secret.replace.help')}
          type="password"
          value={nilai}
          onChange={setNilai}
          autoComplete="new-password"
          isInvalid={attempted && nilaiError !== null}
          errorMessage={nilaiError}
        />
      </form>
    </Dialog>
  );
}

function HapusDialog({
  client,
  poolId,
  nama,
  onClose,
  onDeleted,
}: {
  client: ApiClient;
  poolId: string;
  nama: string;
  onClose: () => void;
  onDeleted: (nama: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);

  async function hapus() {
    if (busy) return;
    setBusy(true);
    setFailure(null);
    try {
      await client.deleteUpstreamPoolSecret(poolId, nama);
      onDeleted(nama);
    } catch (error) {
      setFailure(error);
      setBusy(false);
    }
  }

  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('upstream.secret.delete.title', { nama })}
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button destructive isDisabled={busy} onPress={() => void hapus()}>
            {t('upstream.secret.delete.confirm')}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 pt-2">
        <p>{t('upstream.secret.delete.body')}</p>
        {failure !== null ? (
          <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
        ) : null}
      </div>
    </Dialog>
  );
}

export interface UpstreamSecretTabProps {
  /** Klien yang sudah dibungkus `useMfaSegar` oleh layar induk. */
  client: ApiClient;
  poolId: string;
  /** Dipanggil sesudah override ditulis atau dihapus: keadaan akun direset server (ADR-0014 D2 butir 9). */
  onChanged: (pesan: string) => void;
}

export function UpstreamSecretTab({
  client,
  poolId,
  onChanged,
}: UpstreamSecretTabProps): ReactNode {
  const { t } = useTranslation();
  const fmt = useFormatter();
  const [dialog, setDialog] = useState<Dialogs>(null);
  // Bacaan terakhir tetap tampil saat daftar dimuat ulang, supaya tabel dan pemicu dialog tidak lepas.
  const [terakhir, setTerakhir] = useState<UpstreamPoolSecretDaftar | null>(null);
  const intro = useRef<HTMLParagraphElement>(null);
  const daftar = useQuery<UpstreamPoolSecretDaftar>(async (signal) => {
    const hasil = await client.listUpstreamPoolSecrets(poolId, { signal });
    setTerakhir(hasil);
    return hasil;
  }, `upstream-secret:${poolId}`);

  const data = daftar.status === 'success' ? daftar.data : terakhir;
  if (daftar.status === 'error') return <QueryError error={daftar.error} onRetry={daftar.reload} />;
  if (data === null) return <LoadingState label={t('common.state.loading')} />;

  const baris = susunBaris(data);

  function selesai(pesan: string) {
    setDialog(null);
    onChanged(pesan);
    daftar.reload();
    // Baris yang dihapus tidak lagi punya tombol untuk menerima fokus; kembali ke awal daftar.
    setTimeout(() => intro.current?.focus(), 0);
  }

  return (
    <div className="flex flex-col gap-4">
      <p
        ref={intro}
        tabIndex={-1}
        aria-busy={daftar.status === 'loading'}
        className="typescale-body-medium text-on-surface-variant outline-none"
      >
        {t('upstream.secret.intro')}
      </p>
      {baris.length === 0 ? (
        <InlineAlert tone="info">{t('upstream.secret.empty')}</InlineAlert>
      ) : (
        <ScrollArea label={t('upstream.secret.heading')}>
          <div className="table-card">
            <table className="w-full border-collapse text-left">
              <caption className="sr-only">{t('upstream.secret.heading')}</caption>
              <thead>
                <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                  <th scope="col" className={TH}>
                    {t('secret.col.name')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('upstream.secret.col.source')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('secret.col.value')}
                  </th>
                  <th scope="col" className={TH}>
                    {t('secret.col.actions')}
                  </th>
                </tr>
              </thead>
              <tbody>
                {baris.map(({ nama, override }) => (
                  <tr key={nama} className="border-b border-outline-variant text-on-surface">
                    <td data-label={t('secret.col.name')} className={TD}>
                      <span className="break-all">{nama}</span>
                    </td>
                    <td data-label={t('upstream.secret.col.source')} className={TD}>
                      {override ? (
                        <div className="flex flex-col items-start gap-1">
                          <StatusLabel tone="info" icon={null}>
                            {t('upstream.secret.source.override')}
                          </StatusLabel>
                          <span className="typescale-body-small text-on-surface-variant">
                            {t('upstream.secret.version', {
                              versi: override.secret_versi,
                              waktu: fmt.tanggalWaktu(override.diubah_at),
                            })}
                          </span>
                        </div>
                      ) : (
                        <StatusLabel tone="neutral">
                          {t('upstream.secret.source.global')}
                        </StatusLabel>
                      )}
                    </td>
                    <td data-label={t('secret.col.value')} className={TD}>
                      {/* Selalu tersamar: server tidak mengirim nilai, jadi tidak ada yang bisa ditampilkan. */}
                      <span className="text-on-surface-variant" aria-hidden="true">
                        {t('secret.masked')}
                      </span>
                      <span className="sr-only">{t('secret.masked_label')}</span>
                    </td>
                    <td data-label={t('secret.col.actions')} className={TD}>
                      <div className="flex flex-wrap gap-1">
                        <Button
                          variant="text"
                          aria-label={t('secret.row.replace_aria', { nama })}
                          onPress={() => setDialog({ jenis: 'ganti', nama })}
                        >
                          {t('secret.page.replace')}
                        </Button>
                        {override ? (
                          <Button
                            variant="text"
                            destructive
                            aria-label={t('upstream.secret.row.delete_aria', { nama })}
                            onPress={() => setDialog({ jenis: 'hapus', nama })}
                          >
                            {t('common.action.delete')}
                          </Button>
                        ) : null}
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </ScrollArea>
      )}

      {dialog?.jenis === 'ganti' ? (
        <GantiDialog
          client={client}
          poolId={poolId}
          nama={dialog.nama}
          onClose={() => setDialog(null)}
          onSaved={(nama) => selesai(t('upstream.secret.snackbar.saved', { nama }))}
        />
      ) : null}
      {dialog?.jenis === 'hapus' ? (
        <HapusDialog
          client={client}
          poolId={poolId}
          nama={dialog.nama}
          onClose={() => setDialog(null)}
          onDeleted={(nama) => selesai(t('upstream.secret.snackbar.deleted', { nama }))}
        />
      ) : null}
    </div>
  );
}
