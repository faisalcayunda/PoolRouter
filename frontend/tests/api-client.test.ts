import { describe, expect, it, vi } from 'vitest';
import { ApiError, createApiClient } from '../src/api/client';

function jsonResponse(body: unknown, status = 200, headers: Record<string, string> = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...headers },
  });
}

function client(fetchImpl: ReturnType<typeof vi.fn>) {
  return createApiClient({ fetch: fetchImpl as never });
}

/** Read the recorded request (openapi-fetch passes a `Request`) as URL path + init-like view. */
function firstCall(fetchImpl: ReturnType<typeof vi.fn>): [string, RequestInit] {
  const request = fetchImpl.mock.calls[0]?.[0] as Request | undefined;
  if (!request) throw new Error('fetch was not called');
  return [
    new URL(request.url).pathname,
    {
      method: request.method,
      headers: request.headers,
      cache: request.cache,
      credentials: request.credentials,
    },
  ];
}

/** JSON body of the recorded request; openapi-fetch serialises it into the Request stream. */
async function requestJson(fetchImpl: ReturnType<typeof vi.fn>): Promise<unknown> {
  const request = fetchImpl.mock.calls[0]?.[0] as Request | undefined;
  if (!request) throw new Error('fetch was not called');
  return request.clone().json();
}

describe('admin API client', () => {
  it('POSTs the log search so filters never reach the access log', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ baris: [] }));
    await client(fetchImpl).cariLog({
      dari: '2026-11-02T00:00:00+07:00',
      sampai: '2026-11-03T00:00:00+07:00',
    });

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/log/cari');
    expect(url).not.toContain('?');
    expect(init.method).toBe('POST');
    const body = (await requestJson(fetchImpl)) as { dari: string; sampai: string };
    expect(body.dari).toBe('2026-11-02T00:00:00+07:00');
  });

  it('sends the session cookie and asks intermediaries not to cache (R-16)', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ baris: [] }));
    await client(fetchImpl).cariLog({ dari: 'a', sampai: 'b' });

    const [, init] = firstCall(fetchImpl);
    expect(init.credentials).toBe('include');
    expect(init.cache).toBe('no-store');
    expect(new Headers(init.headers).get('Cache-Control')).toBe('no-store');
  });

  it('opens a payload with no-store and the reason in a header (section 18.3)', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(
        jsonResponse({ input: {}, metadata: {}, hasil: {} }, 200, { 'Cache-Control': 'no-store' }),
      );
    await client(fetchImpl).bukaPayload(
      { kode_transaksi: 'TRX-2026-0042', alasan: 'Tindak lanjut aduan W-2026-09' },
      { alasan: 'Tindak lanjut aduan W-2026-09' },
    );

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/auditor/payload');
    expect(url).not.toContain('TRX-2026-0042');
    expect(url).not.toContain('Tindak');
    expect(init.method).toBe('POST');
    // The payload must never be reused from a cache, by us or by an intermediary.
    expect(init.cache).toBe('no-store');
    expect(new Headers(init.headers).get('Cache-Control')).toBe('no-store');
    expect(new Headers(init.headers).get('X-Alasan')).toBe('Tindak lanjut aduan W-2026-09');
  });

  it('fails a payload response that omits Cache-Control: no-store (R-16)', async () => {
    // The request asks for `no-store`, but the contract is only kept if the *response* says it
    // too: a caching intermediary that ignores the request header would otherwise store the
    // payload. An answer without it is a contract breach and must reject, not resolve.
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(
        jsonResponse({ input: { nik: '3175000000000001' }, metadata: {}, hasil: {} }),
      );

    await expect(
      client(fetchImpl).bukaPayload(
        { kode_transaksi: 'TRX-2026-0042', alasan: 'Tindak lanjut aduan W-2026-09' },
        { alasan: 'Tindak lanjut aduan W-2026-09' },
      ),
    ).rejects.toSatisfy(
      (error: unknown) => error instanceof ApiError && error.code === 'payload_not_no_store',
    );
  });

  it('accepts a payload response that states no-store', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(
        jsonResponse(
          { input: { nik: '3175000000000001' }, metadata: {}, hasil: { status: 'ok' } },
          200,
          { 'Cache-Control': 'no-store' },
        ),
      );

    const view = await client(fetchImpl).bukaPayload(
      { kode_transaksi: 'TRX-2026-0042', alasan: 'Tindak lanjut aduan W-2026-09' },
      { alasan: 'Tindak lanjut aduan W-2026-09' },
    );
    expect(view.hasil).toEqual({ status: 'ok' });
  });

  it('carries the auditor reason in a header, never in the URL', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ baris: [] }));
    await client(fetchImpl).cariLogNik(
      { nik: '3175000000000001', dari: 'a', sampai: 'b', alasan: 'Audit aduan W-2026-07' },
      { alasan: 'Audit aduan W-2026-07' },
    );

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/auditor/log/cari-nik');
    expect(url).not.toContain('3175');
    expect(url).not.toContain('Audit');
    expect(new Headers(init.headers).get('X-Alasan')).toBe('Audit aduan W-2026-07');
  });

  it('surfaces the server problem code so screens can pick catalog copy', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(jsonResponse({ status: 403, code: 'nik_search_forbidden' }, 403));

    await expect(client(fetchImpl).cariLog({ dari: 'a', sampai: 'b' })).rejects.toMatchObject({
      status: 403,
      code: 'nik_search_forbidden',
    });
  });

  it('falls back to a synthetic code when the body is not a problem detail', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(new Response('<html>', { status: 502 }));

    await expect(client(fetchImpl).kuota()).rejects.toSatisfy(
      (error: unknown) => error instanceof ApiError && error.code === 'http_502',
    );
  });

  it('reads the export filename and digest from the response headers', async () => {
    const headers = new Headers({ 'Content-Type': 'text/csv' });
    headers.set('Content-Disposition', "attachment; filename*=UTF-8''ekspor-log-nik.csv");
    headers.set('Repr-Digest', 'sha-256=:abc123:');
    // jsdom's Response only reads string bodies into `blob()`; real responses stream bytes, so a
    // string keeps the test honest about what the client parses.
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(new Response('nik,kode\n', { status: 200, headers }));

    const file = await client(fetchImpl).eksporLog({
      nik: '3175000000000001',
      dari: 'a',
      sampai: 'b',
      alasan: 'Ekspor audit Q4 2026',
    });

    expect(file.filename).toBe('ekspor-log-nik.csv');
    expect(file.digest).toBe(':abc123:');
    expect(await file.blob.text()).toContain('nik,kode');
  });

  it('keeps the JSON body readable: an oversized export arrives as a 422 code, not a file', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(jsonResponse({ status: 422, code: 'export_too_large' }, 422));

    await expect(
      client(fetchImpl).eksporLog({ nik: '1', dari: 'a', sampai: 'b', alasan: 'x' }),
    ).rejects.toMatchObject({ status: 422, code: 'export_too_large' });
  });
  it('returns the next MFA step from a 200 login and null from a 204', async () => {
    const mfa = vi.fn().mockResolvedValue(jsonResponse({ langkah: 'mfa' }));
    await expect(client(mfa).login({ username: 'a', password: 'b' })).resolves.toBe('mfa');

    const biasa = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    await expect(client(biasa).login({ username: 'a', password: 'b' })).resolves.toBeNull();
  });

  it('POSTs each MFA call to its own path with the contract body', async () => {
    const verif = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    await client(verif).verifikasiMfa({ kode: '123456' });
    expect(firstCall(verif)[0]).toBe('/admin/v1/auth/mfa');
    expect(await requestJson(verif)).toEqual({ kode: '123456' });

    const daftar = vi.fn().mockResolvedValue(
      jsonResponse({
        otpauth_uri: 'otpauth://x',
        rahasia_base32: 'AAAA',
        kedaluwarsa_at: '2026-11-03T09:10:00Z',
      }),
    );
    await expect(
      client(daftar).mulaiDaftarMfaMandiri({ password: 'contoh' }),
    ).resolves.toMatchObject({
      rahasia_base32: 'AAAA',
    });
    expect(firstCall(daftar)[0]).toBe('/admin/v1/auth/me/mfa/daftar');
    expect(await requestJson(daftar)).toEqual({ password: 'contoh' });

    const konfirmasi = vi.fn().mockResolvedValue(jsonResponse({ kode_pemulihan: ['CONTOHPM00'] }));
    await expect(
      client(konfirmasi).konfirmasiDaftarMfaMandiri({ kode_totp: '123456' }),
    ).resolves.toEqual({ kode_pemulihan: ['CONTOHPM00'] });
    expect(firstCall(konfirmasi)[0]).toBe('/admin/v1/auth/me/mfa/daftar/konfirmasi');

    const nonaktif = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    await client(nonaktif).nonaktifkanMfaMandiri({
      password: 'contoh',
      kode_pemulihan: 'CONTOHPM00',
    });
    expect(firstCall(nonaktif)[0]).toBe('/admin/v1/auth/me/mfa/nonaktifkan');
    expect(await requestJson(nonaktif)).toEqual({
      password: 'contoh',
      kode_pemulihan: 'CONTOHPM00',
    });

    const ganti = vi.fn().mockResolvedValue(jsonResponse({ kode_pemulihan: ['CONTOHPM01'] }));
    await client(ganti).gantiKodePemulihan({ password: 'contoh', kode: '123456' });
    expect(firstCall(ganti)[0]).toBe('/admin/v1/auth/me/mfa/kode-pemulihan');

    const segar = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    await client(segar).verifikasiMfaSesi({ kode: '123456' });
    expect(firstCall(segar)[0]).toBe('/admin/v1/auth/me/mfa/verifikasi');
  });

  it('reads the public login methods from GET /auth/metode', async () => {
    const metode = vi.fn().mockResolvedValue(jsonResponse({ sso: false, password: 'semua' }));
    await expect(client(metode).getMetodeAuth()).resolves.toEqual({
      sso: false,
      password: 'semua',
    });
    expect(firstCall(metode)[0]).toBe('/admin/v1/auth/metode');
  });

  it('carries Retry-After from a throttled login as whole seconds', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(
        jsonResponse({ status: 429, code: 'login_rate_limited' }, 429, { 'Retry-After': '37' }),
      );

    await expect(
      createApiClient({ fetch: fetchImpl as never }).login({ username: 'a', password: 'b' }),
    ).rejects.toMatchObject({ status: 429, code: 'login_rate_limited', retryAfterDetik: 37 });
  });

  it('reads an HTTP-date Retry-After and leaves it null when the header is absent', async () => {
    const sampai = new Date(Date.now() + 40_000).toUTCString();
    const bertanggal = vi
      .fn()
      .mockResolvedValue(
        jsonResponse({ status: 429, code: 'login_rate_limited' }, 429, { 'Retry-After': sampai }),
      );
    const polos = vi
      .fn()
      .mockResolvedValue(jsonResponse({ status: 429, code: 'login_rate_limited' }, 429));

    const errTanggal = await createApiClient({ fetch: bertanggal as never })
      .login({ username: 'a', password: 'b' })
      .catch((error: unknown) => error as ApiError);
    expect(errTanggal).toMatchObject({ status: 429 });
    expect((errTanggal as ApiError).retryAfterDetik).toBeGreaterThan(30);

    await expect(
      createApiClient({ fetch: polos as never }).login({ username: 'a', password: 'b' }),
    ).rejects.toMatchObject({ status: 429, retryAfterDetik: null });
  });
});

describe('admin API client: secret (ARC-101)', () => {
  it('PUTs the secret value in the body, never in the URL', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
    await client(fetchImpl).putSecret('NAMA_UJI', 'nilai-uji-xq');

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/secrets/NAMA_UJI');
    expect(url).not.toContain('nilai-uji-xq');
    expect(init.method).toBe('PUT');
    expect(await requestJson(fetchImpl)).toEqual({ nilai: 'nilai-uji-xq' });
  });

  it('keeps the 409 secret_dipakai detail for the blocked-delete message', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(
      jsonResponse(
        {
          type: 'x',
          title: 'Secret masih dipakai',
          status: 409,
          code: 'secret_in_use',
          detail: 'Masih dipakai 1 provider aktif.',
        },
        409,
      ),
    );

    const error = await client(fetchImpl)
      .deleteSecret('USER_ID')
      .catch((e: unknown) => e as ApiError);
    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/secrets/USER_ID');
    expect(init.method).toBe('DELETE');
    expect(error).toMatchObject({ status: 409, code: 'secret_in_use' });
    expect((error as ApiError).problem?.detail).toBe('Masih dipakai 1 provider aktif.');
  });

  it('PUTs the whole endpoint config to the endpoint id', async () => {
    const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ endpoint_config_version: 2 }));
    const body = {
      provider_id: '00000000-0000-4000-8000-0000000000a1',
      downstream_pool_id: '00000000-0000-4000-8000-0000000000b1',
      parameter_literal: { TRESHOLD: '90' },
      log_mode: 'metadata_only' as const,
      metadata_fields: [],
      config_schema_version: 1,
      alasan: 'Perbaikan kontrak metadata.',
    };
    await client(fetchImpl).updateEndpoint('00000000-0000-4000-8000-0000000000c1', body);

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/endpoints/00000000-0000-4000-8000-0000000000c1');
    expect(init.method).toBe('PUT');
    expect(await requestJson(fetchImpl)).toEqual(body);
  });

  it('sends the K-20 reason when deactivating an endpoint, never in the URL', async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(
        jsonResponse({ jumlah_cancelled: 1, jumlah_failed: 0, dilakukan_pada: 'x' }),
      );
    await client(fetchImpl).nonaktifkanEndpoint(
      '00000000-0000-4000-8000-0000000000c1',
      'Kontrak client berakhir.',
    );

    const [url, init] = firstCall(fetchImpl);
    expect(url).toBe('/admin/v1/endpoints/00000000-0000-4000-8000-0000000000c1/nonaktifkan');
    expect(url).not.toContain('Kontrak');
    expect(init.method).toBe('POST');
    expect(await requestJson(fetchImpl)).toEqual({ alasan: 'Kontrak client berakhir.' });
  });

  describe('dashboard and alert thresholds', () => {
    it('GETs the dashboard with the rentang query, always explicit', async () => {
      const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ upstream_pools: [] }));
      await client(fetchImpl).getDashboard('24h');
      const request = fetchImpl.mock.calls[0]?.[0] as Request;
      const url = new URL(request.url);
      expect(url.pathname).toBe('/admin/v1/dashboard');
      expect(url.searchParams.get('rentang')).toBe('24h');
      expect(request.method).toBe('GET');
    });

    it('keeps the Retry-After seconds of a 503 on the ApiError', async () => {
      const fetchImpl = vi.fn().mockResolvedValue(
        jsonResponse({ code: 'service_unavailable', status: 503 }, 503, {
          'Retry-After': '5',
        }),
      );
      const error = await client(fetchImpl)
        .getDashboard('1h')
        .catch((e: unknown) => e);
      expect(error).toBeInstanceOf(ApiError);
      expect((error as ApiError).status).toBe(503);
      expect((error as ApiError).retryAfterDetik).toBe(5);
    });

    it('lists thresholds with GET and PUTs {nilai, alasan} to the name path', async () => {
      const list = vi.fn().mockResolvedValue(jsonResponse([]));
      await client(list).listAlertThresholds();
      expect(firstCall(list)[0]).toBe('/admin/v1/alert/ambang');
      const put = vi.fn().mockResolvedValue(jsonResponse({ nama: 'dlq_pesan' }));
      await client(put).updateAlertThreshold('dlq_pesan', {
        nilai: 5,
        alasan: 'Menyesuaikan kapasitas',
      });
      const [url, init] = firstCall(put);
      expect(url).toBe('/admin/v1/alert/ambang/dlq_pesan');
      expect(init.method).toBe('PUT');
      expect(await requestJson(put)).toEqual({ nilai: 5, alasan: 'Menyesuaikan kapasitas' });
    });
  });

  describe('webhook allowlist', () => {
    it('lists entries with GET and no query', async () => {
      const fetchImpl = vi
        .fn()
        .mockResolvedValue(jsonResponse([{ domain: 'a.example.go.id', aktif: true }]));
      const rows = await client(fetchImpl).listWebhookAllowlist();
      const [url, init] = firstCall(fetchImpl);
      expect(url).toBe('/admin/v1/webhook-allowlist');
      expect(init.method).toBe('GET');
      expect(rows).toEqual([{ domain: 'a.example.go.id', aktif: true }]);
    });

    it('PUTs {aktif} to the domain path and sends no reason header', async () => {
      const fetchImpl = vi
        .fn()
        .mockResolvedValue(jsonResponse({ domain: 'a.example.go.id', aktif: false }));
      await client(fetchImpl).putWebhookAllowlistEntry('a.example.go.id', { aktif: false });
      const [url, init] = firstCall(fetchImpl);
      expect(url).toBe('/admin/v1/webhook-allowlist/a.example.go.id');
      expect(init.method).toBe('PUT');
      expect(new Headers(init.headers).has('X-Alasan')).toBe(false);
      expect(await requestJson(fetchImpl)).toEqual({ aktif: false });
    });

    it('DELETEs the domain path (204, no body)', async () => {
      const fetchImpl = vi.fn().mockResolvedValue(new Response(null, { status: 204 }));
      await client(fetchImpl).deleteWebhookAllowlistEntry('a.example.go.id');
      const [url, init] = firstCall(fetchImpl);
      expect(url).toBe('/admin/v1/webhook-allowlist/a.example.go.id');
      expect(init.method).toBe('DELETE');
    });

    it.each([
      ['a slash', 'a/b', '/admin/v1/webhook-allowlist/a%2Fb'],
      ['a space', 'a b', '/admin/v1/webhook-allowlist/a%20b'],
      ['a percent', 'a%b', '/admin/v1/webhook-allowlist/a%25b'],
      ['a question mark', 'a?b', '/admin/v1/webhook-allowlist/a%3Fb'],
    ])('encodes %s in the path parameter exactly once', async (_label, domain, expected) => {
      const fetchImpl = vi.fn().mockResolvedValue(jsonResponse({ domain, aktif: true }));
      await client(fetchImpl).putWebhookAllowlistEntry(domain, { aktif: true });
      const request = fetchImpl.mock.calls[0]?.[0] as Request;
      expect(new URL(request.url).pathname).toBe(expected);
    });

    it('turns a 422 into an ApiError that keeps errors[]', async () => {
      const fetchImpl = vi.fn().mockResolvedValue(
        jsonResponse(
          {
            code: 'validation_error',
            errors: [
              {
                loc: ['domain'],
                type: 'string_pattern_mismatch',
                msg: 'domain: string_pattern_mismatch',
              },
            ],
          },
          422,
        ),
      );
      const error = await client(fetchImpl)
        .putWebhookAllowlistEntry('1.2.3.4', { aktif: true })
        .catch((e: unknown) => e);
      expect(error).toBeInstanceOf(ApiError);
      expect((error as ApiError).problem?.errors?.[0]?.loc).toEqual(['domain']);
    });
  });
});
