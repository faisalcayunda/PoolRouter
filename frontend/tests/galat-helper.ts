import type { ValidasiErrorAdmin } from '../src/api/client';
import { KUNCI_KATALOG } from '../src/api/galat';

/**
 * Builds the server error item `{ loc, type, msg, ctx? }` from a console catalogue key (the
 * test tables are written in those keys) so a test states the intent, not the wire shape.
 * An unmapped key is used as the `type` itself.
 */
export function galatItem(
  field: string,
  kunci: string,
  batas?: number | null,
  extra: Record<string, unknown> = {},
): ValidasiErrorAdmin {
  const type = Object.entries(KUNCI_KATALOG).find(([, k]) => k === kunci)?.[0] ?? kunci;
  const loc = field
    .split('/')
    .filter((p) => p !== '')
    .map((p) => (/^\d+$/.test(p) ? Number(p) : p));
  const ctx = { ...(batas === undefined || batas === null ? {} : { limit: batas }), ...extra };
  return {
    loc,
    type,
    msg: `${loc.join('.')}: ${type}`,
    ...(Object.keys(ctx).length > 0 ? { ctx } : {}),
  };
}
