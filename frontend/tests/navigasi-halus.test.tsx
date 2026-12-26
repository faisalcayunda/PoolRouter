import { startTransition, useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AppShell } from '../src/app/AppShell';
import { RoutedScreens, preloadRoute } from '../src/app/routes';
import { LoadingState } from '../src/features/common/page';
import { renderWithI18n } from './render';

const pemuat = vi.hoisted(() => {
  let lepas: () => void = () => {};
  const tertahan = new Promise<void>((r) => {
    lepas = r;
  });
  return { kuota: vi.fn(), dashboard: vi.fn(), tertahan, lepas: () => lepas() };
});

vi.mock('../src/features/quota/QuotaScreen', () => {
  pemuat.kuota();
  return { QuotaScreen: () => <p>layar kuota</p> };
});
vi.mock('../src/features/dashboard/DashboardScreen', async () => {
  pemuat.dashboard();
  await pemuat.tertahan;
  return { DashboardScreen: () => <p>layar dashboard</p> };
});
vi.mock('../src/features/alert/AlertThresholdScreen', () => ({
  AlertThresholdScreen: () => <p>layar alert</p>,
}));

const PERAN = { role: 'platform_admin' } as const;
const user = userEvent.setup({ delay: null });

function setLarge() {
  window.matchMedia = ((query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
}

describe('navigasi halus', () => {
  it('mengunduh chunk layar saat link nav di-hover, sebelum diklik', async () => {
    setLarge();
    renderWithI18n(
      <AppShell pathname="/alert" {...PERAN}>
        <p>isi</p>
      </AppShell>,
    );
    expect(pemuat.kuota).not.toHaveBeenCalled();
    await user.hover(screen.getByRole('link', { name: /^kuota/i }));
    await vi.waitFor(() => expect(pemuat.kuota).toHaveBeenCalledTimes(1));
  });

  it('preloadRoute mengabaikan path tanpa chunk dan tidak melempar', () => {
    expect(() => preloadRoute('/tidak-ada')).not.toThrow();
    expect(() => preloadRoute('/')).not.toThrow();
  });

  it('layar lama tetap tampil sampai chunk layar baru siap', async () => {
    function Harness() {
      const [path, setPath] = useState('/alert');
      return (
        <>
          <button onClick={() => startTransition(() => setPath('/dashboard'))}>pindah</button>
          <RoutedScreens pathname={path} search="" {...PERAN} />
        </>
      );
    }
    render(<Harness />);
    expect(await screen.findByText('layar alert')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'pindah' }));
    expect(screen.getByText('layar alert')).toBeInTheDocument();
    expect(screen.queryByText('layar dashboard')).not.toBeInTheDocument();

    await act(async () => pemuat.lepas());
    expect(await screen.findByText('layar dashboard')).toBeInTheDocument();
    expect(screen.queryByText('layar alert')).not.toBeInTheDocument();
  });

  it('keadaan memuat baru tampak setelah jeda dan menyimpan tinggi minimum', () => {
    render(<LoadingState label="Memuat" />);
    const status = screen.getByRole('status');
    expect(status).toHaveClass('m3-muat-tunda', 'min-h-64');
  });
});
