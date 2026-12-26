import type { Rute, RuteConfig, StrategiRute } from '../../api/client';
import { normalisasiAlokasi, type JenisAlokasi, type SifatAlokasi } from './alokasi';

/**
 * Satu baris rute downstream pool (ADR-0014 D11): satu akun (upstream pool) dengan urutan, bobot,
 * sakelar aktif, dan alokasi F1. Alokasi hanya berlaku bila pool punya tepat satu rute (D12).
 */

export const RUTE_MAKS = 10;
export const PRIORITAS_RANGE = { min: 1, max: 100 } as const;
export const BOBOT_RANGE = { min: 1, max: 1000 } as const;

export const STRATEGI: readonly StrategiRute[] = ['urutan', 'round_robin', 'berbobot'];

let cidBerikut = 0;
/** Kunci stabil sisi klien untuk satu baris; tidak pernah dikirim ke server. */
export function cidBaru(): string {
  cidBerikut += 1;
  return `rute-${cidBerikut}`;
}

export interface RuteDraft {
  /** Kunci React yang stabil saat baris dihapus atau ditambah. */
  cid: string;
  upstream_pool_id: string;
  /** Tetap tersimpan walau kolomnya tersembunyi, supaya ganti strategi bolak-balik tidak menghapusnya. */
  prioritas_rute: string;
  bobot: string;
  aktif: boolean;
  jenis: JenisAlokasi;
  nilai: string;
  sifat: SifatAlokasi;
  boleh_pinjam: boolean;
}

export function emptyRute(prioritas = 1): RuteDraft {
  return {
    cid: cidBaru(),
    upstream_pool_id: '',
    prioritas_rute: String(prioritas),
    bobot: '1',
    aktif: true,
    jenis: 'none',
    nilai: '',
    sifat: null,
    boleh_pinjam: true,
  };
}

/** Prioritas baris baru: satu di bawah yang terbesar, supaya urutan tidak berubah diam-diam. */
export function prioritasBerikut(rute: readonly RuteDraft[]): number {
  const terbesar = rute.reduce((m, r) => Math.max(m, Number(r.prioritas_rute) || 0), 0);
  return Math.min(PRIORITAS_RANGE.max, terbesar + 1);
}

export function ruteDariApi(r: Rute): RuteDraft {
  const jenis: JenisAlokasi =
    r.alokasi_jenis === 'exact' ? 'tetap' : r.alokasi_jenis === 'persen' ? 'persentase' : 'none';
  return {
    cid: cidBaru(),
    upstream_pool_id: r.upstream_pool_id,
    prioritas_rute: String(r.prioritas_rute),
    bobot: String(r.bobot),
    aktif: r.aktif,
    jenis,
    nilai: r.alokasi_nilai === null || r.alokasi_nilai === undefined ? '' : String(r.alokasi_nilai),
    sifat: r.sifat ?? null,
    boleh_pinjam: r.boleh_pinjam,
  };
}

/** Kolom yang tersembunyi tidak divalidasi; isinya yang kosong, rusak, atau di luar rentang dikirim sebagai bawaan server (1). */
function bulatAtau(raw: string, range: { min: number; max: number }, bawaan: number): number {
  const n = Number(raw.trim());
  return raw.trim() !== '' && Number.isInteger(n) && n >= range.min && n <= range.max ? n : bawaan;
}

/**
 * Body satu rute. Dengan dua rute atau lebih server menolak anggota alokasi (422
 * `multi_route_allocation_unsupported`) dan `boleh_pinjam: false` (`not_allowed`), jadi form selalu
 * mengirim bentuk "tanpa alokasi" di sana, apa pun yang tersisa di draft.
 */
export function ruteKeBody(r: RuteDraft, jumlahRute: number): RuteConfig {
  const alokasi =
    jumlahRute === 1
      ? normalisasiAlokasi({
          jenis: r.jenis,
          nilai: r.nilai.trim().replace(',', '.'),
          sifat: r.sifat,
          boleh_pinjam: r.boleh_pinjam,
        })
      : normalisasiAlokasi({ jenis: 'none', nilai: null, sifat: null, boleh_pinjam: true });
  return {
    upstream_pool_id: r.upstream_pool_id,
    prioritas_rute: bulatAtau(r.prioritas_rute, PRIORITAS_RANGE, 1),
    bobot: bulatAtau(r.bobot, BOBOT_RANGE, 1),
    aktif: r.aktif,
    ...alokasi,
  };
}
