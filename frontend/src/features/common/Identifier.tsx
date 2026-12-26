import type { ReactNode } from 'react';
import { cx } from '../../components/m3/cx';

/**
 * Pengenal (UUID, request id) dalam mono. Titik patah disediakan setelah tiap tanda hubung supaya
 * ID 36 karakter terlipat di batas segmen, bukan di tengah segmen; `overflow-wrap: anywhere`
 * tinggal jadi jaring pengaman untuk segmen terpanjang pada layar sempit.
 */
export function Identifier({
  children,
  className,
}: {
  children: string;
  className?: string;
}): ReactNode {
  const parts = children.split('-');
  return (
    <span className={cx('font-code [overflow-wrap:anywhere]', className)}>
      {parts.map((part, i) => (
        <span key={i} className="contents">
          {i > 0 ? (
            <>
              {'-'}
              <wbr />
            </>
          ) : null}
          {part}
        </span>
      ))}
    </span>
  );
}
