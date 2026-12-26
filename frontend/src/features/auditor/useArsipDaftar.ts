import { useCallback, useEffect, useRef, useState } from 'react';
import {
  ApiError,
  type ApiClient,
  type ArsipRestoreItem,
  type StatusRestore,
} from '../../api/client';

/** Jeda antar pembacaan ulang selama masih ada permintaan yang antre atau berjalan. */
export const POLL_MS = 10_000;

function masihJalan(rows: readonly ArsipRestoreItem[]): boolean {
  return rows.some((r) => r.status === 'antre' || r.status === 'berjalan');
}

function ditolak(error: unknown): boolean {
  return error instanceof ApiError && error.status === 403;
}

export interface ArsipDaftar {
  rows: ArsipRestoreItem[] | null;
  /** Ada halaman berikutnya (`kursor` dari jawaban terakhir). */
  adaLagi: boolean;
  memuat: boolean;
  /** Galat baca (daftar ini tidak meminta stempel MFA); baris yang sudah ada tetap tampil di bawahnya. */
  galat: unknown;
  /** Muat ulang halaman pertama. */
  muat: () => void;
  muatLagi: () => void;
}

/**
 * Daftar permintaan restore dengan pembacaan ulang tiap 10 detik, hanya selama ada baris `antre`
 * atau `berjalan`. `status` menyaring di server (`?status=`); mengganti saringan memuat ulang halaman
 * pertama dan baris dari saringan lama tidak ikut tampil. 403 (peran dicabut) pada pembacaan terjadwal
 * menghentikan jadwal dan menjadi galat layar; galat lain pada pembacaan terjadwal diabaikan, baris
 * terakhir tetap tampil dan jadwal berlanjut.
 */
export function useArsipDaftar(
  klien: ApiClient,
  aktif: boolean,
  status: StatusRestore | null = null,
): ArsipDaftar {
  const [rowsSemua, setRows] = useState<ArsipRestoreItem[] | null>(null);
  // Saringan yang menghasilkan `rowsSemua`: baris dari saringan lain tidak ditampilkan sementara menunggu jawaban.
  const [rowsStatus, setRowsStatus] = useState<StatusRestore | null>(null);
  const rows = rowsStatus === status ? rowsSemua : null;
  const [kursor, setKursor] = useState<string | null>(null);
  const [memuat, setMemuat] = useState(aktif);
  const [galat, setGalat] = useState<unknown>(null);
  // Naik tiap pembacaan selesai supaya jadwal berikutnya dipasang ulang.
  const [tik, setTik] = useState(0);
  const [muatKe, setMuatKe] = useState(0);
  const klienRef = useRef(klien);
  useEffect(() => {
    klienRef.current = klien;
  });

  // Pemuatan awal, muat ulang, dan ganti saringan: halaman pertama menggantikan semua baris.
  useEffect(() => {
    if (!aktif) return;
    const kendali = new AbortController();
    klienRef.current.listArsipRestore(status ? { status } : {}, { signal: kendali.signal }).then(
      (page) => {
        if (kendali.signal.aborted) return;
        setRows(page.baris);
        setRowsStatus(status);
        setKursor(page.kursor ?? null);
        setGalat(null);
        setMemuat(false);
      },
      (error: unknown) => {
        if (kendali.signal.aborted) return;
        setGalat(error);
        setMemuat(false);
      },
    );
    return () => kendali.abort();
  }, [aktif, muatKe, status]);

  const berjalan = rows !== null && masihJalan(rows);
  useEffect(() => {
    if (!aktif || !berjalan || galat !== null || memuat) return;
    const kendali = new AbortController();
    const timer = setTimeout(() => {
      klienRef.current.listArsipRestore(status ? { status } : {}, { signal: kendali.signal }).then(
        (page) => {
          if (kendali.signal.aborted) return;
          // Halaman pertama diperbarui di tempat; halaman yang dimuat lebih jauh tetap.
          setRows((prev) => {
            const baru = new Set(page.baris.map((r) => r.restore_id));
            return [...page.baris, ...(prev ?? []).filter((r) => !baru.has(r.restore_id))];
          });
          setTik((n) => n + 1);
        },
        (error: unknown) => {
          if (kendali.signal.aborted) return;
          if (ditolak(error)) setGalat(error);
          else setTik((n) => n + 1);
        },
      );
    }, POLL_MS);
    return () => {
      clearTimeout(timer);
      kendali.abort();
    };
  }, [aktif, berjalan, galat, memuat, tik, status]);

  const muat = useCallback(() => {
    setMemuat(true);
    setGalat(null);
    setMuatKe((n) => n + 1);
  }, []);

  const muatLagi = useCallback(() => {
    if (!kursor) return;
    setMemuat(true);
    klienRef.current.listArsipRestore({ ...(status ? { status } : {}), kursor }).then(
      (page) => {
        setRows((prev) => [...(prev ?? []), ...page.baris]);
        setKursor(page.kursor ?? null);
        setMemuat(false);
      },
      (error: unknown) => {
        setGalat(error);
        setMemuat(false);
      },
    );
  }, [kursor, status]);

  // Sedang menunggu jawaban pertama untuk saringan ini (juga sesudah saringan berganti).
  const menunggu = aktif && rows === null && galat === null;
  return { rows, adaLagi: kursor !== null, memuat: memuat || menunggu, galat, muat, muatLagi };
}
