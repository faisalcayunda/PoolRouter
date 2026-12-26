import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { i18n as I18n } from 'i18next';
import {
  api,
  ApiError,
  type ApiClient,
  type DownstreamPool,
  type Provider,
  type UpstreamPool,
} from '../../api/client';
import { Button } from '../../components/m3/Button';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { Select, SelectItem } from '../../components/m3/Select';
import { Switch } from '../../components/m3/Switch';
import { TextArea, TextField } from '../../components/m3/TextField';
import { useDocumentTitle, useFocusOnMount } from '../common/a11y';
import { useCrumbName } from '../common/CrumbName';
import { FieldGrid, SectionCard, SELECT_FILL } from '../common/layout';
import { errorMessage, LoadingState, PageHeader, QueryError } from '../common/page';
import { useRole } from '../common/RoleContext';
import { useQuery } from '../common/useQuery';
import { SnackbarRegion, useSnackbar } from '../common/useSnackbar';
import { Forbidden } from '../provider/Forbidden';
import { LinkButton } from '../provider/LinkButton';
import {
  ALASAN_MAKS,
  draftFromPool,
  emptyDraft,
  errorCount,
  firstInvalid,
  JENIS_ALOKASI,
  kolomTampil,
  noErrors,
  ruteKey,
  serverErrors,
  SIFAT_ALOKASI,
  toDownstreamConfig,
  type DownstreamDraft,
  type DraftErrors,
  type DraftField,
  type FieldIssue,
  type RuteField,
} from './downstreamForm';
import { emptyRute, prioritasBerikut, RUTE_MAKS, STRATEGI, type RuteDraft } from './ruteDraft';
import type { StrategiRute } from '../../api/client';

function tDynamic(instance: I18n, key: string, vars: Record<string, unknown> = {}): string {
  return (instance.t as (k: string, o?: Record<string, unknown>) => string)(key, vars);
}

function issueMessage(instance: I18n, issue: FieldIssue): string {
  // `alokasi_kelebihan` tanpa angka dari server memakai kalimat umum, bukan "sebanyak ".
  const kode =
    issue.kode === 'alokasi_kelebihan' && issue.batas === undefined
      ? 'alokasi_kelebihan_umum'
      : issue.kode;
  return tDynamic(instance, `downstream.form.error.${kode}`, { ...issue });
}

/** Fokus ke kontrol di dalam `data-field`; tanpa kontrol (galat daftar), elemen itu sendiri (tabindex -1). */
function focusField(field: string): void {
  const host = document.querySelector<HTMLElement>(`[data-field="${field}"]`);
  (host?.querySelector<HTMLElement>('input, textarea, button') ?? host)?.focus();
}

/** Isi `fields` tanpa kunci `field`; `undefined` berarti tidak ada galat di sana. */
function tanpa(fields: DraftErrors['fields'], field: DraftField): DraftErrors['fields'] {
  const next = { ...fields };
  delete next[field];
  return next;
}

interface DownstreamFormProps {
  client: ApiClient;
  upstreams: UpstreamPool[];
  providerNames: ReadonlyMap<string, string>;
  /** Pool yang sedang disunting; `null` = membuat baru. */
  initial: DownstreamPool | null;
}

function DownstreamForm({
  client,
  upstreams,
  providerNames,
  initial,
}: DownstreamFormProps): ReactNode {
  const { t, i18n } = useTranslation();
  const snackbar = useSnackbar();
  const titleRef = useFocusOnMount<HTMLHeadingElement>();
  const [current, setCurrent] = useState<DownstreamPool | null>(initial);
  useCrumbName(current?.downstream_pool_id, current?.nama);
  const [draft, setDraft] = useState<DownstreamDraft>(() =>
    initial ? draftFromPool(initial) : emptyDraft(),
  );
  const [errors, setErrors] = useState<DraftErrors>(noErrors);
  const [lainnya, setLainnya] = useState(0);
  const [failure, setFailure] = useState<unknown>(null);
  const [saving, setSaving] = useState(false);
  // Fokus yang ditunda sampai baris baru benar-benar dirender (tambah atau hapus akun).
  const pendingFocus = useRef<string | null>(null);
  useEffect(() => {
    if (pendingFocus.current === null) return;
    focusField(pendingFocus.current);
    pendingFocus.current = null;
  });

  const mode = current ? 'update' : 'create';
  useDocumentTitle(t('title.page.downstream'));

  const banyak = draft.rute.length;
  const satuRute = banyak === 1;
  const pertama = draft.rute[0];
  const tampil = kolomTampil(draft);

  function setNama(value: string) {
    setDraft((d) => ({ ...d, nama: value }));
    setErrors((e) => ({ ...e, fields: tanpa(e.fields, 'nama') }));
  }

  function setTtl(value: string) {
    setDraft((d) => ({ ...d, ttl_jam: value }));
    setErrors((e) => ({ ...e, fields: tanpa(e.fields, 'ttl_jam') }));
  }

  function setAlasan(value: string) {
    setDraft((d) => ({ ...d, alasan: value }));
    setErrors((e) => ({ ...e, fields: tanpa(e.fields, 'alasan') }));
  }

  function setRute(index: number, patch: Partial<RuteDraft>, cleared: RuteField[] = []) {
    setDraft((d) => ({
      ...d,
      rute: d.rute.map((r, i) => (i === index ? { ...r, ...patch } : r)),
    }));
    setErrors((e) => {
      const row = e.baris[index];
      if (!row || !cleared.some((f) => row[f] !== undefined)) return e;
      const next = { ...row };
      for (const f of cleared) delete next[f];
      return { ...e, baris: { ...e.baris, [index]: next } };
    });
  }

  /** Galat `ganda` ada di baris lain juga: memilih ulang satu akun bisa membereskan baris yang bukan miliknya. */
  function bersihkanGanda() {
    setErrors((e) => {
      const baris: DraftErrors['baris'] = {};
      for (const [i, row] of Object.entries(e.baris)) {
        const next = { ...row };
        if (next.upstream_pool_id?.kode === 'ganda') delete next.upstream_pool_id;
        if (Object.keys(next).length > 0) baris[Number(i)] = next;
      }
      return { ...e, baris };
    });
  }

  /** Ganti strategi menyembunyikan kolom lain, jadi galat kolom itu tidak boleh tertinggal. */
  function setStrategi(strategi: StrategiRute) {
    setDraft((d) => ({ ...d, strategi }));
    setErrors((e) => {
      const baris: DraftErrors['baris'] = {};
      for (const [i, row] of Object.entries(e.baris)) {
        const next = { ...row };
        delete next.prioritas_rute;
        delete next.bobot;
        if (Object.keys(next).length > 0) baris[Number(i)] = next;
      }
      return { fields: tanpa(e.fields, 'strategi'), baris };
    });
  }

  /** Alokasi hanya hidup di rute pertama dan hanya terlihat saat rute tunggal. */
  function setAlokasi(patch: Partial<RuteDraft>, field: DraftField) {
    setRute(0, patch);
    setErrors((e) => ({ ...e, fields: tanpa(e.fields, field) }));
  }

  function tambahRute() {
    if (banyak >= RUTE_MAKS) return;
    pendingFocus.current = ruteKey(banyak, 'upstream_pool_id');
    setDraft((d) => ({ ...d, rute: [...d.rute, emptyRute(prioritasBerikut(d.rute))] }));
    // Galat daftar (jumlah, minimal satu aktif) sudah usang begitu daftarnya berubah.
    setErrors((e) => ({ ...e, fields: tanpa(e.fields, 'rute') }));
  }

  function hapusRute(index: number) {
    if (banyak <= 1) return;
    // Baris sebelumnya, atau baris pertama bila yang pertama dihapus.
    pendingFocus.current = ruteKey(Math.max(0, index - 1), 'upstream_pool_id');
    setDraft((d) => ({ ...d, rute: d.rute.filter((_, i) => i !== index) }));
    // Indeks baris bergeser, jadi galat per baris tidak lagi menunjuk baris yang sama.
    setErrors((e) => ({ fields: tanpa(e.fields, 'rute'), baris: {} }));
  }

  function showErrors(next: DraftErrors) {
    setErrors(next);
    const first = firstInvalid(next, banyak);
    if (first) queueMicrotask(() => focusField(first));
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (saving) return;
    setFailure(null);
    setLainnya(0);
    const built = toDownstreamConfig(draft, mode);
    if (!built.ok) {
      showErrors(built.errors);
      return;
    }
    setErrors(noErrors());
    setSaving(true);
    try {
      const saved = current
        ? await client.updateDownstreamPool(current.downstream_pool_id, built.body)
        : await client.createDownstreamPool(built.body);
      setCurrent(saved);
      setDraft(draftFromPool(saved));
      if (!current && typeof window !== 'undefined') {
        window.history.replaceState(
          null,
          '',
          `/downstream/${encodeURIComponent(saved.downstream_pool_id)}`,
        );
      }
      snackbar.notify(t('downstream.form.saved', { nama: saved.nama }));
    } catch (error) {
      const mapped =
        error instanceof ApiError && error.status === 422
          ? serverErrors(error.problem, banyak)
          : null;
      if (mapped && (errorCount(mapped.errors) > 0 || mapped.lainnya > 0)) {
        setLainnya(mapped.lainnya);
        showErrors(mapped.errors);
      } else {
        setFailure(error);
      }
    } finally {
      setSaving(false);
    }
  }

  const invalidCount = errorCount(errors);
  const err = (field: DraftField) => {
    const issue = errors.fields[field];
    return {
      isInvalid: issue !== undefined,
      errorMessage: issue ? issueMessage(i18n, issue) : undefined,
    };
  };
  const rowErr = (index: number, field: RuteField) => {
    const issue = errors.baris[index]?.[field];
    return {
      isInvalid: issue !== undefined,
      errorMessage: issue ? issueMessage(i18n, issue) : undefined,
    };
  };
  const upstreamLabel = (pool: UpstreamPool) => {
    const provider = providerNames.get(pool.provider_id);
    return provider ? `${pool.nama} (${provider})` : pool.nama;
  };
  const beralokasi = pertama !== undefined && pertama.jenis !== 'none';

  return (
    <section className="flex flex-col gap-6">
      <PageHeader
        title={
          current
            ? t('downstream.form.title_edit', { nama: current.nama })
            : t('downstream.page.add')
        }
        subtitle={t('downstream.page.subtitle')}
        titleRef={titleRef}
        actions={
          <LinkButton href="/downstream" variant="text">
            {t('downstream.form.back')}
          </LinkButton>
        }
      />

      {invalidCount > 0 ? (
        <InlineAlert tone="error">
          {t('downstream.form.error.summary', { jumlah: invalidCount })}
        </InlineAlert>
      ) : null}
      {lainnya > 0 ? (
        <InlineAlert tone="error">
          {t('downstream.form.error.lainnya', { jumlah: lainnya })}
        </InlineAlert>
      ) : null}
      {failure !== null ? (
        <InlineAlert tone="error">{errorMessage(t, i18n, failure).message}</InlineAlert>
      ) : null}

      <form noValidate onSubmit={(e) => void submit(e)} className="flex flex-col gap-6">
        <SectionCard
          title={
            mode === 'create'
              ? t('downstream.page.form_heading')
              : t('downstream.form.group.general')
          }
        >
          <FieldGrid>
            <div data-field="nama">
              <TextField
                label={t('downstream.col.name')}
                value={draft.nama}
                onChange={setNama}
                autoComplete="off"
                {...err('nama')}
              />
            </div>
            <div data-field="ttl_jam">
              <TextField
                label={t('downstream.page.ttl')}
                description={t('downstream.page.ttl_help')}
                value={draft.ttl_jam}
                onChange={setTtl}
                inputMode="decimal"
                autoComplete="off"
                {...err('ttl_jam')}
              />
            </div>
          </FieldGrid>
        </SectionCard>

        <SectionCard
          title={t('downstream.form.group.rute')}
          actions={
            <Button
              variant="outlined"
              isDisabled={banyak >= RUTE_MAKS || saving}
              onPress={tambahRute}
            >
              {t('downstream.form.rute.add')}
            </Button>
          }
        >
          <div data-field="rute" tabIndex={-1} className="flex flex-col gap-1 outline-none">
            <p className="typescale-body-medium text-on-surface-variant">
              {satuRute ? t('downstream.form.rute.single_help') : t('downstream.form.rute.help')}
            </p>
            {banyak >= RUTE_MAKS ? (
              <p className="typescale-body-small text-on-surface-variant">
                {t('downstream.form.rute.max_reached', { maks: RUTE_MAKS })}
              </p>
            ) : null}
            {errors.fields.rute ? (
              <p role="alert" className="typescale-body-small text-error">
                {err('rute').errorMessage}
              </p>
            ) : null}
          </div>

          {banyak >= 2 ? (
            <div data-field="strategi" className="flex max-w-md flex-col gap-1">
              <Select
                className={SELECT_FILL}
                label={t('downstream.form.strategi.label')}
                selectedKey={draft.strategi}
                isDisabled={saving}
                isInvalid={errors.fields.strategi !== undefined}
                onSelectionChange={(key) => {
                  const found = STRATEGI.find((v) => v === key);
                  if (found) setStrategi(found);
                }}
              >
                {STRATEGI.map((v) => (
                  <SelectItem key={v} id={v}>
                    {tDynamic(i18n, `downstream.form.strategi.${v}`)}
                  </SelectItem>
                ))}
              </Select>
              {errors.fields.strategi ? (
                <p className="typescale-body-small text-error">{err('strategi').errorMessage}</p>
              ) : null}
              <p className="typescale-body-small text-on-surface-variant">
                {tDynamic(i18n, `downstream.form.strategi.${draft.strategi}_help`)}
              </p>
            </div>
          ) : null}

          <ol className="flex flex-col gap-4" aria-label={t('downstream.form.group.rute')}>
            {draft.rute.map((rute, index) => {
              const nomor = index + 1;
              return (
                <li
                  key={rute.cid}
                  className="flex flex-col gap-4 rounded-medium border border-outline-variant p-4"
                >
                  <FieldGrid>
                    <div data-field={ruteKey(index, 'upstream_pool_id')}>
                      <Select
                        className={SELECT_FILL}
                        label={t('downstream.form.rute.account', { nomor })}
                        selectedKey={rute.upstream_pool_id === '' ? null : rute.upstream_pool_id}
                        isDisabled={saving}
                        aria-describedby={
                          errors.baris[index]?.upstream_pool_id
                            ? `${ruteKey(index, 'upstream_pool_id')}-galat`
                            : undefined
                        }
                        onSelectionChange={(key) => {
                          const found = upstreams.find((p) => p.upstream_pool_id === key);
                          if (found) {
                            setRute(index, { upstream_pool_id: found.upstream_pool_id }, [
                              'upstream_pool_id',
                            ]);
                            bersihkanGanda();
                          }
                        }}
                        placeholder={t('downstream.form.upstream_placeholder')}
                        isInvalid={errors.baris[index]?.upstream_pool_id !== undefined}
                      >
                        {upstreams.map((p) => (
                          <SelectItem
                            key={p.upstream_pool_id}
                            id={p.upstream_pool_id}
                            textValue={upstreamLabel(p)}
                          >
                            {upstreamLabel(p)}
                          </SelectItem>
                        ))}
                      </Select>
                      {errors.baris[index]?.upstream_pool_id ? (
                        <p
                          id={`${ruteKey(index, 'upstream_pool_id')}-galat`}
                          className="typescale-body-small text-error"
                        >
                          {rowErr(index, 'upstream_pool_id').errorMessage}
                        </p>
                      ) : null}
                    </div>
                    {tampil.prioritas ? (
                      <div data-field={ruteKey(index, 'prioritas_rute')}>
                        <TextField
                          label={t('downstream.form.rute.prioritas', { nomor })}
                          description={t('downstream.form.rute.prioritas_help')}
                          value={rute.prioritas_rute}
                          onChange={(v) =>
                            setRute(index, { prioritas_rute: v }, ['prioritas_rute'])
                          }
                          inputMode="numeric"
                          autoComplete="off"
                          isDisabled={saving}
                          {...rowErr(index, 'prioritas_rute')}
                        />
                      </div>
                    ) : null}
                    {tampil.bobot ? (
                      <div data-field={ruteKey(index, 'bobot')}>
                        <TextField
                          label={t('downstream.form.rute.bobot', { nomor })}
                          description={t('downstream.form.rute.bobot_help')}
                          value={rute.bobot}
                          onChange={(v) => setRute(index, { bobot: v }, ['bobot'])}
                          inputMode="numeric"
                          autoComplete="off"
                          isDisabled={saving}
                          {...rowErr(index, 'bobot')}
                        />
                      </div>
                    ) : null}
                  </FieldGrid>
                  {errors.baris[index]?.alokasi ? (
                    <p
                      data-field={ruteKey(index, 'alokasi')}
                      tabIndex={-1}
                      role="alert"
                      className="typescale-body-small text-error"
                    >
                      {rowErr(index, 'alokasi').errorMessage}
                    </p>
                  ) : null}
                  {errors.baris[index]?.boleh_pinjam ? (
                    <p
                      data-field={ruteKey(index, 'boleh_pinjam')}
                      tabIndex={-1}
                      role="alert"
                      className="typescale-body-small text-error"
                    >
                      {rowErr(index, 'boleh_pinjam').errorMessage}
                    </p>
                  ) : null}
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <Switch
                      isSelected={rute.aktif}
                      isDisabled={saving}
                      onChange={(v) => {
                        setRute(index, { aktif: v });
                        // "Minimal satu akun aktif" berlaku untuk seluruh daftar, bukan satu baris.
                        setErrors((e) => ({ ...e, fields: tanpa(e.fields, 'rute') }));
                      }}
                      aria-label={t('downstream.form.rute.aktif_aria', { nomor })}
                    >
                      {t('downstream.form.rute.aktif')}
                    </Switch>
                    {banyak > 1 ? (
                      <Button
                        variant="text"
                        destructive
                        isDisabled={saving}
                        onPress={() => hapusRute(index)}
                        aria-label={t('downstream.form.rute.remove_aria', { nomor })}
                      >
                        {t('downstream.form.rute.remove')}
                      </Button>
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ol>
        </SectionCard>

        <SectionCard title={t('downstream.form.group.alokasi')}>
          {satuRute && pertama ? (
            <>
              <FieldGrid>
                <div data-field="jenis">
                  <Select
                    className={SELECT_FILL}
                    label={t('downstream.form.alokasi.jenis')}
                    selectedKey={pertama.jenis}
                    isDisabled={saving}
                    isInvalid={errors.fields.jenis !== undefined}
                    onSelectionChange={(key) => {
                      const found = JENIS_ALOKASI.find((v) => v === key);
                      if (!found) return;
                      // Tanpa alokasi, kontrak mewajibkan boleh_pinjam true dan tanpa sifat.
                      setAlokasi(
                        found === 'none'
                          ? { jenis: found, sifat: null, nilai: '', boleh_pinjam: true }
                          : { jenis: found },
                        'jenis',
                      );
                    }}
                  >
                    {JENIS_ALOKASI.map((v) => (
                      <SelectItem key={v} id={v}>
                        {tDynamic(i18n, `downstream.form.alokasi.jenis_${v}`)}
                      </SelectItem>
                    ))}
                  </Select>
                  {errors.fields.jenis ? (
                    <p className="typescale-body-small text-error">{err('jenis').errorMessage}</p>
                  ) : null}
                </div>
                {beralokasi ? (
                  <>
                    <div data-field="nilai">
                      <TextField
                        label={
                          pertama.jenis === 'tetap'
                            ? t('downstream.form.alokasi.nilai_tetap')
                            : t('downstream.form.alokasi.nilai_persen')
                        }
                        value={pertama.nilai}
                        onChange={(v) => setAlokasi({ nilai: v }, 'nilai')}
                        inputMode="decimal"
                        autoComplete="off"
                        {...err('nilai')}
                      />
                    </div>
                    <div data-field="sifat">
                      <Select
                        className={SELECT_FILL}
                        label={t('downstream.form.alokasi.sifat')}
                        selectedKey={pertama.sifat}
                        placeholder={t('downstream.form.alokasi.sifat_placeholder')}
                        onSelectionChange={(key) => {
                          const found = SIFAT_ALOKASI.find((v) => v === key);
                          if (found) setAlokasi({ sifat: found }, 'sifat');
                        }}
                        isInvalid={errors.fields.sifat !== undefined}
                      >
                        {SIFAT_ALOKASI.map((v) => (
                          <SelectItem key={v} id={v}>
                            {tDynamic(i18n, `downstream.form.alokasi.sifat_${v}`)}
                          </SelectItem>
                        ))}
                      </Select>
                      {errors.fields.sifat ? (
                        <p className="typescale-body-small text-error">
                          {err('sifat').errorMessage}
                        </p>
                      ) : null}
                    </div>
                  </>
                ) : (
                  <p className="typescale-body-medium col-span-full text-on-surface-variant">
                    {t('downstream.form.alokasi.none_help')}
                  </p>
                )}
              </FieldGrid>
              {/* Saklar berlabel di sampingnya, jadi di luar grid field (L4: label di atas field). */}
              {beralokasi ? (
                <div data-field="boleh_pinjam">
                  <Switch
                    isSelected={pertama.boleh_pinjam}
                    onChange={(v) => setAlokasi({ boleh_pinjam: v }, 'boleh_pinjam')}
                  >
                    {t('downstream.form.alokasi.boleh_pinjam')}
                  </Switch>
                  {errors.fields.boleh_pinjam ? (
                    <p className="typescale-body-small text-error">
                      {err('boleh_pinjam').errorMessage}
                    </p>
                  ) : null}
                </div>
              ) : null}
            </>
          ) : (
            <div className="flex flex-col gap-3">
              <p className="typescale-body-medium text-on-surface-variant">
                {t('downstream.form.alokasi.multi_help')}
              </p>
              {beralokasi ? (
                <InlineAlert tone="warning">
                  {t('downstream.form.alokasi.multi_removed')}
                </InlineAlert>
              ) : null}
            </div>
          )}
        </SectionCard>

        {mode === 'update' ? (
          <SectionCard title={t('downstream.form.reason.heading')}>
            <div data-field="alasan">
              <TextArea
                label={t('downstream.form.reason.label')}
                description={t('downstream.form.reason.help', {
                  jumlah: draft.alasan.trim().length,
                  batas: ALASAN_MAKS,
                })}
                value={draft.alasan}
                onChange={setAlasan}
                autoComplete="off"
                rows={3}
                {...err('alasan')}
              />
            </div>
          </SectionCard>
        ) : null}

        <div className="flex flex-wrap justify-end gap-2">
          <LinkButton href="/downstream" variant="text">
            {t('common.action.cancel')}
          </LinkButton>
          <Button type="submit" isDisabled={saving}>
            {saving
              ? t('provider.form.saving')
              : mode === 'update'
                ? t('downstream.form.save_edit')
                : t('downstream.form.save_new')}
          </Button>
        </div>
      </form>
      <SnackbarRegion queue={snackbar.queue} />
    </section>
  );
}

export interface DownstreamFormScreenProps {
  client?: ApiClient;
  /** `undefined` = downstream pool baru (`/downstream/baru`). */
  poolId?: string;
}

/** S07 form downstream pool: buat baru atau sunting konfigurasi saat ini (ARC-102, ADR-0014). */
export function DownstreamFormScreen({ client = api, poolId }: DownstreamFormScreenProps) {
  const { t } = useTranslation();
  const role = useRole();
  const allowed = role === null || role === 'platform_admin';
  const editing = poolId !== undefined;
  const upstreams = useQuery<UpstreamPool[]>(
    (signal) => client.upstreamPools({ signal }),
    'upstream',
    { enabled: allowed },
  );
  const providers = useQuery<Provider[]>(
    (signal) => client.listProviders({ signal }),
    'providers',
    {
      enabled: allowed,
    },
  );
  const pool = useQuery<DownstreamPool>(
    (signal) => client.getDownstreamPool(poolId ?? '', { signal }),
    `downstream:${poolId ?? ''}`,
    { enabled: allowed && editing },
  );

  if (!allowed) return <Forbidden />;
  const failed = upstreams.status === 'error' ? upstreams : pool.status === 'error' ? pool : null;
  if (failed) {
    return (
      <section className="flex flex-col gap-6">
        <PageHeader title={t('downstream.page.title')} />
        <QueryError error={failed.error} onRetry={failed.reload} />
      </section>
    );
  }
  // Daftar provider hanya memberi nama pada pilihan upstream; gagal membacanya tidak menghalangi form.
  if (
    upstreams.status === 'loading' ||
    providers.status === 'loading' ||
    (editing && pool.status === 'loading')
  ) {
    return <LoadingState label={t('common.state.loading')} />;
  }
  const names = new Map(
    (providers.status === 'success' ? providers.data : []).map((p) => [p.provider_id, p.nama]),
  );
  return (
    <DownstreamForm
      key={poolId ?? 'baru'}
      client={client}
      upstreams={upstreams.data ?? []}
      providerNames={names}
      initial={editing && pool.status === 'success' ? pool.data : null}
    />
  );
}
