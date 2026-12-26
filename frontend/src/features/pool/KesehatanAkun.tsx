import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import type { i18n as I18n } from 'i18next';
import type { ApiClient, KeadaanAkunUpstream, KesehatanUpstreamPool } from '../../api/client';
import { StatusLabel, type StatusLabelTone } from '../../components/m3/StatusLabel';
import { useFormatter } from '../../i18n/useFormatter';
import { useQuery } from '../common/useQuery';

/**
 * Keadaan kesehatan satu akun (upstream pool), ADR-0014 D3: `tertutup` = sehat, `istirahat` setelah
 * 429 atau kuota provider habis, `terbuka` = pemutus sirkuit terbuka, `setengah_terbuka` = satu
 * request sedang menguji akun. Teks selalu menyebut keadaannya, jadi warna bukan satu-satunya penanda.
 */

const TONE: Record<KeadaanAkunUpstream, StatusLabelTone> = {
  tertutup: 'success',
  istirahat: 'warning',
  terbuka: 'error',
  setengah_terbuka: 'info',
};

const ALASAN_DIKENAL: ReadonlySet<string> = new Set([
  'rate_limit',
  'kuota_provider',
  'auth',
  'gagal_sementara',
]);

function tDynamic(instance: I18n, key: string, vars: Record<string, unknown> = {}): string {
  return (instance.t as (k: string, o?: Record<string, unknown>) => string)(key, vars);
}

/**
 * Label pendek keadaan. `sampai` membedakan tiga hal: `undefined` = batas waktu tidak diketahui
 * (dasbor tidak memuatnya), jadi label polos; `null` atau waktu yang sudah lewat = masa istirahat
 * atau terbuka sudah berakhir; waktu mendatang = tampil "sampai ...".
 */
export function KeadaanLabel({
  keadaan,
  sampai,
}: {
  keadaan: KeadaanAkunUpstream;
  sampai?: string | null;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const fmt = useFormatter();
  // Dibaca sekali saat dipasang: label tidak berdetak, dan layar memuat ulang untuk pembacaan baru.
  const [now] = useState(() => Date.now());
  let teks = tDynamic(i18n, `akun.keadaan.${keadaan}`);
  if (sampai !== undefined && (keadaan === 'istirahat' || keadaan === 'terbuka')) {
    const berlaku = sampai !== null && Date.parse(sampai) > now;
    const waktu = berlaku ? fmt.tanggalWaktu(sampai) : '';
    if (keadaan === 'istirahat') {
      teks = berlaku
        ? t('akun.keadaan.istirahat_sampai', { waktu })
        : t('akun.keadaan.istirahat_selesai');
    } else {
      teks = berlaku
        ? t('akun.keadaan.terbuka_sampai', { waktu })
        : t('akun.keadaan.terbuka_menunggu');
    }
  }
  return <StatusLabel tone={TONE[keadaan]}>{teks}</StatusLabel>;
}

/** Label dan, bila `detail`, kalimat penjelas serta penyebab terakhir. */
export function KesehatanTampil({
  data,
  detail = false,
}: {
  data: KesehatanUpstreamPool;
  detail?: boolean;
}): ReactNode {
  const { t, i18n } = useTranslation();
  const alasan =
    data.alasan === null
      ? null
      : ALASAN_DIKENAL.has(data.alasan)
        ? tDynamic(i18n, `akun.alasan.${data.alasan}`)
        : t('akun.alasan.lainnya');
  return (
    <div className="flex flex-col items-start gap-1">
      <KeadaanLabel keadaan={data.keadaan} sampai={data.sampai} />
      {detail ? (
        <>
          <p className="typescale-body-small text-on-surface-variant">
            {tDynamic(i18n, `akun.penjelasan.${data.keadaan}`)}
          </p>
          {alasan !== null && data.keadaan !== 'tertutup' ? (
            <p className="typescale-body-small text-on-surface-variant">
              {t('akun.alasan.label', { alasan })}
            </p>
          ) : null}
        </>
      ) : null}
    </div>
  );
}

/**
 * Membaca keadaan akun dan menampilkannya. Bacaan gagal (misalnya 503 saat Redis tidak tersedia)
 * hanya mengganti label ini dengan "tidak tersedia"; layar di sekitarnya tetap jalan.
 * `reloadKey` berubah memicu bacaan ulang (misalnya sesudah override secret, yang mereset keadaan).
 */
export function KesehatanAkun({
  client,
  poolId,
  detail = false,
  reloadKey = 0,
}: {
  client: ApiClient;
  poolId: string;
  detail?: boolean;
  reloadKey?: number;
}): ReactNode {
  const { t } = useTranslation();
  const query = useQuery<KesehatanUpstreamPool>(
    (signal) => client.getUpstreamPoolKesehatan(poolId, { signal }),
    `kesehatan:${poolId}:${reloadKey}`,
  );
  if (query.status === 'loading') {
    return <span className="text-on-surface-variant">{t('akun.keadaan.memuat')}</span>;
  }
  if (query.status === 'error') {
    return <StatusLabel tone="neutral">{t('akun.keadaan.tidak_tersedia')}</StatusLabel>;
  }
  return <KesehatanTampil data={query.data} detail={detail} />;
}
