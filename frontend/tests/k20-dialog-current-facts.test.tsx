import { describe, expect, it, vi } from 'vitest';
import { screen, within } from '@testing-library/react';
import type { ApiClient, PratinjauK20 } from '../src/api/client';
import { NonaktifkanDialog } from '../src/features/pool/NonaktifkanDialog';
import { createI18n, loadLanguage } from '../src/i18n/i18n';
import { renderWithI18n } from './render';

/**
 * Fakta dialog nonaktifkan per jenis entitas.
 *
 * SOURCE CONFLICT (the owner has not formally chosen; the shipped backend follows the ADR):
 * - PRD v0.3.1, decision K-20: when a client, credential, endpoint, pool or provider is deactivated,
 *   the requests still waiting in its queue ARE cancelled (status `cancelled`, reason recorded).
 * - ADR-0001 section 3a.10, decision EN-04: for UPSTREAM pools, requests not yet dispatched are NOT
 *   cancelled; they stay `queued` until an active upstream exists or the TTL expires (`expired`).
 * A live run proved the backend does the ADR thing for upstream pools: deactivating the last active
 * upstream pool leaves the waiting requests `queued` (preview 0 and 0), the client can still cancel
 * them, and they finish normally once another upstream is active. So the UPSTREAM POOL dialog renders
 * the ADR wording (`risk.upstream.*`) and must never say queued requests "akan dibatalkan". The other
 * kinds keep the K-20 wording, which `fn_nonaktifkan_entitas` makes true for them.
 */
const PREVIEW: PratinjauK20 = {
  akan_cancelled: 7,
  akan_failed: 3,
  dihitung_pada: '2026-11-03T07:30:00.000Z',
  dipakai_oleh_downstream_pool_count: 2,
  upstream_aktif_terakhir_untuk: [{ downstream_pool_id: 'd1', nama: 'pool-hilir-contoh' }],
};
const noop = () => undefined;

async function openPool(lang: 'id' | 'en' = 'id') {
  const instance = createI18n({ throwOnMissingKey: true, lng: lang });
  if (lang !== 'id') await loadLanguage(instance, lang);
  renderWithI18n(
    <NonaktifkanDialog
      title="x"
      tujuan="provider-contoh-a"
      loadPreview={() => Promise.resolve(PREVIEW)}
      onConfirm={vi.fn()}
      onClose={noop}
      onDone={noop}
    />,
    { instance },
  );
  return within(await screen.findByRole('dialog'));
}

describe('downstream pool dialog (no `kind`): K-20 wording, pinned', () => {
  it('id: queued requests are cancelled with reason pool nonaktif, not quota-using, sent ones unchanged', async () => {
    const d = await openPool();
    expect(await d.findByText('7 request')).toBeVisible();
    expect(
      d.getByText(
        'yang masih mengantre akan dibatalkan dengan alasan "pool nonaktif". Request tidak akan dikirim ke provider-contoh-a dan tidak memakai kuota.',
      ),
    ).toBeVisible();
    expect(
      d.getByText(/^Request yang sudah dikirim ke provider-contoh-a tidak berubah\./),
    ).toBeVisible();
    // The sentence used to end "satu kali" (sent once), which is false: the sender retries 408, 429,
    // 5xx and network failures (core/src/webhook/retry.rs). Only that retry sentence changed.
    expect(
      d.getByText(/\(cancelled\)\. PoolRouter mengulang pengiriman untuk kegagalan sementara\.$/),
    ).toBeVisible();
    expect(d.getByText('3 request yang menunggu retry akan digagalkan.')).toBeVisible();
    expect(d.getByText('Dipakai oleh 2 downstream pool.')).toBeVisible();
    expect(d.getByText('pool-hilir-contoh')).toBeVisible();
    // Not worded: the ADR-0001 3a.10 sentence that unrouted requests are NOT cancelled.
    expect(d.queryByText(/belum diteruskan tidak dibatalkan/)).toBeNull();
  });

  it('en: same facts', async () => {
    const d = await openPool('en');
    expect(await d.findByText('7 requests')).toBeVisible();
    expect(d.getByText(/will be cancelled with the reason "pool inactive"/)).toBeVisible();
    expect(d.getByText('3 requests waiting for retry will be failed.')).toBeVisible();
    expect(d.queryByText(/have not been routed are not cancelled/)).toBeNull();
  });
});

describe('endpoint dialog: current facts', () => {
  it('lists cancelled and failed counts from the preview', async () => {
    const { EndpointListScreen } = await import('../src/features/endpoint/EndpointListScreen');
    const { RoleProvider } = await import('../src/features/common/RoleContext');
    const { default: userEvent } = await import('@testing-library/user-event');
    const endpoint = {
      endpoint_id: 'e1',
      nama: 'Verifikasi NIK MPM',
      provider_id: 'p1',
      downstream_pool_id: 'd1',
      aktif: true,
      endpoint_config_version: 1,
      metadata_fields: [],
      parameter_literal: {},
      log_mode: 'metadata_only',
      config_schema_version: 1,
    };
    const client = {
      listEndpoints: vi.fn().mockResolvedValue([endpoint]),
      listProviders: vi.fn().mockResolvedValue([{ provider_id: 'p1', nama: 'prov' }]),
      listDownstreamPools: vi.fn().mockResolvedValue([{ downstream_pool_id: 'd1', nama: 'pool' }]),
      pratinjauNonaktifkanEndpoint: vi.fn().mockResolvedValue(PREVIEW),
    } as unknown as ApiClient;
    renderWithI18n(
      <RoleProvider current="platform_admin">
        <EndpointListScreen client={client} />
      </RoleProvider>,
    );
    await userEvent.click(
      await screen.findByRole('button', { name: 'Nonaktifkan endpoint Verifikasi NIK MPM' }),
    );
    const d = within(await screen.findByRole('dialog'));
    expect(
      await d.findByText(/akan dibatalkan atau digagalkan\. Pratinjau di bawah dihitung/),
    ).toBeVisible();
    expect(d.getByText('7 request akan dibatalkan.')).toBeVisible();
    expect(d.getByText('3 request akan digagalkan.')).toBeVisible();
  });
});

async function openUpstream(preview: PratinjauK20, lang: 'id' | 'en' = 'id') {
  const instance = createI18n({ throwOnMissingKey: true, lng: lang });
  if (lang !== 'id') await loadLanguage(instance, lang);
  renderWithI18n(
    <NonaktifkanDialog
      kind="upstream"
      title="x"
      tujuan="provider-contoh-a"
      loadPreview={() => Promise.resolve(preview)}
      onConfirm={vi.fn()}
      onClose={noop}
      onDone={noop}
    />,
    { instance },
  );
  return within(await screen.findByRole('dialog'));
}

describe('upstream pool dialog: ADR-0001 3a.10 (EN-04) wording', () => {
  it('id: only requests already routed to this pool stop; unrouted ones are not cancelled', async () => {
    const d = await openUpstream(PREVIEW);
    expect(
      await d.findByText(
        /7 request yang sudah diteruskan ke pool ini tetapi belum dicoba akan dibatalkan/,
      ),
    ).toBeVisible();
    expect(d.getByText(/Request yang belum diteruskan tidak dibatalkan\./)).toBeVisible();
    expect(d.getByText('Dipakai oleh 2 downstream pool.')).toBeVisible();
    expect(
      d.getByText(/Paling lambat 30 detik setelah Anda mengonfirmasi, request baru/),
    ).toBeVisible();
    expect(
      d.getByText(/Dalam 30 detik itu, request sync yang sudah diterima masih bisa diproses/),
    ).toBeVisible();
  });

  it('id: the false K-20 sentences are NOT rendered for an upstream pool', async () => {
    const d = await openUpstream(PREVIEW);
    await d.findByText(/Request yang belum diteruskan tidak dibatalkan/);
    expect(d.queryByText(/yang masih mengantre akan dibatalkan/)).toBeNull();
    expect(d.queryByText(/alasan "pool nonaktif"/)).toBeNull();
    // Same sentence as above (webhook retry wording): the false K-20 line must not render here.
    expect(d.queryByText(/\(cancelled\)\. PoolRouter mengulang/)).toBeNull();
    expect(d.queryByText(/Dibatalkan/)).toBeNull();
  });

  it('id: the last active upstream warning says waiting requests stay queued and names the way to stop them', async () => {
    const d = await openUpstream(PREVIEW);
    expect(
      await d.findByText(/upstream pool aktif terakhir untuk minimal satu downstream pool/),
    ).toBeVisible();
    expect(
      d.getByText(/Request menunggu yang belum diteruskan ke pool ini tidak dibatalkan/),
    ).toBeVisible();
    expect(
      d.getByText('Untuk menghentikan request yang menunggu, nonaktifkan downstream pool.'),
    ).toBeVisible();
    expect(d.getByText('pool-hilir-contoh')).toBeVisible();
  });

  it('id: preview 0 and 0 says nothing was routed instead of promising a cancellation', async () => {
    const d = await openUpstream({
      ...PREVIEW,
      akan_cancelled: 0,
      akan_failed: 0,
      upstream_aktif_terakhir_untuk: [{ downstream_pool_id: 'd1', nama: 'pool-hilir-contoh' }],
    });
    expect(
      await d.findByText('Tidak ada request yang sudah diteruskan ke pool ini.'),
    ).toBeVisible();
    expect(d.queryByText(/akan dibatalkan/)).toBeNull();
  });

  it('id: a pool no downstream pool uses says no new request is affected', async () => {
    const d = await openUpstream({
      ...PREVIEW,
      akan_cancelled: 0,
      akan_failed: 0,
      dipakai_oleh_downstream_pool_count: 0,
      upstream_aktif_terakhir_untuk: null,
    });
    expect(await d.findByText(/tidak dipakai downstream pool mana pun/)).toBeVisible();
    expect(
      d.queryByText(
        /Request baru dari downstream pool yang memakai pool ini tidak lagi diteruskan/,
      ),
    ).toBeNull();
  });

  it('en: same ADR wording and no false sentence', async () => {
    const d = await openUpstream(PREVIEW, 'en');
    expect(
      await d.findByText(/Requests that have not been routed are not cancelled\./),
    ).toBeVisible();
    expect(d.queryByText(/still queued will be cancelled/)).toBeNull();
    expect(d.queryByText(/pool inactive/)).toBeNull();
  });
});

describe('provider dialog: risk.provider facts', () => {
  async function openProvider(preview: PratinjauK20) {
    renderWithI18n(
      <NonaktifkanDialog
        kind="provider"
        title="Nonaktifkan provider?"
        loadPreview={() => Promise.resolve(preview)}
        onConfirm={vi.fn()}
        onClose={noop}
        onDone={noop}
      />,
    );
    return within(await screen.findByRole('dialog'));
  }

  it('covers every upstream pool of the provider, leaves pool status alone and says the route recovers', async () => {
    const d = await openProvider({ ...PREVIEW, upstream_aktif_terakhir_untuk: null });
    expect(
      await d.findByText(
        /Semua request yang menunggu di setiap upstream pool yang memakai provider ini/,
      ),
    ).toBeVisible();
    expect(d.getByText(/Status aktif pool tidak berubah\./)).toBeVisible();
    expect(d.getByText('Rute langsung pulih begitu provider diaktifkan lagi.')).toBeVisible();
    expect(
      d.getByText(/Request baru yang memakai provider ini ditolak dengan kode 503\./),
    ).toBeVisible();
    expect(d.getByText(/7 request menunggu akan dibatalkan \(cancelled\)/)).toBeVisible();
    expect(
      d.getByText(/3 request yang menunggu percobaan ulang akan ditandai gagal/),
    ).toBeVisible();
    expect(d.getByRole('button', { name: 'Nonaktifkan provider' })).toBeVisible();
  });
});

describe('upstream pool dialog: requests moved to another account (ADR-0014 D14)', () => {
  const DIPINDAH: PratinjauK20 = {
    ...PREVIEW,
    akan_dipindah: 4,
    upstream_aktif_terakhir_untuk: null,
  };

  it('id: states the moved number and that the requests are not cancelled', async () => {
    const d = await openUpstream(DIPINDAH);
    expect(
      await d.findByText(
        '4 request yang sudah diteruskan ke pool ini atau menunggu di sana akan dipindah ke akun aktif lain pada downstream pool yang sama. Request ini tidak dibatalkan dan tetap diproses.',
      ),
    ).toBeVisible();
    // The existing counts stay beside it.
    expect(d.getByText(/7 request yang sudah diteruskan ke pool ini/)).toBeVisible();
  });

  it('en: same facts, singular and plural', async () => {
    const d = await openUpstream(DIPINDAH, 'en');
    expect(
      await d.findByText(
        /^4 requests that have been routed to this pool or are waiting there will move to another active account/,
      ),
    ).toBeVisible();
  });

  it('only the moved line counts: no "nothing routed" sentence, no extra line when 0', async () => {
    const only = await openUpstream({
      ...PREVIEW,
      akan_cancelled: 0,
      akan_failed: 0,
      akan_dipindah: 1,
      upstream_aktif_terakhir_untuk: null,
    });
    expect(
      await only.findByText(
        /^1 request yang sudah diteruskan ke pool ini atau menunggu di sana akan dipindah/,
      ),
    ).toBeVisible();
    expect(only.queryByText('Tidak ada request yang sudah diteruskan ke pool ini.')).toBeNull();
  });

  it('keeps the old wording when akan_dipindah is missing or 0', async () => {
    const d = await openUpstream({ ...PREVIEW, akan_dipindah: 0 });
    await d.findByText(/7 request yang sudah diteruskan ke pool ini/);
    expect(d.queryByText(/akan dipindah ke akun aktif lain/)).toBeNull();
  });

  it('scope and timing sentences no longer say requests are only stopped when some are moved', async () => {
    const d = await openUpstream(DIPINDAH);
    await d.findByText(/akan dipindah ke akun aktif lain/);
    // The scope sentence names the move next to cancelled and failed.
    expect(d.getByText(/dibatalkan, digagalkan, atau dipindah ke akun aktif lain/)).toBeVisible();
    expect(d.queryByText(/yang dihentikan, sesuai angka/)).toBeNull();
    // The timing sentence limits the stop to pools without another active account.
    expect(
      d.getByText(/tidak punya akun aktif lain di downstream pool-nya dihentikan/),
    ).toBeVisible();
    expect(
      d.getByText(/masih punya akun aktif lain, request itu dipindah ke akun tersebut/),
    ).toBeVisible();
  });

  it('en: scope and timing sentences mention the move', async () => {
    const d = await openUpstream(DIPINDAH, 'en');
    await d.findByText(/will move to another active account/);
    expect(d.getByText(/cancelled, failed, or moved to another active account/)).toBeVisible();
    expect(d.getByText(/have no other active account in their downstream pool/)).toBeVisible();
  });
});
