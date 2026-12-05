import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { parse } from 'yaml';

/** Returns components.schemas.ProblemKodeDown.enum in spec order. */
export function readProblemKodeDown(specYamlText) {
  const codes = parse(specYamlText)?.components?.schemas?.ProblemKodeDown?.enum;
  if (!Array.isArray(codes) || codes.length === 0) {
    throw new Error('components.schemas.ProblemKodeDown.enum not found in the spec');
  }
  return codes;
}

/** Maps each `# <anchor>` heading of masalah.md to its body text. */
export function extractSections(masalahMd) {
  const sections = new Map();
  let current = null;
  for (const line of masalahMd.split('\n')) {
    const heading = /^# (\S+)\s*$/.exec(line);
    if (heading) {
      current = heading[1];
      if (sections.has(current)) {
        throw new Error(`docs/masalah.md has a duplicate heading "# ${current}"`);
      }
      sections.set(current, []);
    } else if (current !== null) {
      sections.get(current).push(line);
    }
  }
  return new Map([...sections].map(([k, lines]) => [k, lines.join('\n').trim()]));
}

// Escape characters that Markdown or MDX would read as JSX or HTML, except in inline
// code and <https://...> autolinks. A paragraph starting with "401." would otherwise
// become an ordered list.
function escapeBody(text) {
  return text
    .split(/(`[^`]*`|<https?:\/\/[^\s<>]+>)/)
    .map((part) => (/^(`|<https?:)/.test(part) ? part : part.replace(/[{}<>]/g, '\\$&')))
    .join('')
    .replace(/^(\d{3})\./gm, '$1\\.');
}

/** Builds the Markdown page; throws naming the first code without a section. */
export function buildPage(codes, sections) {
  const blocks = codes.map((code) => {
    const body = sections.get(code);
    if (body === undefined) {
      throw new Error(`docs/masalah.md has no section for downstream code "${code}"`);
    }
    return `## ${code}\n\n${escapeBody(body)}`;
  });
  return [
    '---',
    'title: Kode error',
    'sidebar_position: 99',
    '---',
    '',
    'Halaman ini dibuat otomatis dari `docs/masalah.md`. Setiap error API berbentuk `application/problem+json` dan field `kode` berisi salah satu nilai di bawah. Daftar ini tertutup: kode baru hanya dikirim bersama versi API baru.',
    '',
    blocks.join('\n\n'),
    '',
  ].join('\n');
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8');
  const codes = readProblemKodeDown(read('../../backend/openapi/downstream-api.yaml'));
  const page = buildPage(codes, extractSections(read('../../docs/masalah.md')));
  writeFileSync(new URL('../docs/kode-error.md', import.meta.url), page);
  console.log(`Wrote docs/kode-error.md (${codes.length} codes)`);
}
