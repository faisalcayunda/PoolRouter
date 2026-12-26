import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../../components/m3/Button';
import { TextField } from '../../components/m3/TextField';
import { CODE_INPUT_CLASS } from './AuthShell';
import type { JenisKode } from './kodeMfa';

interface Props {
  jenis: JenisKode;
  value: string;
  onChange: (value: string) => void;
  /** Tanpa ini tombol "Pakai kode pemulihan" tidak ada (mis. buat ulang kode pemulihan hanya menerima TOTP). */
  onJenisChange?: (jenis: JenisKode) => void;
  isDisabled?: boolean;
  /** Ganti label bawaan, mis. "Kode dari authenticator" pada langkah pendaftaran. */
  label?: string;
}

/** Kolom kode MFA: 6 digit TOTP atau, bila diizinkan, kode pemulihan 10 karakter. */
export function KodeMfaField({
  jenis,
  value,
  onChange,
  onJenisChange,
  isDisabled,
  label,
}: Props): ReactNode {
  const { t } = useTranslation();
  const totp = jenis === 'totp';
  return (
    <div className="flex flex-col gap-2">
      <TextField
        label={
          label ?? t(totp ? 'auth.mfa.code.field_label' : 'auth.mfa.code.recovery_field_label')
        }
        inputMode={totp ? 'numeric' : 'text'}
        autoComplete={totp ? 'one-time-code' : 'off'}
        maxLength={totp ? 6 : 12}
        pattern={totp ? '[0-9]{6}' : undefined}
        spellCheck="false"
        inputClassName={CODE_INPUT_CLASS}
        isDisabled={isDisabled}
        value={value}
        onChange={onChange}
      />
      {onJenisChange ? (
        <Button
          variant="text"
          className="self-start"
          isDisabled={isDisabled}
          onPress={() => {
            onJenisChange(totp ? 'pemulihan' : 'totp');
            onChange('');
          }}
        >
          {t(totp ? 'auth.mfa.code.use_recovery' : 'auth.mfa.code.use_totp')}
        </Button>
      ) : null}
    </div>
  );
}
