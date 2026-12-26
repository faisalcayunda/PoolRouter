import { useCallback, useEffect, useRef, useState } from 'react';
import type { ApiClient, ProviderAuditor } from '../../api/client';

export interface ProviderDaftar {
  /** Provider by name; `null` until the first answer. */
  daftar: ProviderAuditor[] | null;
  memuat: boolean;
  galat: unknown;
  muat: () => void;
}

/**
 * The providers an auditor may choose in the archive form (`GET /auditor/providers`: id and name, nothing else). Read once
 * when the screen opens and again on request; it is a plain read, so it needs no step-up.
 */
export function useProviderAuditor(klien: ApiClient, aktif: boolean): ProviderDaftar {
  const [daftar, setDaftar] = useState<ProviderAuditor[] | null>(null);
  const [memuat, setMemuat] = useState(aktif);
  const [galat, setGalat] = useState<unknown>(null);
  const [muatKe, setMuatKe] = useState(0);
  const klienRef = useRef(klien);
  useEffect(() => {
    klienRef.current = klien;
  });

  useEffect(() => {
    if (!aktif) return;
    const kendali = new AbortController();
    klienRef.current.listProvidersAuditor({ signal: kendali.signal }).then(
      (page) => {
        if (kendali.signal.aborted) return;
        setDaftar(page.baris);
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
  }, [aktif, muatKe]);

  const muat = useCallback(() => {
    setMemuat(true);
    setGalat(null);
    setMuatKe((n) => n + 1);
  }, []);

  return { daftar, memuat, galat, muat };
}
