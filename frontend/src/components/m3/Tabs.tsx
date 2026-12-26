import {
  Tab as RacTab,
  TabList as RacTabList,
  TabPanel as RacTabPanel,
  Tabs as RacTabs,
  type TabListProps,
  type TabPanelProps,
  type TabProps,
  type TabsProps,
} from 'react-aria-components';
import { cx } from './cx';

export function Tabs({
  className,
  ...props
}: Omit<TabsProps, 'className'> & { className?: string }) {
  return <RacTabs {...props} className={cx('flex flex-col gap-2', className)} />;
}

/** Tab teks: label large, aktif navy di atas `accent-container` dengan radius 8, tanpa indikator yang bergeser; berpindah tab seketika. */
export function TabList({
  className,
  ...props
}: Omit<TabListProps<object>, 'className'> & { className?: string }) {
  return (
    <RacTabList
      {...props}
      className={cx(
        'flex items-stretch gap-1 overflow-x-auto border-b border-outline-variant pb-2',
        className,
      )}
    />
  );
}

export function Tab({ className, ...props }: Omit<TabProps, 'className'> & { className?: string }) {
  return (
    <RacTab
      {...props}
      className={cx(
        'm3-state m3-focus typescale-label-large relative cursor-pointer rounded-small px-4 py-2 text-on-surface-variant outline-none select-none',
        'data-[selected]:bg-accent-container data-[selected]:text-brand-navy',
        className,
      )}
    />
  );
}

export function TabPanel({
  className,
  ...props
}: Omit<TabPanelProps, 'className'> & { className?: string }) {
  return (
    <RacTabPanel
      {...props}
      className={cx(
        'typescale-body-medium py-2 text-on-surface outline-none',
        // `shouldForceMount` menyisakan panel tak aktif di DOM (hanya `inert`); sembunyikan dari layar.
        'data-[inert]:hidden',
        className,
      )}
    />
  );
}
