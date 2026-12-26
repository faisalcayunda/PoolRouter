import { useEffect, useRef, type ReactNode } from 'react';
import { InlineAlert } from '../../components/m3/InlineAlert';

/**
 * Galat permintaan di dalam badan dialog. Dirender di atas isi badan, dan begitu muncul digulirkan ke
 * tampilan, supaya admin yang sudah menggulir ke bawah tetap melihatnya tanpa mencarinya. `role="alert"`
 * datang dari `InlineAlert`, jadi pembaca layar juga membacakannya.
 */
export function RequestError({ children }: { children: ReactNode }): ReactNode {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current?.scrollIntoView?.({ block: 'nearest' });
  }, []);
  return (
    <div ref={ref} data-testid="request-error">
      <InlineAlert tone="error">{children}</InlineAlert>
    </div>
  );
}
