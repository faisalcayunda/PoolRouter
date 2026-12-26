export type JenisKode = 'totp' | 'pemulihan';

/** TOTP membuang spasi; kode pemulihan juga membesarkan huruf dan membuang spasi dan tanda hubung. */
export function normalisasiKode(jenis: JenisKode, mentah: string): string {
  return jenis === 'totp' ? mentah.replace(/\s+/g, '') : mentah.toUpperCase().replace(/[\s-]/g, '');
}

/** Panjang yang diminta server: 6 digit untuk TOTP, 10 karakter untuk kode pemulihan. */
export function kodeLengkap(jenis: JenisKode, normal: string): boolean {
  return normal.length === (jenis === 'totp' ? 6 : 10);
}

/** Badan permintaan untuk tepat satu jenis kode (kontrak: `kode` atau `kode_pemulihan`, tidak keduanya). */
export function badanKode(
  jenis: JenisKode,
  normal: string,
): { kode: string } | { kode_pemulihan: string } {
  return jenis === 'totp' ? { kode: normal } : { kode_pemulihan: normal };
}
