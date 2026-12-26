import { describe, expect, it } from 'vitest';
import type { Endpoint } from '../src/api/client';
import {
  draftFromEndpoint,
  emptyDraft,
  emptyRow,
  endpointLabel,
  parseParameterLiteral,
  serverErrors,
  toEndpointConfig,
  type EndpointDraft,
} from '../src/features/endpoint/endpointForm';
import { galatItem } from './galat-helper';

/** Model form endpoint dan kontrak metadata (ARC-103). Data sintetis. */
const PROVIDER_ID = '00000000-0000-4000-8000-0000000000a1';
const POOL_ID = '00000000-0000-4000-8000-0000000000b1';

const ENDPOINT: Endpoint = {
  endpoint_id: '00000000-0000-4000-8000-0000000000c1',
  nama: 'Verifikasi NIK MPM',
  provider_id: PROVIDER_ID,
  downstream_pool_id: POOL_ID,
  parameter_literal: { TRESHOLD: '90', USER_ID: 'a=b' },
  log_mode: 'metadata_only',
  metadata_fields: [
    {
      nama_field: 'status_penerima_manfaat',
      tipe: 'enum',
      wajib: true,
      klasifikasi: 'Internal',
      kirim_ke_data_balikan: true,
      deskripsi: 'Status penerima',
      nilai_diizinkan: ['aktif', 'nonaktif'],
      aturan_validasi: 'rule-status',
    },
  ],
  config_schema_version: 1,
  endpoint_config_version: 3,
  aktif: true,
};

function draftWith(change: Partial<EndpointDraft>): EndpointDraft {
  return { ...emptyDraft(), provider_id: PROVIDER_ID, downstream_pool_id: POOL_ID, ...change };
}

describe('parseParameterLiteral', () => {
  it('splits on the first = only and skips blank lines', () => {
    expect(parseParameterLiteral('TRESHOLD=90\n\n  USER_ID = a=b  \n')).toEqual({
      ok: true,
      value: { TRESHOLD: '90', USER_ID: 'a=b' },
    });
  });

  it('rejects a line without = or with a blank name', () => {
    expect(parseParameterLiteral('TRESHOLD 90')).toMatchObject({
      ok: false,
      kode: 'parameter_format',
    });
    expect(parseParameterLiteral('=90')).toMatchObject({ ok: false, kode: 'parameter_format' });
  });

  it('rejects a repeated name instead of silently keeping the last', () => {
    expect(parseParameterLiteral('A=1\nA=2')).toMatchObject({
      ok: false,
      kode: 'parameter_duplikat',
      nama: 'A',
    });
  });
});

describe('toEndpointConfig', () => {
  it('builds a create body with schema version 1 and no reason', () => {
    const row = { ...emptyRow(), nama_field: 'kode_wilayah', deskripsi: 'Kode' };
    const built = toEndpointConfig(
      draftWith({ parameter_literal: 'TRESHOLD=90', metadata_fields: [row] }),
      'create',
    );
    expect(built).toEqual({
      ok: true,
      body: {
        provider_id: PROVIDER_ID,
        downstream_pool_id: POOL_ID,
        parameter_literal: { TRESHOLD: '90' },
        log_mode: 'metadata_only',
        metadata_fields: [
          {
            nama_field: 'kode_wilayah',
            tipe: 'string',
            wajib: false,
            klasifikasi: 'Internal',
            kirim_ke_data_balikan: false,
            deskripsi: 'Kode',
          },
        ],
        config_schema_version: 1,
      },
    });
  });

  it('rejects a blank description like the server does', () => {
    const row = { ...emptyRow(), nama_field: 'kode_wilayah', deskripsi: '   ' };
    const built = toEndpointConfig(draftWith({ metadata_fields: [row] }), 'create');
    if (built.ok) throw new Error('expected errors');
    expect(built.errors.rows[row.key]?.deskripsi).toEqual({ kode: 'wajib' });
  });

  it('sends allowed values only for enum rows and omits a blank validation rule', () => {
    const enumRow = {
      ...emptyRow(),
      nama_field: 'status',
      deskripsi: 'Status',
      tipe: 'enum' as const,
      nilai_diizinkan: ' aktif, ,nonaktif ',
      aturan_validasi: '  ',
    };
    const textRow = {
      ...emptyRow(),
      nama_field: 'catatan',
      deskripsi: 'Catatan',
      nilai_diizinkan: 'sisa-isian',
    };
    const built = toEndpointConfig(draftWith({ metadata_fields: [enumRow, textRow] }), 'create');
    if (!built.ok) throw new Error('expected ok');
    expect(built.body.metadata_fields[0]).toMatchObject({ nilai_diizinkan: ['aktif', 'nonaktif'] });
    expect(built.body.metadata_fields[0]).not.toHaveProperty('aturan_validasi');
    expect(built.body.metadata_fields[1]).not.toHaveProperty('nilai_diizinkan');
  });

  it('never sends a Rahasia field to data balikan, even if the box was ticked first', () => {
    const row = {
      ...emptyRow(),
      nama_field: 'nilai_sensitif',
      deskripsi: 'Nilai sensitif',
      klasifikasi: 'Rahasia' as const,
      kirim_ke_data_balikan: true,
    };
    const built = toEndpointConfig(draftWith({ metadata_fields: [row] }), 'create');
    if (!built.ok) throw new Error('expected ok');
    expect(built.body.metadata_fields[0]?.kirim_ke_data_balikan).toBe(false);
  });

  it('requires provider, pool and, on update, a 10..500 character reason', () => {
    const built = toEndpointConfig(emptyDraft(), 'update');
    expect(built.ok).toBe(false);
    if (built.ok) return;
    expect(Object.keys(built.errors.fields).sort()).toEqual([
      'alasan',
      'downstream_pool_id',
      'provider_id',
    ]);
    const short = toEndpointConfig(draftWith({ alasan: 'terlalu' }), 'update');
    expect(short.ok).toBe(false);
    const fine = toEndpointConfig(draftWith({ alasan: 'Sesuai surat perubahan.' }), 'update');
    expect(fine).toMatchObject({ ok: true, body: { alasan: 'Sesuai surat perubahan.' } });
  });

  it('refuses a log mode looser than the provider before calling the server', () => {
    const built = toEndpointConfig(
      draftWith({ log_mode: 'full_payload' }),
      'create',
      'metadata_only',
    );
    expect(built).toMatchObject({
      ok: false,
      errors: { fields: { log_mode: { kode: 'log_mode_lebih_longgar' } } },
    });
    expect(
      toEndpointConfig(draftWith({ log_mode: 'full_payload' }), 'create', 'full_payload').ok,
    ).toBe(true);
  });

  it('flags a bad, repeated or enum-without-values field name on the right row', () => {
    const bad = { ...emptyRow(), nama_field: 'Status-Baru', deskripsi: 'x' };
    const first = { ...emptyRow(), nama_field: 'status', deskripsi: 'x' };
    const again = { ...emptyRow(), nama_field: 'status', deskripsi: 'x' };
    const enumEmpty = {
      ...emptyRow(),
      nama_field: 'pilihan',
      deskripsi: 'x',
      tipe: 'enum' as const,
    };
    const built = toEndpointConfig(
      draftWith({ metadata_fields: [bad, first, again, enumEmpty] }),
      'create',
    );
    if (built.ok) throw new Error('expected errors');
    expect(built.errors.rows[bad.key]?.nama_field?.kode).toBe('nama_field_format');
    expect(built.errors.rows[first.key]).toBeUndefined();
    expect(built.errors.rows[again.key]?.nama_field?.kode).toBe('nama_field_duplikat');
    expect(built.errors.rows[enumEmpty.key]?.nilai_diizinkan?.kode).toBe('nilai_diizinkan_wajib');
  });

  it('round-trips a read endpoint without losing any contract field (PUT is a full replacement)', () => {
    const built = toEndpointConfig(draftFromEndpoint(ENDPOINT), 'create');
    if (!built.ok) throw new Error('expected ok');
    expect(built.body).toEqual({
      nama: ENDPOINT.nama,
      provider_id: ENDPOINT.provider_id,
      downstream_pool_id: ENDPOINT.downstream_pool_id,
      parameter_literal: ENDPOINT.parameter_literal,
      log_mode: ENDPOINT.log_mode,
      metadata_fields: ENDPOINT.metadata_fields,
      config_schema_version: 1,
    });
  });
});

describe('nama endpoint', () => {
  it('is optional: an empty nama is not sent, so the server names it or keeps the old name', () => {
    const built = toEndpointConfig(draftWith({ nama: '   ' }), 'create');
    expect(built.ok).toBe(true);
    if (built.ok) expect('nama' in built.body).toBe(false);
  });

  it('trims the nama before sending it', () => {
    const built = toEndpointConfig(draftWith({ nama: '  Verifikasi NIK MPM  ' }), 'create');
    expect(built.ok && built.body.nama).toBe('Verifikasi NIK MPM');
  });

  it('rejects more than 80 characters after trimming, but accepts exactly 80', () => {
    const pas = toEndpointConfig(draftWith({ nama: 'a'.repeat(80) }), 'create');
    expect(pas.ok).toBe(true);
    const lebih = toEndpointConfig(draftWith({ nama: `  ${'a'.repeat(81)}  ` }), 'create');
    expect(lebih.ok).toBe(false);
    if (!lebih.ok) expect(lebih.errors.fields.nama).toEqual({ kode: 'rentang', batas: 80 });
  });

  it('rejects control characters', () => {
    const built = toEndpointConfig(draftWith({ nama: 'a\u0007b' }), 'create');
    expect(built.ok).toBe(false);
    if (!built.ok) expect(built.errors.fields.nama).toEqual({ kode: 'format' });
  });

  it('fills the draft from the endpoint and keeps nama on an update', () => {
    const draft = draftFromEndpoint(ENDPOINT);
    expect(draft.nama).toBe('Verifikasi NIK MPM');
    const built = toEndpointConfig({ ...draft, alasan: 'Alasan perubahan yang cukup' }, 'update');
    expect(built.ok && built.body.nama).toBe('Verifikasi NIK MPM');
  });

  it('maps the server errors[] for nama (sudah_dipakai, rentang, format) onto the nama field', () => {
    for (const kode of ['sudah_dipakai', 'rentang', 'format']) {
      const mapped = serverErrors(
        { code: 'validation_error', errors: [galatItem('/nama', kode)] },
        [],
      );
      expect(mapped?.errors.fields.nama).toMatchObject({ kode });
      expect(mapped?.lainnya).toEqual([]);
    }
  });

  it('labels an endpoint by nama first and the provider second', () => {
    expect(endpointLabel(ENDPOINT, () => 'Dukcapil')).toEqual({
      utama: 'Verifikasi NIK MPM',
      sekunder: 'Dukcapil',
    });
  });
});

describe('serverErrors', () => {
  it('puts a pointer under metadata_fields/<n>/<field> on that row', () => {
    const rows = [emptyRow(), emptyRow()];
    const mapped = serverErrors(
      {
        code: 'validation_error',
        errors: [
          {
            loc: ['metadata_fields', 1, 'nama_field'],
            type: 'string_pattern_mismatch',
            msg: 'metadata_fields.1.nama_field: string_pattern_mismatch',
            ctx: { limit: 64 },
          },
        ],
      },
      rows,
    );
    expect(mapped?.errors.rows[rows[1]!.key]?.nama_field).toMatchObject({ kode: 'format' });
    expect(mapped?.errors.rows[rows[0]!.key]).toBeUndefined();
  });

  it('maps the M-R1 error exactly as the server sends it', () => {
    const mapped = serverErrors(
      {
        code: 'required_metadata_missing',
        errors: [
          {
            loc: ['metadata_fields'],
            type: 'required_metadata_missing',
            msg: 'metadata_fields: required_metadata_missing',
            ctx: { name: 'status_penerima_manfaat' },
          },
        ],
      },
      [],
    );
    expect(mapped?.errors.fields.metadata_fields).toMatchObject({ kode: 'wajib_hilang' });
  });

  it('puts a description error from the server on the description of that row', () => {
    const rows = [emptyRow(), emptyRow()];
    const mapped = serverErrors(
      {
        code: 'validation_error',
        errors: [
          {
            loc: ['metadata_fields', 1, 'deskripsi'],
            type: 'missing',
            msg: 'metadata_fields.1.deskripsi: missing',
          },
        ],
      },
      rows,
    );
    expect(mapped?.errors.rows[rows[1]!.key]?.deskripsi).toMatchObject({ kode: 'wajib' });
  });

  it('keeps top-level fields and sends unknown pointers to lainnya', () => {
    const mapped = serverErrors(
      {
        code: 'validation_error',
        errors: [
          { loc: ['log_mode'], type: 'lebih_longgar', msg: 'log_mode: lebih_longgar' },
          {
            loc: ['config_schema_version'],
            type: 'tidak_didukung',
            msg: 'config_schema_version: tidak_didukung',
          },
        ],
      },
      [],
    );
    expect(mapped?.errors.fields.log_mode?.kode).toBe('lebih_longgar');
    expect(mapped?.lainnya.map((i) => i.kode)).toEqual(['tidak_didukung']);
  });

  it('returns null for a problem with neither errors nor the M-R1 code', () => {
    expect(serverErrors({ code: 'not_found' }, [])).toBeNull();
    expect(serverErrors(null, [])).toBeNull();
  });
});
