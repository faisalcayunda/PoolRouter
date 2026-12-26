import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { cx } from '../../components/m3/cx';
import { Icon, icons } from '../../icons';

export type EnrollmentStep = 1 | 2 | 3;

const STEP_KEYS = [
  'auth.mfa.steps.password',
  'auth.mfa.steps.scan',
  'auth.mfa.steps.recovery',
] as const;

/**
 * Visible stepper for the three enrollment steps. The current step carries `aria-current="step"`,
 * finished steps show a check (and a hidden "selesai" for screen readers), later steps are outlined.
 */
export function EnrollmentStepper({ current }: { current: EnrollmentStep }): ReactNode {
  const { t } = useTranslation();
  return (
    <ol aria-label={t('auth.mfa.steps.aria')} className="grid grid-cols-3 gap-2">
      {STEP_KEYS.map((key, index) => {
        const number = index + 1;
        const state = number < current ? 'done' : number === current ? 'current' : 'upcoming';
        return (
          <li
            key={key}
            aria-current={state === 'current' ? 'step' : undefined}
            data-state={state}
            className="relative flex flex-col items-center gap-1.5 text-center"
          >
            {number < STEP_KEYS.length ? (
              <span
                aria-hidden="true"
                className={cx(
                  'absolute top-3.5 left-[calc(50%+20px)] h-0.5 w-[calc(100%-40px+0.5rem)] -translate-y-1/2',
                  state === 'done' ? 'bg-primary' : 'bg-outline-variant',
                )}
              />
            ) : null}
            <span
              aria-hidden="true"
              className={cx(
                'typescale-label-large relative flex h-7 w-7 items-center justify-center rounded-full',
                state === 'upcoming'
                  ? 'border border-outline bg-surface-container-lowest text-on-surface-variant'
                  : 'bg-primary text-on-primary',
                state === 'current' && 'ring-2 ring-accent ring-offset-2',
              )}
            >
              {state === 'done' ? <Icon icon={icons.check} className="h-4.5 w-4.5" /> : number}
            </span>
            <span
              className={cx(
                'typescale-label-medium',
                state === 'current' ? 'text-brand-navy' : 'text-on-surface-variant',
              )}
            >
              {t(key)}
              {state === 'done' ? (
                <span className="sr-only"> ({t('auth.mfa.steps.done')})</span>
              ) : null}
            </span>
          </li>
        );
      })}
    </ol>
  );
}
