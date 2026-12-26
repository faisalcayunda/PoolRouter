import { useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';
import Link from '@docusaurus/Link';
import data from '@site/src/data/explorer.json';
import { defaultExampleIndex } from '@site/src/default-example.mjs';
import styles from './styles.module.css';

type Example = { status: number | null; key: string | null; summary: string | null; contentType: string; body: unknown };
type Operation = {
  operationId: string;
  label: string;
  kind: 'operation' | 'webhook';
  method: string;
  path: string | null;
  request: { contentType: string; example: Record<string, unknown> } | null;
  responses: Example[];
};
type Group = { id: string; label: string; operations: Operation[] };

const GROUPS = (data as { groups: Group[] }).groups;

// Standard HTTP reason phrases for the statuses that appear in the spec examples.
const REASON: Record<number, string> = {
  200: 'OK', 202: 'Accepted', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found',
  409: 'Conflict', 422: 'Unprocessable Entity', 429: 'Too Many Requests', 502: 'Bad Gateway',
  503: 'Service Unavailable', 504: 'Gateway Timeout',
};

const Icon = ({ d }: { d: string }): ReactNode => (
  <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">
    <path d={d} fill="currentColor" />
  </svg>
);
const PLAY = 'M4.5 2.9v10.2a.6.6 0 0 0 .9.5l8.2-5.1a.6.6 0 0 0 0-1L5.4 2.4a.6.6 0 0 0-.9.5Z';
const ARROW = 'M8.7 2.7a.7.7 0 0 1 1 0l4.6 4.6a1 1 0 0 1 0 1.4l-4.6 4.6a.7.7 0 0 1-1-1l3.4-3.6H2.7a.7.7 0 0 1 0-1.4h9.4L8.7 3.7a.7.7 0 0 1 0-1Z';
const CHECK = 'M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13Zm3.1 4.9-3.6 4a.7.7 0 0 1-1 0L4.9 8.8a.7.7 0 1 1 1-1l1.1 1.1 3.1-3.4a.7.7 0 0 1 1 1Z';
const CROSS = 'M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13Zm2.8 8.3a.7.7 0 1 1-1 1L8 9 6.2 10.8a.7.7 0 1 1-1-1L7 8 5.2 6.2a.7.7 0 1 1 1-1L8 7l1.8-1.8a.7.7 0 1 1 1 1L9 8l1.8 1.8Z';

const kebab = (s: string) => s.replace(/([a-z0-9])([A-Z])/g, '$1-$2').toLowerCase();
const isSuccess = (e: Example) => e.status !== null && e.status >= 200 && e.status < 300;
const defaultIndex = (op: Operation) => defaultExampleIndex(op.responses);

function chipLabel(op: Operation, e: Example): string {
  if (e.status === null) return e.key ?? 'contoh';
  const same = op.responses.filter((r) => r.status === e.status).length;
  return same > 1 && e.key ? `${e.status} ${e.key}` : String(e.status);
}

/** Tiny JSON highlighter: keys, strings and numbers/literals get the panel palette. */
function highlight(json: string): ReactNode[] {
  const re = /("(?:\\.|[^"\\])*")(\s*:)?|\b(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null)\b/g;
  const out: ReactNode[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(json))) {
    if (m.index > last) out.push(json.slice(last, m.index));
    if (m[1]) {
      out.push(<span key={m.index} className={m[2] ? styles.tKey : styles.tStr}>{m[1]}</span>);
      if (m[2]) out.push(m[2]);
    } else {
      out.push(<span key={m.index} className={styles.tNum}>{m[3]}</span>);
    }
    last = re.lastIndex;
  }
  if (last < json.length) out.push(json.slice(last));
  return out;
}

function formatRequest(req: NonNullable<Operation['request']>): string {
  if (req.contentType.includes('x-www-form-urlencoded')) {
    return Object.entries(req.example).map(([k, v]) => `${k}=${String(v)}`).join('&\n');
  }
  return JSON.stringify(req.example, null, 2);
}

export default function ApiExplorer(): ReactNode {
  const uid = useId();
  const [groupIdx, setGroupIdx] = useState(0);
  const [opIdx, setOpIdx] = useState(0);
  const [exIdx, setExIdx] = useState(() => defaultIndex(GROUPS[0].operations[0]));
  const [pane, setPane] = useState<'response' | 'request'>('response');
  const [sending, setSending] = useState(false);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const timer = useRef<ReturnType<typeof setTimeout>>();

  const group = GROUPS[groupIdx];
  const op = group.operations[opIdx];
  const ex = op.responses[exIdx];
  const isHook = op.kind === 'webhook';
  const verb = isHook ? 'EVENT' : op.method;
  const first = GROUPS[0].operations[0];

  const select = (g: number, o: number) => {
    const next = GROUPS[g].operations[o];
    setGroupIdx(g);
    setOpIdx(o);
    setExIdx(defaultIndex(next));
    setPane('response');
    setSending(false);
  };

  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>, i: number) => {
    const keys: Record<string, number> = {
      ArrowRight: (i + 1) % GROUPS.length,
      ArrowLeft: (i - 1 + GROUPS.length) % GROUPS.length,
      Home: 0,
      End: GROUPS.length - 1,
    };
    if (!(e.key in keys)) return;
    e.preventDefault();
    select(keys[e.key], 0);
    tabRefs.current[keys[e.key]]?.focus();
  };

  // "Send" only replays the example from the spec: there is no host to call.
  const send = () => {
    clearTimeout(timer.current);
    setPane('response');
    setSending(true);
    timer.current = setTimeout(() => setSending(false), 350);
  };

  const body = useMemo(() => (ex ? highlight(JSON.stringify(ex.body, null, 2)) : null), [ex]);
  const reqText = useMemo(() => (op.request ? highlight(formatRequest(op.request)) : null), [op]);
  const statusText = ex ? (ex.status === null ? 'Body webhook' : `${ex.status} ${REASON[ex.status] ?? ''}`.trim()) : '';
  const ok = ex ? ex.status === null || isSuccess(ex) : true;

  return (
    <div className={styles.wrap}>
      <div className={styles.card}>
        <div className={styles.tabs} role="tablist" aria-label="Kelompok operasi">
          {GROUPS.map((g, i) => (
            <button
              key={g.id}
              ref={(el) => { tabRefs.current[i] = el; }}
              type="button"
              role="tab"
              id={`${uid}-tab-${g.id}`}
              aria-selected={i === groupIdx}
              aria-controls={`${uid}-panel`}
              tabIndex={i === groupIdx ? 0 : -1}
              className={`${styles.tab} ${i === groupIdx ? styles.tabActive : ''}`}
              onClick={() => select(i, 0)}
              onKeyDown={(e) => onTabKey(e, i)}
            >
              {g.label}
            </button>
          ))}
        </div>

        <div className={styles.body} role="tabpanel" id={`${uid}-panel`} aria-labelledby={`${uid}-tab-${group.id}`}>
          <div className={styles.list} role="group" aria-label="Operasi">
            {group.operations.map((o, i) => (
              <button
                key={o.operationId}
                type="button"
                aria-pressed={i === opIdx}
                className={`${styles.item} ${i === opIdx ? styles.itemActive : ''}`}
                onClick={() => select(groupIdx, i)}
              >
                <span className={`${styles.badge} ${styles[`m${o.kind === 'webhook' ? 'EVENT' : o.method}`]}`}>{o.kind === 'webhook' ? 'EVENT' : o.method}</span>
                <span className={styles.itemName}>{o.label}</span>
              </button>
            ))}
          </div>

          <div className={styles.main}>
            <div className={styles.urlBar}>
              <span className={`${styles.urlMethod} ${styles[`m${verb}`]}`}>{verb}</span>
              <span className={styles.urlPath} title={op.path ?? undefined}>{op.path ?? '{webhook_url}'}</span>
              <button type="button" className={styles.send} onClick={send} disabled={!ex}>
                Tampilkan contoh <Icon d={PLAY} />
              </button>
            </div>

            {op.request && (
              <div className={styles.panes} role="group" aria-label="Tampilan">
                {(['response', 'request'] as const).map((p) => (
                  <button
                    key={p}
                    type="button"
                    aria-pressed={pane === p}
                    className={`${styles.pane} ${pane === p ? styles.paneActive : ''}`}
                    onClick={() => setPane(p)}
                  >
                    {p === 'response' ? (isHook ? 'Body' : 'Response') : 'Request'}
                  </button>
                ))}
              </div>
            )}

            {pane === 'request' && reqText ? (
              <pre className={styles.pre} tabIndex={0} aria-label="Contoh body request"><code>{reqText}</code></pre>
            ) : ex ? (
              <>
                <div className={styles.status} aria-live="polite">
                  <span className={`${styles.statusIcon} ${ok ? '' : styles.statusIconErr}`}><Icon d={ok ? CHECK : CROSS} /></span>
                  <span className={`${styles.code} ${ok ? '' : styles.codeErr}`}>{sending ? 'Memuat contoh…' : statusText}</span>
                  <span className={styles.note}>
                    {isHook ? 'Contoh body dari OpenAPI spec, bukan pengiriman nyata' : 'Contoh response dari OpenAPI spec, bukan panggilan nyata'}
                  </span>
                </div>
                {op.responses.length > 1 && (
                  <div className={styles.chips} role="group" aria-label="Pilih contoh">
                    {op.responses.map((r, i) => (
                      <button
                        key={`${r.status}-${r.key}-${i}`}
                        type="button"
                        aria-pressed={i === exIdx}
                        className={`${styles.chip} ${i === exIdx ? styles.chipActive : ''}`}
                        onClick={() => setExIdx(i)}
                      >
                        {chipLabel(op, r)}
                      </button>
                    ))}
                  </div>
                )}
                <pre className={`${styles.pre} ${sending ? styles.sending : ''}`} tabIndex={0} aria-label="Contoh body response"><code>{body}</code></pre>
              </>
            ) : (
              <p className={styles.empty}>OpenAPI spec tidak memuat contoh response untuk operasi ini.</p>
            )}
          </div>
        </div>
      </div>
      <Link className={styles.docLink} to={`/api/${kebab(first.operationId)}`}>
        Lihat spec lengkap tiap operasi <Icon d={ARROW} />
      </Link>
    </div>
  );
}
