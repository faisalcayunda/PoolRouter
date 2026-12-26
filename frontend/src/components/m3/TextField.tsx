import {
  FieldError,
  Input,
  Label,
  TextArea as RacTextArea,
  TextField as RacTextField,
  Text,
  type FieldErrorProps,
  type InputProps,
  type LabelProps,
  type TextAreaProps as RacTextAreaProps,
  type TextFieldProps as RacTextFieldProps,
} from 'react-aria-components';
import type { ReactNode } from 'react';
import { cx } from './cx';

const FIELD =
  'typescale-body-medium h-10 w-full rounded-extra-small border border-outline bg-surface-container-lowest px-3 py-2 text-on-surface outline-none ' +
  'placeholder:text-placeholder data-[focused]:border-accent data-[focused]:outline-2 data-[focused]:outline-offset-2 data-[focused]:outline-accent data-[disabled]:bg-surface-container data-[disabled]:text-on-surface-variant read-only:bg-surface-container read-only:text-on-surface-variant data-[invalid]:border-error';

export interface TextFieldProps extends Omit<RacTextFieldProps, 'className'> {
  className?: string;
  /** Label content comes from the catalog at the usage site; it is never hardcoded here. */
  label?: ReactNode;
  description?: ReactNode;
  /** Hint shown inside an empty field (Penpot S11 search box); never a substitute for the label. */
  placeholder?: string;
  /** RAC renders FieldError only when validation fails (ADR-0003 7.6). */
  errorMessage?: ReactNode;
  /** Extra classes for the `input` element, e.g. the monospaced one-time-code look. */
  inputClassName?: string;
  /** Extra classes for the description text (the slot itself is unstyled). */
  descriptionClassName?: string;
}

/** Kolom teks (DESIGN.md): tinggi 40 (44 pada penunjuk kasar), radius 6, border `outline`, fokus 2 px biru; teks bantuan body small `ink-muted`. */
export function TextField({
  label,
  description,
  errorMessage,
  placeholder,
  className,
  inputClassName,
  descriptionClassName,
  ...props
}: TextFieldProps) {
  return (
    <RacTextField {...props} className={cx('flex flex-col gap-1', className)}>
      {label ? <Label className="typescale-label-large text-on-surface">{label}</Label> : null}
      <Input className={cx(FIELD, inputClassName)} placeholder={placeholder} />
      {description ? (
        <Text
          slot="description"
          className={cx('typescale-body-small text-on-surface-variant', descriptionClassName)}
        >
          {description}
        </Text>
      ) : null}
      <FieldError>{errorMessage}</FieldError>
    </RacTextField>
  );
}

export interface TextAreaProps extends Omit<RacTextFieldProps, 'className'> {
  className?: string;
  label?: ReactNode;
  description?: ReactNode;
  errorMessage?: ReactNode;
  /** Tinggi awal dalam baris teks. */
  rows?: RacTextAreaProps['rows'];
  /** Kelas tambahan untuk elemen `textarea`, mis. `font-code` untuk JSON (ADR-0008 2.3). */
  textAreaClassName?: string;
}

/**
 * M3 multiline text field (outlined), used for notes and long values in F0.
 * Prop field (value, onChange, isInvalid, name) diteruskan ke `TextField` RAC, bukan ke
 * `textarea`-nya, supaya validasi, `aria-describedby`, dan `FieldError` bekerja seperti `TextField`.
 */
export function TextArea({
  label,
  description,
  errorMessage,
  className,
  rows,
  textAreaClassName,
  ...props
}: TextAreaProps) {
  return (
    <RacTextField {...props} className={cx('flex flex-col gap-1', className)}>
      {label ? <Label className="typescale-label-large text-on-surface">{label}</Label> : null}
      <RacTextArea
        rows={rows}
        className={cx(FIELD, 'h-auto min-h-24 resize-y', textAreaClassName)}
      />
      {description ? (
        <Text slot="description" className="typescale-body-small text-on-surface-variant">
          {description}
        </Text>
      ) : null}
      <FieldError>{errorMessage}</FieldError>
    </RacTextField>
  );
}

/** Slot passthroughs so usage sites can compose without re-importing RAC. */
export const TextFieldLabel = Label as (p: LabelProps) => ReactNode;
export const TextFieldInput = Input as (p: InputProps) => ReactNode;
export const TextFieldError = FieldError as (p: FieldErrorProps) => ReactNode;
