import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { api, ApiError, type AllowlistEntry, type ApiClient } from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Card } from '../../components/m3/Card';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { StatusLabel } from '../../components/m3/StatusLabel';
import { TextField } from '../../components/m3/TextField';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { SectionCard } from '../common/layout';
import { errorMessage, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { ScrollArea } from '../common/ScrollArea';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import { useMfaSegar } from '../auth/useMfaSegar';
import { fieldDari } from '../../api/galat';

const TH = 'border-b border-outline-variant px-4 py-1.5 font-semibold';
const TD = 'typescale-body-medium px-4 py-1.5 align-middle';

/** Batas panjang domain di server (`DOMAIN_MAX` di `admin/allowlist.rs`). */
export const DOMAIN_MAKS = 253;

const OKTET = '(25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)';
/** Alamat IPv4 persis seperti `Ipv4Addr::parse` di Rust: empat oktet 0 sampai 255 tanpa nol di depan. */
const IPV4 = new RegExp(`^${OKTET}(\\.${OKTET}){3}$`);

/**
 * Normalisasi dan pemeriksaan seperti `periksa_domain` di server: dipangkas, huruf kecil, tidak
 * kosong, bukan IPv4, paling panjang 253 karakter, hanya huruf ASCII, angka, `-` dan `.`.
 * Klien sedikit lebih ketat: tiap label di antara titik harus berisi. Server menerima `.`, `..`,
 * `.a`, `a.` dan `a..b`, tetapi nama itu tidak pernah jadi hostname yang sah, dan `.` serta `..`
 * hilang saat path `/webhook-allowlist/{domain}` dinormalisasi (`encodeURIComponent` tidak
 * mengubah titik), sehingga PUT atau DELETE akan mengenai alamat lain. Server tetap yang berwenang.
 */
export function periksaDomain(masukan: string): { domain: string; sah: boolean } {
  const domain = masukan.trim().toLowerCase();
  const sah =
    domain !== '' &&
    !IPV4.test(domain) &&
    [...domain].length <= DOMAIN_MAKS &&
    /^[a-z0-9.-]+$/.test(domain) &&
    domain.split('.').every((label) => label !== '');
  return { domain, sah };
}

/** `id` membedakan satu pembukaan dialog dari yang berikutnya (hasil permintaan yang terlambat). */
type Dialogs = { id: number; jenis: 'nonaktif' | 'hapus'; domain: string; aktif: boolean } | null;

function ConfirmDialog({
  jenis,
  domain,
  aktif,
  busy,
  failure,
  onConfirm,
  onClose,
}: {
  jenis: 'nonaktif' | 'hapus';
  domain: string;
  /** Status domain saat dialog dibuka: domain nonaktif sudah menolak pengiriman. */
  aktif: boolean;
  busy: boolean;
  failure: unknown;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const { t, i18n } = useTranslation();
  const hapus = jenis === 'hapus';
  return (
    <Dialog
      isOpen
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={
        hapus
          ? t('allowlist.delete.title', { domain })
          : t('allowlist.deactivate.title', { domain })
      }
      closeLabel={t('common.close')}
      scrollLabel={t('common.dialog_body')}
      footer={
        <>
          <Button variant="text" onPress={onClose}>
            {t('common.action.cancel')}
          </Button>
          <Button destructive isDisabled={busy} onPress={onConfirm}>
            {hapus ? t('allowlist.delete.confirm') : t('allowlist.deactivate.confirm')}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3 pt-2">
        <p>{aktif ? t('allowlist.consequence') : t('allowlist.consequence_inactive')}</p>
        <p>{hapus ? t('allowlist.delete.body') : t('allowlist.deactivate.body')}</p>
        {failure !== null ? (
          <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
        ) : null}
      </div>
    </Dialog>
  );
}

function AddForm({
  client,
  existing,
  disabled,
  onAdded,
}: {
  client: ApiClient;
  existing: readonly string[];
  /** True unless the list is loaded: the duplicate check needs the real rows. */
  disabled: boolean;
  onAdded: (domain: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [masukan, setMasukan] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [serverRejected, setServerRejected] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);

  const { domain, sah } = periksaDomain(masukan);
  const sudahAda = sah && existing.includes(domain);
  const fieldError = serverRejected || !sah ? t('allowlist.error.format') : null;
  const error = fieldError ?? (sudahAda ? t('allowlist.error.exists') : null);

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (disabled || saving || error !== null) return;
    setSaving(true);
    setFailure(null);
    try {
      await client.putWebhookAllowlistEntry(domain, { aktif: true });
      setMasukan('');
      setAttempted(false);
      onAdded(domain);
    } catch (e) {
      if (
        e instanceof ApiError &&
        e.status === 422 &&
        e.problem?.errors?.some((f) => fieldDari(f).replace(/^\//, '') === 'domain')
      ) {
        setServerRejected(true);
      } else {
        setFailure(e);
      }
    }
    setSaving(false);
  }

  return (
    <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-4">
      {failure !== null ? (
        <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
      ) : null}
      <TextField
        label={t('allowlist.add.field')}
        description={t('allowlist.add.help')}
        value={masukan}
        onChange={(v) => {
          setMasukan(v);
          setServerRejected(false);
          setFailure(null);
        }}
        autoComplete="off"
        isDisabled={disabled}
        isInvalid={attempted && error !== null}
        errorMessage={error}
        className="max-w-xl [&_input]:font-code"
      />
      <div>
        <Button isDisabled={disabled || saving} onPress={() => void submit()}>
          {t('allowlist.add.submit')}
        </Button>
      </div>
    </form>
  );
}

export interface AllowlistScreenProps {
  client?: ApiClient;
}

/**
 * Allowlist domain webhook (platform admin saja). Daftar bersifat global: pengiriman selalu
 * memeriksanya, dan menyimpan konfigurasi webhook memeriksanya hanya bila `aktif` true. Kontrak API tidak punya kolom alasan (server menulis teks
 * audit sendiri), jadi tidak ada isian alasan di sini.
 */
export function AllowlistScreen({ client: clientProp = api }: AllowlistScreenProps): ReactNode {
  const { t } = useTranslation();
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const role = useRole();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const snackbar = useSnackbar();
  useDocumentTitle(t('title.page.allowlist'));
  const allowed = role === null || role === 'platform_admin';
  const [dialog, setDialog] = useState<Dialogs>(null);
  const [dialogBusy, setDialogBusy] = useState(false);
  const [dialogFailure, setDialogFailure] = useState<unknown>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [rowFailure, setRowFailure] = useState<unknown>(null);
  // Dialog yang sedang terbuka; hasil permintaan dari dialog yang sudah ditutup tidak boleh menyentuhnya.
  const activeDialog = useRef<number | null>(null);
  const dialogSeq = useRef(0);
  const focusTitle = useRef(false);

  const list = useQuery<AllowlistEntry[]>(
    (signal) => client.listWebhookAllowlist({ signal }),
    'webhook-allowlist',
    { enabled: allowed },
  );

  // Baris terakhir yang berhasil dimuat tetap tampil selama muat ulang (setelah aksi baris), supaya
  // tabel dan tombol yang sedang fokus tidak lepas. `useQuery` mengosongkan data saat `loading`; itu
  // dibiarkan karena layar lain bergantung padanya. Galat membuang baris lama: jangan tampilkan data
  // basi di samping pesan galat.
  const [shown, setShown] = useState<AllowlistEntry[] | null>(null);
  if (list.status === 'success' && list.data !== shown) setShown(list.data);
  if (list.status === 'error' && shown !== null) setShown(null);

  // Setelah aksi baris, tombol pemicu bisa hilang (baris dihapus) atau diganti; bila fokus jatuh ke
  // body, ia pindah ke judul halaman.
  useEffect(() => {
    if (!focusTitle.current) return;
    focusTitle.current = false;
    if (document.activeElement && document.activeElement !== document.body) return;
    titleRef.current?.focus();
  }, [shown, titleRef]);

  if (!allowed) return <Forbidden />;

  const rows = shown ?? [];
  // Selama muat ulang, baris yang tampil bisa basi (baris yang baru dihapus, status yang baru diubah):
  // aksi baris menunggu daftar baru, seperti form tambah.
  const rowsLocked = list.status !== 'success';

  function openDialog(jenis: 'nonaktif' | 'hapus', row: AllowlistEntry) {
    dialogSeq.current += 1;
    activeDialog.current = dialogSeq.current;
    setDialogBusy(false);
    setDialogFailure(null);
    setDialog({ id: dialogSeq.current, jenis, domain: row.domain, aktif: row.aktif });
  }

  function closeDialog() {
    activeDialog.current = null;
    setDialog(null);
    setDialogFailure(null);
    setDialogBusy(false);
  }

  async function aktifkan(domain: string) {
    if (busy !== null) return;
    setBusy(domain);
    setRowFailure(null);
    try {
      await client.putWebhookAllowlistEntry(domain, { aktif: true });
      setRowFailure(null);
      focusTitle.current = true;
      snackbar.notify(t('allowlist.snackbar.activated', { domain }));
      list.reload();
    } catch (error) {
      setRowFailure(error);
    }
    setBusy(null);
  }

  async function konfirmasi() {
    if (dialog === null || dialogBusy) return;
    const { id, jenis, domain } = dialog;
    setDialogBusy(true);
    setDialogFailure(null);
    try {
      if (jenis === 'hapus') await client.deleteWebhookAllowlistEntry(domain);
      else await client.putWebhookAllowlistEntry(domain, { aktif: false });
    } catch (error) {
      // Dialog sudah ditutup (atau diganti) selagi permintaan berjalan: galatnya tidak boleh muncul di
      // dialog berikutnya, jadi tampil di atas tabel.
      if (activeDialog.current === id) {
        setDialogFailure(error);
        setDialogBusy(false);
      } else {
        setRowFailure(error);
      }
      return;
    }
    // Perubahannya sudah terjadi di server, jadi daftar dan pemberitahuan tetap jalan; hanya dialog
    // yang masih aktif yang ditutup.
    if (activeDialog.current === id) {
      closeDialog();
      focusTitle.current = true;
    }
    setRowFailure(null);
    snackbar.notify(
      jenis === 'hapus'
        ? t('allowlist.snackbar.deleted', { domain })
        : t('allowlist.snackbar.deactivated', { domain }),
    );
    list.reload();
  }

  return (
    <section className="flex flex-col gap-6">
      {dialogMfa}
      <PageHeader
        title={t('allowlist.page.title')}
        subtitle={t('allowlist.page.subtitle')}
        titleRef={titleRef}
      />

      <SectionCard title={t('allowlist.add.heading')}>
        <AddForm
          client={client}
          existing={rows.map((row) => row.domain)}
          // Not closable client-side: two admins with stale lists can still race, because the PUT
          // is an upsert and the contract has no create-only variant.
          disabled={list.status !== 'success'}
          onAdded={(domain) => {
            setRowFailure(null);
            snackbar.notify(t('allowlist.snackbar.added', { domain }));
            list.reload();
          }}
        />
      </SectionCard>

      {list.status === 'loading' && shown === null ? (
        <LoadingState label={t('common.state.loading')} />
      ) : null}
      {list.status === 'error' ? <QueryError error={list.error} onRetry={list.reload} /> : null}
      {rowFailure !== null ? <RowFailure error={rowFailure} /> : null}

      {shown !== null && rows.length === 0 ? (
        <Card variant="container" className="flex flex-col items-center gap-3 p-8 text-center">
          <h2 className="typescale-title-large text-on-surface">{t('allowlist.empty.title')}</h2>
          <p className="typescale-body-medium max-w-xl text-on-surface-variant">
            {t('allowlist.empty.body')}
          </p>
        </Card>
      ) : null}

      {rows.length > 0 ? (
        <Card variant="container" className="overflow-hidden">
          <ScrollArea label={t('allowlist.page.title')}>
            <div className="table-card">
              <table className="w-full border-collapse text-left">
                <caption className="sr-only">{t('allowlist.page.title')}</caption>
                <thead>
                  <tr className="typescale-label-large bg-surface-container-low text-brand-navy">
                    <th scope="col" className={TH}>
                      {t('allowlist.col.domain')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('allowlist.col.status')}
                    </th>
                    <th scope="col" className={TH}>
                      {t('allowlist.col.actions')}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <tr
                      key={row.domain}
                      className="border-b border-outline-variant text-on-surface"
                    >
                      <td data-label={t('allowlist.col.domain')} className={TD}>
                        <span className="font-code break-all">{row.domain}</span>
                      </td>
                      <td data-label={t('allowlist.col.status')} className={TD}>
                        <StatusLabel tone={row.aktif ? 'success' : 'neutral'}>
                          {row.aktif ? t('common.state.active') : t('allowlist.status.inactive')}
                        </StatusLabel>
                      </td>
                      <td data-label={t('allowlist.col.actions')} className={TD}>
                        <div className="flex flex-wrap items-center gap-1">
                          {row.aktif ? (
                            <Button
                              variant="text"
                              aria-label={t('allowlist.row.deactivate_aria', {
                                domain: row.domain,
                              })}
                              isDisabled={rowsLocked}
                              onPress={() => openDialog('nonaktif', row)}
                            >
                              {t('allowlist.row.deactivate')}
                            </Button>
                          ) : (
                            <Button
                              variant="text"
                              isDisabled={rowsLocked || busy !== null}
                              aria-label={t('allowlist.row.activate_aria', { domain: row.domain })}
                              onPress={() => void aktifkan(row.domain)}
                            >
                              {t('allowlist.row.activate')}
                            </Button>
                          )}
                          <Button
                            variant="text"
                            destructive
                            aria-label={t('allowlist.row.delete_aria', { domain: row.domain })}
                            isDisabled={rowsLocked}
                            onPress={() => openDialog('hapus', row)}
                          >
                            {t('common.action.delete')}
                          </Button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </ScrollArea>
        </Card>
      ) : null}

      {dialog ? (
        <ConfirmDialog
          jenis={dialog.jenis}
          domain={dialog.domain}
          aktif={dialog.aktif}
          busy={dialogBusy}
          failure={dialogFailure}
          onConfirm={() => void konfirmasi()}
          onClose={closeDialog}
        />
      ) : null}
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}

function RowFailure({ error }: { error: unknown }): ReactNode {
  const { t, i18n } = useTranslation();
  return <InlineAlert tone="error">{errorMessage(t, i18n, error).message}</InlineAlert>;
}
