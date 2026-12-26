import type { ReactNode } from 'react';
import Desktop from '@theme-original/DocSidebar/Desktop';
import PanelToggle from '@site/src/components/PanelToggle';

// Wrap swizzle: adds the "Navigasi" header row with the collapse button above the stock sidebar.
export default function DesktopWrapper(props: Record<string, unknown>): ReactNode {
  return (
    <div className="pr-side">
      <div className="pr-panel-head">
        <span className="pr-panel-label">Navigasi</span>
        <PanelToggle panel="sidebar" controls="pr-sidebar-panel" />
      </div>
      <div id="pr-sidebar-panel" className="pr-side__body">
        <Desktop {...props} />
      </div>
    </div>
  );
}
