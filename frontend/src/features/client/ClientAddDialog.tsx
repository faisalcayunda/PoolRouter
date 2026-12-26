import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import {
  ApiError,
  type ApiClient,
  type Client,
  type Credential,
  type CredentialSecret,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { Dialog } from '../../components/m3/Dialog';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Select, SelectItem } from '../../components/m3/Select';
import { TextField } from '../../components/m3/TextField';
import { useMfaSegar } from '../auth/useMfaSegar';
import { errorMessage } from '../common/page';
import { NAMA_MAKS } from './clientForm';
import { OnceSecretDialog } from './OnceSecretDialog';
import { ALAMAT_HTTPS } from './WebhookScreen';

/**
 * Dialog S08b tambah client. Desain memuat nama, jenis kredensial, dan alamat webhook (opsional).
 * API `addClient` baru menerima nama dan limiter, jadi setelah client terbuat dialog langsung
 * membuat kredensial pertama dengan jenis pilihan pengguna dan menampilkan secret-nya sekali lewat
 * `OnceSecretDialog`; alamat webhook disimpan lewat `putWebhookConfig` setelah secret ditutup.
 * Penugasan pool/endpoint dilakukan di halaman detail client (API client tidak punya relasi pool).
 */
export function ClientAddDialog({
  client: clientProp,
  onClose,
  onSaved,
}: {
  client: ApiClient;
  onClose: () => void;
  /**
   * `webhookGagal` benar bila client sudah terbuat tetapi alamat webhook-nya gagal disimpan;
   * `kredensialGagal` benar bila client sudah terbuat tetapi kredensial pertamanya gagal dibuat.
   */
  onSaved: (hasil: { webhookGagal: boolean; kredensialGagal: boolean }) => void;
}): ReactNode {
  const { t, i18n } = useTranslation();
  // `createCredential` and `putWebhookConfig` are step-up operations: a user with TOTP and no
  // fresh code gets the code dialog here, not a silent failure after the client was already created.
  const { client, dialogMfa } = useMfaSegar(clientProp);
  const [nama, setNama] = useState('');
  const [jenis, setJenis] = useState<Credential['jenis']>('oauth2');
  const [webhook, setWebhook] = useState('');
  const [attempted, setAttempted] = useState(false);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  /** Error kredensial saat client sudah terbuat; dialog tetap terbuka tanpa tombol simpan ulang. */
  const [kredensialGagal, setKredensialGagal] = useState<unknown>(null);
  const [clientJadi, setClientJadi] = useState(false);
  const [secret, setSecret] = useState<CredentialSecret | null>(null);

  const trimmed = nama.trim();
  const namaError =
    trimmed === ''
      ? t('clients.error.name_required')
      : trimmed.length > NAMA_MAKS
        ? t('clients.error.name_too_long', { maks: NAMA_MAKS })
        : null;
  const alamat = webhook.trim();
  const webhookError =
    alamat !== '' && !ALAMAT_HTTPS.test(alamat) ? t('webhook.address.error') : null;

  async function saveWebhook(clientId: string): Promise<boolean> {
    if (alamat === '') return false;
    try {
      await client.putWebhookConfig(clientId, { webhook_url: alamat, aktif: true });
      return false;
    } catch {
      return true;
    }
  }

  async function submit(event?: FormEvent) {
    event?.preventDefault();
    setAttempted(true);
    if (saving || namaError || webhookError) return;
    setSaving(true);
    setFailure(null);
    setKredensialGagal(null);
    let baru: Client;
    try {
      baru = await client.addClient({
        nama: trimmed,
        limiter_penolakan_burst: null,
        limiter_penolakan_isi_ulang_per_detik: null,
      });
    } catch (error) {
      setFailure(error);
      setSaving(false);
      return;
    }
    setClientJadi(true);
    setSaving(false);
    // Client sudah ada: jangan pernah membuat ulang. Kredensial dibuat dulu supaya secret tampil
    // sekali sebelum dialog menutup; webhook disimpan setelah pengguna menutup secret.
    try {
      const dibuat = await client.createCredential(baru.client_id, { jenis });
      setSecret(dibuat);
      return;
    } catch (error) {
      setKredensialGagal(error);
    }
    const webhookGagal = await saveWebhook(baru.client_id);
    onSaved({ webhookGagal, kredensialGagal: true });
  }

  async function selesaiSecret() {
    const clientId = secret?.client_id ?? '';
    setSecret(null);
    const webhookGagal = await saveWebhook(clientId);
    onSaved({ webhookGagal, kredensialGagal: false });
  }

  if (secret !== null) {
    return (
      <>
        {dialogMfa}
        <OnceSecretDialog
          title={t('client.credential.dialog_title', { nama_client: trimmed })}
          fieldLabel={t('secret_once.dialog.client_secret')}
          value={secret.secret}
          clientId={secret.client_id}
          onDone={() => void selesaiSecret()}
        />
      </>
    );
  }

  return (
    <>
      {dialogMfa}
      <Dialog
        isOpen
        onOpenChange={(open) => {
          if (!open) onClose();
        }}
        title={t('client.form.title')}
        closeLabel={t('common.close')}
        scrollLabel={t('common.dialog_body')}
        footer={
          <>
            <Button variant="text" onPress={onClose}>
              {t('common.action.cancel')}
            </Button>
            <Button isDisabled={saving || clientJadi} onPress={() => void submit()}>
              {saving ? t('provider.form.saving') : t('client.form.save')}
            </Button>
          </>
        }
      >
        <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-4 pt-2">
          <p>{t('client.form.intro')}</p>
          {failure !== null ? (
            <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
          ) : null}
          {kredensialGagal !== null ? (
            <InlineAlert tone="error">
              {kredensialGagal instanceof ApiError && kredensialGagal.status === 409
                ? t('client.form.credential_failed_max')
                : t('client.form.credential_failed', {
                    pesan: errorMessage(t, i18n, kredensialGagal).message,
                  })}
            </InlineAlert>
          ) : null}
          <TextField
            label={t('client.form.name')}
            description={t('client.form.name_help')}
            value={nama}
            onChange={setNama}
            autoComplete="off"
            isInvalid={attempted && namaError !== null}
            errorMessage={namaError}
          />
          <Select
            label={t('client.form.cred_type')}
            selectedKey={jenis}
            onSelectionChange={(key) => setJenis(key === 'api_key' ? 'api_key' : 'oauth2')}
            className="[&>button]:w-full"
          >
            <SelectItem id="oauth2">{t('client.type.oauth')}</SelectItem>
            <SelectItem id="api_key">{t('client.type.api_key')}</SelectItem>
          </Select>
          <p className="typescale-body-small -mt-1 text-on-surface-variant">
            {t('client.form.pool_hint')}
          </p>
          <TextField
            label={t('client.form.webhook')}
            description={t('client.form.webhook_help')}
            value={webhook}
            onChange={setWebhook}
            inputMode="url"
            autoComplete="off"
            isInvalid={attempted && webhookError !== null}
            errorMessage={webhookError}
          />
        </form>
      </Dialog>
    </>
  );
}
