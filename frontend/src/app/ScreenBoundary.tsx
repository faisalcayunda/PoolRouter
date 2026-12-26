import { Component, type ErrorInfo, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../components/m3/Button';
import { InlineAlert } from '../components/m3/InlineAlert';

/**
 * Per-screen error boundary (React 19 has no hook equivalent). A throw while rendering one screen
 * keeps the shell — drawer, top bar, navigation — alive and shows a panel in the content area
 * instead of blanking the console. The parent remounts it with `key={pathname}`, so navigating to
 * another screen clears the failure.
 */
interface ScreenBoundaryProps {
  children: ReactNode;
}

interface ScreenBoundaryState {
  failed: boolean;
}

export class ScreenBoundary extends Component<ScreenBoundaryProps, ScreenBoundaryState> {
  state: ScreenBoundaryState = { failed: false };

  static getDerivedStateFromError(): ScreenBoundaryState {
    return { failed: true };
  }

  componentDidCatch(error: unknown, info: ErrorInfo): void {
    // No telemetry backend in the console; the browser console keeps the component stack.
    console.error('screen render failed', error, info.componentStack);
  }

  render(): ReactNode {
    return this.state.failed ? <ScreenCrash /> : this.props.children;
  }
}

function ScreenCrash(): ReactNode {
  const { t } = useTranslation();
  return (
    <InlineAlert
      tone="error"
      live="assertive"
      heading={t('common.error.screen_crashed.title')}
      action={
        <Button variant="text" onPress={() => window.location.reload()}>
          {t('common.error.screen_crashed.reload')}
        </Button>
      }
    >
      {t('common.error.screen_crashed.body')}
    </InlineAlert>
  );
}
