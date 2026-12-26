import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { TextField } from '../../components/m3/TextField';
import { Button } from '../../components/m3/Button';
import { InlineAlert } from '../../components/m3/InlineAlert';
import { AuthCard, CODE_INPUT_CLASS } from './AuthShell';

export interface MfaCodeScreenProps {
  username?: string;
  onSubmit?: (code: string) => void | Promise<void>;
  onBack?: () => void;
  loading?: boolean;
  error?: ReactNode;
}

type Mode = 'totp' | 'recovery';

/** S17: kode authenticator (6 digit) atau, dalam mode pemulihan, kode 10 karakter. */
export function MfaCodeScreen({
  username,
  onSubmit,
  onBack,
  loading = false,
  error = null,
}: MfaCodeScreenProps): ReactNode {
  const { t } = useTranslation();
  const [mode, setMode] = useState<Mode>('totp');
  const [code, setCode] = useState('');
  // S17b menormalkan sebelum kirim: TOTP membuang spasi, kode pemulihan juga membesarkan huruf.
  const normalized =
    mode === 'totp' ? code.replace(/\s+/g, '') : code.toUpperCase().replace(/[\s-]/g, '');
  const valid = normalized.length === (mode === 'totp' ? 6 : 10);

  const switchMode = () => {
    setMode(mode === 'totp' ? 'recovery' : 'totp');
    setCode('');
  };
  const kirim = (event: FormEvent) => {
    event.preventDefault();
    if (loading || !valid) return;
    void onSubmit?.(normalized);
  };

  return (
    <AuthCard
      focusKey={mode}
      title={t(mode === 'totp' ? 'auth.mfa.code.title' : 'auth.mfa.code.recovery_title')}
      description={
        mode === 'totp'
          ? username
            ? t('auth.mfa.code.subtitle', { username })
            : t('auth.mfa.code.subtitle_anonim')
          : t('auth.mfa.code.recovery_subtitle')
      }
    >
      <form onSubmit={kirim} className="flex flex-col gap-6">
        <TextField
          label={t(
            mode === 'totp' ? 'auth.mfa.code.field_label' : 'auth.mfa.code.recovery_field_label',
          )}
          inputMode={mode === 'totp' ? 'numeric' : 'text'}
          autoComplete={mode === 'totp' ? 'one-time-code' : 'off'}
          maxLength={mode === 'totp' ? 6 : 12}
          pattern={mode === 'totp' ? '[0-9]{6}' : undefined}
          spellCheck="false"
          inputClassName={CODE_INPUT_CLASS}
          value={code}
          onChange={(value) => setCode(value)}
        />
        {error ? (
          <InlineAlert tone="error" live="assertive" className="auth-muncul">
            {error}
          </InlineAlert>
        ) : null}
        <div className="flex flex-col gap-2">
          <Button
            type="submit"
            variant="filled"
            className="auth-tekan h-12! w-full"
            isDisabled={loading || !valid}
          >
            {loading ? t('auth.mfa.code.verifying') : t('auth.mfa.code.submit')}
          </Button>
          <Button variant="outlined" className="auth-tekan w-full" onPress={switchMode}>
            {t(mode === 'totp' ? 'auth.mfa.code.use_recovery' : 'auth.mfa.code.use_totp')}
          </Button>
          <Button variant="text" className="auth-tekan w-full" onPress={onBack}>
            {t('auth.mfa.code.back_to_login')}
          </Button>
        </div>
      </form>
    </AuthCard>
  );
}

export default MfaCodeScreen;
