import type { i18n, TFunction } from 'i18next';
import { ApiError } from '../../api/client';
import type { MessageId } from '../../i18n/types';
import { errorMessage } from '../common/page';
import { batasDari, fieldDari, keadaanDari, kodeDari } from '../../api/galat';

/** Sub-kasus 409 `user_state_conflict`: `errors[0].type` (kontrak admin API), sebagai kunci katalog. */
export const KEADAAN_PENGGUNA = [
  'peran_sudah_ada',
  'peran_tidak_ada',
  'sudah_aktif',
  'sudah_nonaktif',
  'mfa_tidak_ada',
  'sso_tidak_ada',
  'kata_sandi_dimatikan',
  'password_berubah',
] as const;
export type KeadaanPengguna = (typeof KEADAAN_PENGGUNA)[number];

/** 409 yang berarti tampilan sudah usang: pemanggil membaca ulang pengguna. */
export function keadaanBerubah(error: unknown): boolean {
  return error instanceof ApiError && error.status === 409 && error.code === 'user_state_conflict';
}

/** Nama field terakhir; indeks array (`/peran/1/x`, `peran[1].x`) dilewati. */
function normalisasiField(field: string): string {
  const bagian = field.replace(/\[(\d+)\]/g, '/$1').split(/[/.]/);
  return bagian.filter((b) => b !== '' && !/^\d+$/.test(b)).pop() ?? field;
}

/** Galat 422 `createUser` yang menunjuk daftar `peran`: per item (berindeks) atau untuk grupnya. */
export interface GalatPeranPeta {
  /** Pesan tanpa indeks: ditampilkan di grup peran. */
  grup: string | null;
  /** Pesan per indeks `peran[i]`; `sub` menunjuk kontrol yang salah. */
  item: Map<number, { sub: 'berlaku_sampai' | 'peran'; pesan: string }>;
  /** Semua galat server sudah terpetakan, jadi spanduk umum tidak perlu tampil. */
  semua: boolean;
}

const FIELD_PERAN =
  /^\/?(?:peran(?:\[(\d+)\]|[./](\d+))?(?:[./](berlaku_sampai|peran))?|(berlaku_sampai))$/;

/**
 * Memetakan 422 `createUser` ke kontrol peran. Menerima `/peran/1/berlaku_sampai`,
 * `peran[1].berlaku_sampai`, `peran.1.berlaku_sampai`, serta `peran` dan `berlaku_sampai` tanpa
 * indeks (jatuh ke grup). Kode yang tidak ada di katalog tidak dipetakan.
 */
export function petaGalatPeran(instance: i18n, error: unknown): GalatPeranPeta | null {
  if (!(error instanceof ApiError) || error.status !== 422) return null;
  const peta: GalatPeranPeta = { grup: null, item: new Map(), semua: true };
  let ada = false;
  const daftar = error.problem?.errors ?? [];
  for (const e of daftar) {
    const m = FIELD_PERAN.exec(fieldDari(e));
    const sub = (m?.[3] ?? m?.[4] ?? 'peran') as 'berlaku_sampai' | 'peran';
    const kunci = `pengguna.error.validasi.${sub}.${kodeDari(e)}`;
    if (!m || !instance.exists(kunci)) {
      peta.semua = false;
      continue;
    }
    ada = true;
    const pesan = instance.t(kunci as MessageId);
    const indeks = m[1] ?? m[2];
    if (indeks === undefined) peta.grup ??= pesan;
    else if (!peta.item.has(Number(indeks))) peta.item.set(Number(indeks), { sub, pesan });
  }
  return ada ? peta : null;
}

/**
 * Kalimat untuk galat tulis pengguna dan ganti kata sandi. Pasangan field/kode 422 dan `detail` 409
 * dipetakan ke katalog `pengguna.error.*`; selebihnya jatuh ke `errorMessage` bersama. Tidak pernah
 * memuat nilai input.
 */
export function pesanGalatPengguna(t: TFunction, instance: i18n, error: unknown): string {
  if (error instanceof ApiError) {
    if (error.status === 409 && error.code === 'self_action_forbidden') {
      return t('pengguna.error.diri_sendiri');
    }
    if (keadaanBerubah(error)) {
      const detail = keadaanDari(error.problem) ?? '';
      if ((KEADAAN_PENGGUNA as readonly string[]).includes(detail)) {
        return instance.t(`pengguna.error.keadaan.${detail}` as MessageId);
      }
      return t('pengguna.error.keadaan.umum');
    }
    if (error.status === 403 && error.code === 'reauthentication_failed') {
      return t('pengguna.error.reautentikasi');
    }
    if (error.status === 404) return t('pengguna.error.tidak_ada');
    if (error.status === 429) {
      const detik = error.retryAfterDetik;
      return detik !== null && detik >= 60
        ? t('error.throttled_menit', { menit: Math.ceil(detik / 60) })
        : t('error.throttled_retry');
    }
    if (error.status === 422) {
      for (const e of error.problem?.errors ?? []) {
        const kunci = `pengguna.error.validasi.${normalisasiField(fieldDari(e))}.${kodeDari(e)}`;
        if (kodeDari(e) === 'rentang' && typeof batasDari(e) === 'number') {
          const dengan = `${kunci}_batas`;
          if (instance.exists(dengan))
            return instance.t(dengan as MessageId, { batas: batasDari(e) });
        }
        if (instance.exists(kunci)) return instance.t(kunci as MessageId);
      }
    }
  }
  return errorMessage(t, instance, error).message;
}
