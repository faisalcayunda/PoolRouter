import type { ReactNode } from 'react';
import Link from '@docusaurus/Link';
import Layout from '@theme/Layout';
import CodeBlock from '@theme/CodeBlock';
import ApiExplorer from '@site/src/components/ApiExplorer';

type CardData = { title: string; text: string; to: string };

const GUIDES: CardData[] = [
  { title: 'Mulai cepat', text: 'Ambil token dan kirim satu request sync.', to: '/mulai-cepat' },
  { title: 'Autentikasi', text: 'OAuth client credentials atau header X-API-Key.', to: '/autentikasi' },
  { title: 'Sync dan async', text: 'Kapan memakai submitSync dan kapan enqueueAsync.', to: '/sync-vs-async' },
  { title: 'Webhook', text: 'Terima terminal status dan verifikasi signature-nya.', to: '/webhook' },
  { title: 'Idempotency dan rate limit', text: 'Idempotency-Key dan response 429.', to: '/idempotensi-dan-batas-laju' },
];

const REFERENCE: CardData[] = [
  { title: 'Referensi API', text: 'Enam operasi dan satu webhook, diambil dari OpenAPI spec.', to: '/api/poolrouter-downstream-api' },
  { title: 'Error code', text: 'Arti setiap nilai code pada error application/problem+json.', to: '/kode-error' },
];

const QUICK = `curl -X POST https://<host-poolrouter>/v1/oauth/token \\
  -d grant_type=client_credentials \\
  -d client_id="\${CLIENT_ID}" \\
  -d client_secret="\${CLIENT_SECRET}"`;

function Card({ title, text, to }: CardData): ReactNode {
  return (
    <Link className="pr-card" to={to}>
      <h3 className="pr-card__title">{title}</h3>
      <p className="pr-card__text">{text}</p>
    </Link>
  );
}

export default function Home(): ReactNode {
  return (
    <Layout title="Beranda" description="Dokumentasi API downstream PoolRouter untuk aplikasi ORG">
      <main className="pr-home">
        <header className="pr-hero">
          <h1 className="pr-hero__title">Hubungkan aplikasi ke PoolRouter.</h1>
          <p className="pr-hero__lead">
            Panduan dan referensi untuk aplikasi ORG yang mengirim request pemeriksaan lewat satu pintu, secara
            sync atau lewat queue.
          </p>
          <div className="pr-hero__actions">
            <Link className="pr-btn pr-btn--primary" to="/mulai-cepat">
              Mulai cepat
            </Link>
            <Link className="pr-btn" to="/api/poolrouter-downstream-api">
              Baca referensi API
            </Link>
          </div>
        </header>

        <div className="pr-section">
          <section className="pr-block pr-quick" aria-labelledby="pr-quick-title">
            <div>
              <h2 className="pr-quick__title" id="pr-quick-title">Ambil token dalam satu perintah</h2>
              <p className="pr-card__text">Token berlaku 900 detik. Perintah ini membaca secret dari environment variable.</p>
            </div>
            <CodeBlock language="bash">{QUICK}</CodeBlock>
          </section>

          <section className="pr-block pr-explorer" aria-labelledby="pr-explorer-title">
            <h2 className="pr-section__title" id="pr-explorer-title">API Explorer</h2>
            <ApiExplorer />
          </section>

          <section className="pr-block" aria-labelledby="pr-guides-title">
            <h2 className="pr-section__title" id="pr-guides-title">Panduan</h2>
            <div className="pr-grid">
              {GUIDES.map((c) => (
                <Card key={c.to} {...c} />
              ))}
            </div>
          </section>

          <section className="pr-block" aria-labelledby="pr-ref-title">
            <h2 className="pr-section__title" id="pr-ref-title">Referensi</h2>
            <div className="pr-grid">
              {REFERENCE.map((c) => (
                <Card key={c.to} {...c} />
              ))}
            </div>
          </section>
        </div>
      </main>
    </Layout>
  );
}
