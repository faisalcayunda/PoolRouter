import type { ReactNode } from 'react';
import TOCDesktop from '@theme-original/DocItem/TOC/Desktop';
import PanelToggle from '@site/src/components/PanelToggle';

// Wrap swizzle: adds the "Di halaman ini" header row with the hide button above the stock TOC.
export default function TOCDesktopWrapper(props: Record<string, unknown>): ReactNode {
  return (
    <div className="pr-toc">
      <div className="pr-panel-head pr-panel-head--toc">
        <span className="pr-panel-label">Di halaman ini</span>
        <PanelToggle panel="toc" controls="pr-toc-panel" />
      </div>
      <div id="pr-toc-panel" className="pr-toc__body">
        <TOCDesktop {...props} />
      </div>
    </div>
  );
}
