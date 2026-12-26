import { useCallback, useEffect, useRef, useState } from 'react';
import {
  api,
  ApiError,
  GANTI_PASSWORD_EVENT,
  SESI_BERAKHIR_EVENT,
  type ApiClient,
  type Me,
  type SesiStatus,
} from '../../api/client';
import { detikKe, fasePada, jadwalBerikut, offsetServer, type FaseSesi } from './sesi';

/**
 * Layar Keamanan akun memberi tahu shell bahwa `Me.mfa` berubah (aktif, nonaktif, kode pemulihan).
 * Shell membaca ulang `GET /auth/me` tanpa memunculkan pemuat, supaya layar yang sedang memegang
 * kode pemulihan tidak ter-unmount.
 */
export const ME_BERUBAH_EVENT = 'pr:me-berubah';

export interface SesiArgs {
  client?: ApiClient;
  /** Navigate to the login screen with `alasan=sesi_berakhir`. */
  onBerakhir: () => void;
  /**
   * Navigate to the login screen after an explicit logout. `gagal` is true when the logout request
   * itself failed: local state is dropped either way, but the server may still hold the session.
   */
  onKeluar: (gagal?: boolean) => void;
  /**
   * A 401 before any session was ever loaded (first visit, cleared cookie) is not an expired
   * session: go to a plain login. Defaults to `onKeluar`.
   */
  onTanpaSesi?: () => void;
}

export interface SesiState {
  me: Me | null;
  sesi: SesiStatus | null;
  fase: FaseSesi;
  memuat: boolean;
  galat: boolean;
  perpanjangGalat: boolean;
  /** Seconds left before the idle deadline, for the dialog countdown. */
  detikIdle: number;
  muatUlang: () => void;
  perpanjang: () => Promise<boolean>;
  keluar: () => Promise<void>;
}

/**
 * Session state for the shell (handoff spec section 12, ADR-0003 rev 5 3.6f). It loads identity and
 * deadlines once, schedules exactly two timers (idle warning, absolute warning) and re-reads the
 * deadlines on `visibilitychange`; there is no polling (A01-14).
 */
export function useSesi({ client = api, onBerakhir, onKeluar, onTanpaSesi }: SesiArgs): SesiState {
  const [me, setMe] = useState<Me | null>(null);
  const [sesi, setSesi] = useState<SesiStatus | null>(null);
  const [fase, setFase] = useState<FaseSesi>('memuat');
  const [galat, setGalat] = useState(false);
  const [memuat, setMemuat] = useState(true);
  const [perpanjangGalat, setPerpanjangGalat] = useState(false);
  const [detikIdle, setDetikIdle] = useState(0);
  const offset = useRef(0);
  const berakhir = useRef(onBerakhir);
  const tanpaSesi = useRef(onTanpaSesi ?? onKeluar);
  useEffect(() => {
    berakhir.current = onBerakhir;
    tanpaSesi.current = onTanpaSesi ?? onKeluar;
  }, [onBerakhir, onTanpaSesi, onKeluar]);
  // True once `GET /auth/me` has answered 200: only then can a 401 mean "your session expired".
  const pernahMasuk = useRef(false);
  const dialihkan = useRef(false);
  const akhiri = useCallback(() => {
    if (!pernahMasuk.current) {
      if (dialihkan.current) return;
      dialihkan.current = true;
      tanpaSesi.current();
      return;
    }
    berakhir.current();
  }, []);

  const sekarang = useCallback(() => Date.now() + offset.current, []);

  const pakai = useCallback(
    (next: SesiStatus) => {
      offset.current = offsetServer(next, Date.now());
      const faseBaru = fasePada(next, sekarang());
      setSesi(next);
      setFase(faseBaru);
      return faseBaru;
    },
    [sekarang],
  );

  const muat = useCallback(
    (signal?: AbortSignal) => {
      Promise.all([client.me({ signal }), client.getSesi({ signal })])
        .then(([identity, status]) => {
          pernahMasuk.current = true;
          setMe(identity);
          if (pakai(status) === 'berakhir') berakhir.current();
        })
        .catch((error: unknown) => {
          if (signal?.aborted) return;
          if (error instanceof ApiError && error.status === 401) {
            akhiri();
            return;
          }
          setGalat(true);
        })
        .finally(() => {
          if (!signal?.aborted) setMemuat(false);
        });
    },
    [client, pakai, akhiri],
  );

  useEffect(() => {
    const controller = new AbortController();
    muat(controller.signal);
    return () => controller.abort();
  }, [muat]);

  // Silent identity refresh: keeps every mounted screen, unlike `muatUlang`.
  useEffect(() => {
    const onBerubah = () => {
      client
        .me()
        .then((identity) => setMe(identity))
        .catch(() => undefined);
    };
    window.addEventListener(ME_BERUBAH_EVENT, onBerubah);
    return () => window.removeEventListener(ME_BERUBAH_EVENT, onBerubah);
  }, [client]);

  // 403 `ganti_password_diperlukan` dari panggilan mana pun: akun masih memegang kata sandi sementara.
  useEffect(() => {
    const onGanti = () =>
      setMe((sekarang) => (sekarang ? { ...sekarang, ganti_password_wajib: true } : sekarang));
    window.addEventListener(GANTI_PASSWORD_EVENT, onGanti);
    return () => window.removeEventListener(GANTI_PASSWORD_EVENT, onGanti);
  }, []);

  // A 401 anywhere in the app ends the session once for the whole shell.
  useEffect(() => {
    const onUnauthorized = () => akhiri();
    window.addEventListener(SESI_BERAKHIR_EVENT, onUnauthorized);
    return () => window.removeEventListener(SESI_BERAKHIR_EVENT, onUnauthorized);
  }, [akhiri]);

  // Re-read deadlines when the tab becomes visible again; deadlines may have moved while asleep.
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState !== 'visible') return;
      client
        .getSesi()
        .then((status) => {
          if (pakai(status) === 'berakhir') berakhir.current();
        })
        .catch((error: unknown) => {
          if (error instanceof ApiError && error.status === 401) berakhir.current();
        });
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => document.removeEventListener('visibilitychange', onVisible);
  }, [client, pakai]);

  // Satu timer per transisi keadaan. Saat jadwal tiba, hook memanggil GET /auth/sesi dulu (ADR-0003
  // 3.6f, aturan frontend 2): request admin dari tab lain menggeser idle di server, jadi jadwal
  // lokal saja bisa memunculkan dialog untuk sesi yang masih hidup. GET itu tidak menggeser idle.
  useEffect(() => {
    if (!sesi || fase === 'berakhir') return;
    const target = jadwalBerikut(sesi, fase);
    if (target === null) return;
    const controller = new AbortController();
    const timer = setTimeout(
      () => {
        client
          .getSesi({ signal: controller.signal })
          .then((status) => {
            if (controller.signal.aborted) return;
            if (pakai(status) === 'berakhir') berakhir.current();
          })
          .catch((error: unknown) => {
            if (controller.signal.aborted) return;
            if (error instanceof ApiError && error.status === 401) {
              berakhir.current();
              return;
            }
            // Server tidak terjangkau: pakai jadwal lokal supaya peringatan tetap muncul.
            const lokal = fasePada(sesi, sekarang());
            setFase(lokal);
            if (lokal === 'berakhir') berakhir.current();
          });
      },
      Math.max(0, target - sekarang()) + 20,
    );
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [sesi, fase, sekarang, client, pakai]);

  // Countdown text updates once per second only while the idle dialog is open.
  useEffect(() => {
    if (fase !== 'peringatan_idle' || !sesi) return;
    const tick = () => setDetikIdle(detikKe(sesi.idle_berakhir_pada, sekarang()));
    tick();
    const timer = setInterval(tick, 1000);
    return () => clearInterval(timer);
  }, [fase, sesi, sekarang]);

  const perpanjang = useCallback(async () => {
    try {
      const next = await client.perpanjangSesi();
      pakai(next);
      setPerpanjangGalat(false);
      return true;
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        berakhir.current();
      } else {
        setPerpanjangGalat(true);
      }
      return false;
    }
  }, [client, pakai]);

  const keluar = useCallback(async () => {
    let gagal = false;
    try {
      await client.logout();
    } catch {
      // A failed call still drops the local session; the login screen warns that the server may not.
      gagal = true;
    }
    onKeluar(gagal);
  }, [client, onKeluar]);

  return {
    me,
    sesi,
    fase,
    memuat,
    galat,
    perpanjangGalat,
    detikIdle,
    muatUlang: () => {
      setMemuat(true);
      setGalat(false);
      muat();
    },
    perpanjang,
    keluar,
  };
}
