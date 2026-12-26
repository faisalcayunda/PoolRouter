/**
 * Logika murni penugasan endpoint client. `PUT /clients/{id}/endpoints` mengganti seluruh set, dan
 * set kosong mencabut semuanya (client lalu menerima 404 dari setiap endpoint downstream), jadi
 * layar harus tahu kapan perubahan perlu konfirmasi sebelum dikirim.
 */
export type KonfirmasiPenugasan = 'kosong' | 'cabut' | null;

/** Dua set sama bila isinya sama, apa pun urutannya. */
export function samaSet(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  if (a.size !== b.size) return false;
  for (const id of a) if (!b.has(id)) return false;
  return true;
}

/** Id yang ada di `awal` tetapi tidak di `baru`: endpoint yang akan hilang dari client. */
export function dicabut(awal: ReadonlySet<string>, baru: ReadonlySet<string>): string[] {
  return [...awal].filter((id) => !baru.has(id)).sort();
}

/**
 * `kosong`: set baru kosong dan client punya penugasan (semua akses hilang).
 * `cabut`: set baru tidak kosong tetapi menghapus sedikitnya satu endpoint yang dipunyai sekarang.
 * `null`: hanya menambah (atau tidak ada yang berubah), simpan langsung.
 * Set kosong atas set awal yang juga kosong tidak mencabut apa pun, jadi tidak perlu konfirmasi.
 */
export function perluKonfirmasi(
  awal: ReadonlySet<string>,
  baru: ReadonlySet<string>,
): KonfirmasiPenugasan {
  if (baru.size === 0 && awal.size > 0) return 'kosong';
  if (dicabut(awal, baru).length > 0) return 'cabut';
  return null;
}
