/**
 * Pindah layar sisi klien dari kode layar. `AppRoot` mendengar `popstate` dan membaca lokasi
 * browser, jadi `pushState` ditambah event itu cukup tanpa hook router.
 */
export function bukaLayar(href: string): void {
  window.history.pushState(null, '', href);
  window.dispatchEvent(new PopStateEvent('popstate'));
}

export function penggunaPath(id: string): string {
  return `/pengguna/${encodeURIComponent(id)}`;
}

export const RUTE_PENGGUNA = '/pengguna';
