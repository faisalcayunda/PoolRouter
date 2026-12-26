import {
  DialogTrigger as RacDialogTrigger,
  Heading,
  Modal,
  Dialog as RacDialog,
  Text,
  type ModalOverlayProps,
} from 'react-aria-components';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { cx } from './cx';
import { IconButton } from './IconButton';
import { Icon, icons } from '../../icons';

export interface DialogProps extends ModalOverlayProps {
  /** Dialog title; the caller supplies catalog text (Addendum A 4). */
  title: ReactNode;
  /** Optional visually hidden description for aria-describedby. */
  description?: ReactNode;
  variant?: 'basic' | 'full-screen';
  /** Accessible name of the close button; catalog text, never empty (§7.5). */
  closeLabel: string;
  /** Awalan nama region isi dialog saat meluap, mis. "Isi dialog"; teks katalog (Addendum A 4). */
  scrollLabel: string;
  /** `alertdialog` for dialogs that must be answered, such as the one-time recovery codes. */
  role?: 'dialog' | 'alertdialog';
  /**
   * Wilayah tetap di antara badan yang di-scroll dan baris aksi, mis. field alasan wajib: tetap
   * terlihat bersama tombol konfirmasi. Pemanggil menjaganya ringkas (satu field, teks bantu satu baris).
   */
  controls?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
}

type ScrollCue = 'none' | 'bottom' | 'top' | 'both';

/**
 * Isi dialog yang bisa di-scroll. Judul, tombol tutup dan baris aksi ada di luarnya, jadi tidak pernah
 * ikut terscroll keluar layar. Hanya saat isinya benar-benar meluap, badan menjadi region berlabel
 * yang bisa difokus (`tabIndex` 0, supaya papan ketik bisa menggulirnya) dan memberi isyarat
 * memudar di tepi yang masih punya isi (`data-scrollable`); tanpa animasi.
 */
function DialogBody({ children, scrollLabel }: { children: ReactNode; scrollLabel: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [cue, setCue] = useState<ScrollCue>('none');
  // Nama region = "<awalan> <judul dialog>" dari teks judul yang sudah dirender (judul bisa berupa
  // elemen, bukan string). Awalan membuatnya berbeda dari label field di dalam dialog: tanpa itu,
  // `getByLabel("Alasan ...")` dan pembaca layar menemukan region dan field dengan nama yang sama.
  const [label, setLabel] = useState('');
  const measure = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    const heading = el
      .closest('[role="dialog"], [role="alertdialog"]')
      ?.querySelector('[slot="title"]');
    setLabel(`${scrollLabel} ${heading?.textContent?.trim() ?? ''}`.trim());
    const overflow = el.scrollHeight - el.clientHeight > 1;
    if (!overflow) return setCue('none');
    const atTop = el.scrollTop <= 1;
    const atEnd = el.scrollTop + el.clientHeight >= el.scrollHeight - 1;
    setCue(atTop ? 'bottom' : atEnd ? 'top' : 'both');
  }, [scrollLabel]);
  useEffect(() => {
    measure();
    const el = ref.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    for (const child of Array.from(el.children)) observer.observe(child);
    return () => observer.disconnect();
  }, [measure, children]);
  const scrollable = cue !== 'none';
  return (
    <div
      ref={ref}
      data-testid="dialog-body"
      onScroll={measure}
      {...(scrollable
        ? { tabIndex: 0, role: 'region', 'aria-label': label, 'data-scrollable': cue }
        : {})}
      className={cx(
        'typescale-body-medium m3-dialog-body min-h-0 flex-1 overflow-y-auto overscroll-contain text-on-surface-variant',
        scrollable && 'm3-focus',
      )}
    >
      {children}
    </div>
  );
}

/**
 * M3 dialog (basic and full-screen) with scrim, focus trap and Esc dismissal.
 * Full-screen covers the viewport below the expanded window size class (§7.1).
 *
 * Open state belongs to the caller: `DialogTrigger` around it, or `isOpen` +
 * `onOpenChange` for a controlled dialog. Every dismissal (Esc, scrim, close
 * button) funnels through that one callback. `isDismissable={false}` hides the
 * close button and blocks Esc and the scrim, so only the footer can exit.
 */
export function Dialog({
  title,
  description,
  variant = 'basic',
  closeLabel,
  scrollLabel,
  role = 'dialog',
  isDismissable = true,
  controls,
  footer,
  children,
  ...props
}: DialogProps) {
  return (
    <Modal
      {...props}
      isDismissable={isDismissable}
      className={cx(
        'fixed inset-0 z-50 flex bg-scrim/40 data-[entering]:animate-none data-[exiting]:animate-none',
        // Section 4: the dialog is at most the viewport width minus 48 px.
        variant === 'basic' ? 'items-center justify-center p-6' : 'items-stretch justify-stretch',
      )}
    >
      <RacDialog
        role={role}
        className={cx(
          'm3-focus flex flex-col border border-outline-variant bg-surface-container-lowest text-on-surface shadow-level3 outline-none',
          variant === 'basic'
            ? 'max-h-[calc(100dvh-48px)] w-full max-w-[560px] rounded-large p-6'
            : 'h-full w-full rounded-none',
        )}
      >
        {({ close }) => (
          <>
            <div className="flex shrink-0 items-start justify-between gap-2">
              <Heading slot="title" level={2} className="typescale-headline-small text-brand-navy">
                {title}
              </Heading>
              {isDismissable ? (
                <IconButton aria-label={closeLabel} icon-position="end" onPress={close}>
                  <Icon icon={icons.close} />
                </IconButton>
              ) : null}
            </div>
            {description ? (
              <Text slot="description" className="typescale-body-medium text-on-surface-variant">
                {description}
              </Text>
            ) : null}
            <DialogBody scrollLabel={scrollLabel}>{children}</DialogBody>
            {controls ? (
              <div
                data-testid="dialog-controls"
                className="mt-3 shrink-0 border-t border-outline-variant pt-3"
              >
                {controls}
              </div>
            ) : null}
            {footer ? (
              <div data-testid="dialog-actions" className="mt-4 flex shrink-0 justify-end gap-2">
                {footer}
              </div>
            ) : null}
          </>
        )}
      </RacDialog>
    </Modal>
  );
}

/** Convenience wrapper so dialogs can be opened by a trigger button. */
export function DialogTrigger(props: React.ComponentProps<typeof RacDialogTrigger>) {
  return <RacDialogTrigger {...props} />;
}
