import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

/**
 * Aturan komponen DESIGN.md (navy dan biru interaksi). Dibaca dari sumber seperti `catalog.test.ts`:
 * kelas Tailwind tidak punya efek di jsdom. Biru `accent` hanya untuk yang bisa diklik, fokus, atau
 * terpilih; teks di atas `accent-container` selalu navy; judul navy.
 */
const HERE = dirname(fileURLToPath(import.meta.url));
const src = (file: string) => readFileSync(join(HERE, file), 'utf8');

describe('interaction blue is never decoration (DESIGN.md)', () => {
  it('no component references the retired primary-text, tertiary or secondary-container-as-lime roles', () => {
    for (const file of readdirSync(HERE).filter(
      (f) => f.endsWith('.tsx') && !f.includes('.test.'),
    )) {
      const s = src(file);
      expect(s, file).not.toContain('primary-text');
      expect(s, file).not.toContain('tertiary');
    }
  });

  it('CircularProgress draws in accent', () => {
    expect(src('CircularProgress.tsx')).toContain('text-accent');
  });

  it('Radio dot and border use accent', () => {
    const s = src('Radio.tsx');
    expect(s).toContain('group-data-[selected]:border-accent');
    expect(s).toMatch(/rounded-full bg-accent opacity-0/);
  });

  it('Tabs: active tab is navy on accent-container with radius 8, no sliding indicator', () => {
    const s = src('Tabs.tsx');
    expect(s).toContain('data-[selected]:bg-accent-container data-[selected]:text-brand-navy');
    expect(s).toContain('rounded-small');
    expect(s).not.toContain('after:');
  });

  it('Checkbox and Switch fill with primary blue and an accent border', () => {
    const cb = src('Checkbox.tsx');
    expect(cb).toContain('group-data-[selected]:border-accent group-data-[selected]:bg-primary');
    expect(cb).toContain(
      'group-data-[indeterminate]:border-accent group-data-[indeterminate]:bg-primary',
    );
    expect(src('Switch.tsx')).toContain(
      'group-data-[selected]:border-accent group-data-[selected]:bg-primary',
    );
  });

  it('Switch thumb in the off position is on-surface-variant', () => {
    const s = src('Switch.tsx');
    expect(s).toContain('rounded-full bg-on-surface-variant transition-transform');
    expect(s).not.toMatch(/bg-outline(?![-\w])/);
  });

  it('DatePicker and TimeField carets are accent', () => {
    for (const file of ['DatePicker.tsx', 'TimeField.tsx']) {
      expect(src(file), file).toContain('caret-accent');
    }
  });
});

describe('radius stays on the 6 / 8 / 12 / full scale (DESIGN.md)', () => {
  it('no component or feature uses an arbitrary rounded-[Npx] value', () => {
    const roots = [HERE, join(HERE, '../../features'), join(HERE, '../../app')];
    const offenders: string[] = [];
    const walk = (dir: string) => {
      for (const e of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, e.name);
        if (e.isDirectory()) walk(full);
        else if (/\.tsx$/.test(e.name) && !/\.test\./.test(e.name)) {
          if (/rounded-\[[0-9.]+px\]/.test(readFileSync(full, 'utf8'))) offenders.push(full);
        }
      }
    };
    for (const r of roots) walk(r);
    expect(offenders).toEqual([]);
  });
});

describe('motion (DESIGN.md, Emil rules)', () => {
  it.each(['Checkbox.tsx', 'Radio.tsx', 'Switch.tsx'])(
    '%s transitions stop under reduced motion',
    (file) => {
      const s = src(file);
      const transitions = s.match(/transition-(colors|opacity|transform)/g)?.length ?? 0;
      expect(transitions).toBeGreaterThan(0);
      expect(s.match(/motion-reduce:transition-none/g)?.length ?? 0).toBe(transitions);
    },
  );

  it('components.css: indeterminate animates only transform, never width', () => {
    const css = readFileSync(join(HERE, '../../styles/m3/components.css'), 'utf8');
    const block = /@keyframes m3-indeterminate \{[\s\S]*?\n\}/.exec(css)?.[0] ?? '';
    expect(block).toContain('scaleX(');
    expect(block).not.toMatch(/width|left|margin/);
  });

  it('components.css: hover state layers are gated to fine hover pointers', () => {
    const css = readFileSync(join(HERE, '../../styles/m3/components.css'), 'utf8');
    const outside = css.replace(
      /@media \(hover: hover\) and \(pointer: fine\) \{[\s\S]*?\n\}\n/g,
      '',
    );
    expect(outside).not.toContain('data-hovered');
    expect(css).toContain('@media (pointer: coarse)');
    expect(css).toContain('min-height: 44px');
  });

  it('motion tokens use the single ease-out curve and stay under 300 ms', () => {
    const tokens = readFileSync(join(HERE, '../../styles/m3/tokens.css'), 'utf8');
    expect(tokens).toContain('--md-sys-motion-easing-standard: cubic-bezier(0.23, 1, 0.32, 1);');
    for (const m of tokens.matchAll(/--md-sys-motion-duration-[a-z0-9]+: (\d+)ms;/g)) {
      expect(Number(m[1])).toBeLessThanOrEqual(280);
    }
  });
});

describe('LinearProgress standard', () => {
  it('uses a surface-container track and an accent bar for both sizes', () => {
    const s = src('LinearProgress.tsx');
    expect(s).not.toContain('bg-secondary-container');
    expect(s).not.toMatch(/'bg-primary'/);
    expect(s).toContain("'h-1 bg-surface-container'");
    expect(s).toMatch(/'h-full',\s*'bg-accent'/);
  });
});

describe('warning border is solid', () => {
  it.each(['StatusLabel.tsx', 'InlineAlert.tsx'])('%s', (file) => {
    expect(src(file)).toMatch(/border border-warning bg-warning-container/);
    expect(src(file)).not.toMatch(/border-warning\/\d+/);
  });
});

describe('focus is always accent, 2 px', () => {
  it.each(['TextField.tsx', 'Select.tsx', 'ComboBox.tsx', 'DatePicker.tsx'])('%s', (file) => {
    const s = src(file);
    expect(s).toMatch(/outline-accent|ring-accent/);
    expect(s).not.toContain('ring-secondary');
    expect(s).not.toContain('outline-3');
  });

  it('TimeField focus border is accent', () => {
    const s = src('TimeField.tsx');
    expect(s).toContain('data-[focus-within]:border-accent');
    expect(s).not.toMatch(/border-primary(?![-\w])/);
  });
});

describe('component map', () => {
  it('NavigationDrawer is 272 px with an outline-variant right border on both variants', () => {
    const s = src('NavigationDrawer.tsx');
    expect(s).toContain('w-[272px]');
    expect(s).not.toContain('w-60');
    expect(s.match(/border-r border-outline-variant/g)?.length).toBeGreaterThanOrEqual(2);
  });

  it('Dialog title is headline-small navy and the surface uses the 12 px corner', () => {
    const s = src('Dialog.tsx');
    expect(s).toContain('typescale-headline-small');
    expect(s).toContain('rounded-large p-6');
    expect(s).not.toContain('rounded-extra-large');
  });

  it('Card container is the hairline card: radius 12 via corner-large, no resting shadow', () => {
    expect(src('Card.tsx')).toContain(
      "container: 'rounded-large border border-outline-variant bg-surface-container-lowest'",
    );
  });

  it('table header is navy label-large on surface-container-low', () => {
    expect(src('DataTable.tsx')).toContain(
      "'typescale-label-large bg-surface-container-low text-brand-navy'",
    );
  });

  it('text fields are 40 px with corner extra-small', () => {
    for (const file of [
      'TextField.tsx',
      'Select.tsx',
      'ComboBox.tsx',
      'DatePicker.tsx',
      'TimeField.tsx',
    ]) {
      expect(src(file), file).toMatch(/h-10[^']*rounded-extra-small|rounded-extra-small[^']*h-10/);
    }
  });

  it('TopAppBar carries no search field or notification bell', () => {
    const s = src('TopAppBar.tsx');
    expect(s).not.toMatch(/search|notification|bell/i);
  });

  it('AppShell, where the decorative search used to live, has no search or bell either', () => {
    expect(src('../../app/AppShell.tsx')).not.toMatch(/search|pencarian|notif|bell|lonceng/i);
  });
});
