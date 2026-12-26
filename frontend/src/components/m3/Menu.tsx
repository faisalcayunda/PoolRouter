import {
  Menu as RacMenu,
  Header,
  MenuItem as RacMenuItem,
  MenuSection as RacMenuSection,
  MenuTrigger as RacMenuTrigger,
  Popover,
  Separator,
  type MenuItemProps,
  type MenuProps as RacMenuProps,
  type MenuSectionProps,
  type MenuTriggerProps,
} from 'react-aria-components';
import type { ReactNode } from 'react';
import { cx } from './cx';

export function MenuTrigger({ children, ...props }: MenuTriggerProps & { children: ReactNode }) {
  return <RacMenuTrigger {...props}>{children}</RacMenuTrigger>;
}

export interface MenuProps<T extends object = object> extends Omit<RacMenuProps<T>, 'className'> {
  className?: string;
  children: ReactNode;
}

/** M3 menu inside a popover; keyboard: arrows navigate, Enter selects, Esc closes. */
export function Menu<T extends object = object>({ children, className, ...props }: MenuProps<T>) {
  return (
    <Popover
      className={cx(
        'min-w-44 rounded-medium border border-outline-variant bg-surface-container-lowest p-1 shadow-level2 outline-none',
        className,
      )}
    >
      <RacMenu
        {...props}
        className="typescale-label-large max-h-72 overflow-auto text-on-surface outline-none"
      >
        {children}
      </RacMenu>
    </Popover>
  );
}

export function MenuItem({
  className,
  ...props
}: Omit<MenuItemProps, 'className'> & { className?: string }) {
  return (
    <RacMenuItem
      {...props}
      className={cx(
        'typescale-body-medium flex cursor-pointer items-center gap-3 rounded-small px-3 py-2 text-on-surface outline-none select-none',
        'data-[focused]:bg-surface-container data-[disabled]:text-on-surface/38 data-[focus-visible]:outline-solid data-[focus-visible]:outline-2 data-[focus-visible]:-outline-offset-2 data-[focus-visible]:outline-accent',
        className,
      )}
    />
  );
}

/**
 * A labelled group of items. Pass `selectionMode="single"` for a radio group (the language choice):
 * the checked item reports `menuitemradio` + `aria-checked` to assistive technology.
 */
export function MenuSection<T extends object = object>({
  title,
  children,
  ...props
}: Omit<MenuSectionProps<T>, 'className' | 'children'> & {
  title: ReactNode;
  children: ReactNode;
}) {
  return (
    <RacMenuSection {...props}>
      <Header className="typescale-label-medium px-3 pt-2 pb-1 text-on-surface-variant">
        {title}
      </Header>
      {children}
    </RacMenuSection>
  );
}

export function MenuSeparator() {
  return <Separator className="mx-2 my-1 h-px border-t border-outline-variant" />;
}
