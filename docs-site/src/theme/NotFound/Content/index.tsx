import type { ReactNode } from 'react';
import Link from '@docusaurus/Link';
import Heading from '@theme/Heading';

// Replaces the stock 404 body ("contact the owner of the site that linked you"): this is a docs
// site, so the useful recovery is the guide list, the API reference and search.
export default function NotFoundContent(): ReactNode {
  return (
    <main className="container margin-vert--xl pr-notfound">
      <Heading as="h1" className="pr-notfound__title">Halaman tidak ditemukan</Heading>
      <p className="pr-notfound__text">
        Alamat ini tidak ada di dokumentasi. Mungkin link-nya sudah berubah, atau ada salah ketik.
      </p>
      <ul className="pr-notfound__links">
        <li><Link to="/pengantar">Pengantar dan panduan</Link></li>
        <li><Link to="/api/poolrouter-downstream-api">Referensi API</Link></li>
        <li><Link to="/kode-error">Error code</Link></li>
        <li><Link to="/search">Cari di dokumentasi</Link></li>
      </ul>
    </main>
  );
}
