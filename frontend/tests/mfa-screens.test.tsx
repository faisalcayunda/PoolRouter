import { describe, expect, it, vi } from 'vitest';
import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MfaCodeScreen } from '../src/features/auth/MfaCodeScreen';
import { renderWithI18n } from './render';

describe('MFA code screen (AC-29)', () => {
  it('accepts a recovery code with or without spaces', async () => {
    const onSubmit = vi.fn();
    renderWithI18n(<MfaCodeScreen onSubmit={onSubmit} />);
    // S17 has one screen with two modes: the link switches to the 10-character recovery field.
    await userEvent.click(screen.getByRole('button', { name: 'Pakai kode pemulihan' }));
    const field = screen.getByRole('textbox', { name: 'Kode pemulihan' });
    await userEvent.type(field, 'con toh-aaa2');
    await userEvent.click(screen.getByRole('button', { name: 'Verifikasi' }));
    expect(onSubmit).toHaveBeenCalledWith('CONTOHAAA2');
  });

  it('gives the 6-digit login field numeric, one-time-code attributes', () => {
    renderWithI18n(<MfaCodeScreen />);
    const login = screen.getByRole('textbox', { name: 'Kode authenticator' });
    expect(login).toHaveAttribute('inputmode', 'numeric');
    expect(login).toHaveAttribute('autocomplete', 'one-time-code');
    expect(login).toHaveAttribute('maxlength', '6');
    expect(login.className).toContain('font-code');
  });

  it('keeps the submit button disabled until 6 digits and submits with Enter', async () => {
    const onSubmit = vi.fn();
    renderWithI18n(<MfaCodeScreen onSubmit={onSubmit} />);
    const field = screen.getByRole('textbox', { name: 'Kode authenticator' });
    expect(screen.getByRole('button', { name: 'Verifikasi' })).toBeDisabled();
    await userEvent.type(field, '12345{Enter}');
    expect(onSubmit).not.toHaveBeenCalled();
    await userEvent.type(field, '6{Enter}');
    expect(onSubmit).toHaveBeenCalledWith('123456');
  });

  it('renders an error as an assertive alert', () => {
    renderWithI18n(
      <MfaCodeScreen error="Kode tidak cocok atau sesi sudah habis. Coba lagi, atau kembali ke login." />,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveAttribute('aria-live', 'assertive');
    expect(alert).toHaveTextContent('Kode tidak cocok');
  });

  it('moves focus to the heading on mount and when switching to recovery mode', async () => {
    renderWithI18n(<MfaCodeScreen />);
    expect(screen.getByRole('heading', { level: 1, name: 'Verifikasi dua langkah' })).toHaveFocus();
    await userEvent.click(screen.getByRole('button', { name: 'Pakai kode pemulihan' }));
    expect(
      screen.getByRole('heading', { level: 1, name: 'Masukkan kode pemulihan' }),
    ).toHaveFocus();
  });

  it('back to login is a button that calls onBack', async () => {
    const onBack = vi.fn();
    renderWithI18n(<MfaCodeScreen onBack={onBack} />);
    await userEvent.click(screen.getByRole('button', { name: 'Kembali ke login' }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });
});
