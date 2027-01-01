import { createElement, Fragment, type ReactNode } from 'react';
import { target, type Block, type Inline } from '../lib/markdown';
import { useT } from '../lib/i18n';
import { Link } from '../lib/router';

export function goTo(id: string) { const e = document.getElementById(id); if (!e) return; e.scrollIntoView(); e.focus({ preventScroll: true }); }
/** For a link to a place that the address already names: nothing changes there, so the page has to move by itself. In all other cases it
    moves after the address has changed. Before that, the browser would keep the new place for "back". */
export function again(page: string) { const at = new URLSearchParams(location.search).get('at'); if (at && page === location.pathname + location.search) goTo(at); }

function Words({ of, doc }: { of: readonly Inline[]; doc: string }): ReactNode {
  return of.map((x, i) => {
    if (x.t === 'text') return <Fragment key={i}>{x.text}</Fragment>;
    if (x.t === 'code') return <code key={i}>{x.text}</code>;
    const inner = <Words of={x.of} doc={doc} />;
    if (x.t === 'bold') return <strong key={i}>{inner}</strong>;
    const to = target(x.to, doc);
    if (!to) return <Fragment key={i}>{inner}</Fragment>;
    if ('outside' in to) return <a key={i} href={to.outside} target="_blank" rel="noopener noreferrer">{inner}</a>;
    return <Link key={i} href={to.page} onClick={() => again(to.page)}>{inner}</Link>;
  });
}
/** Makes elements of a document. The heading of the page is above it, so its own begin one level lower. */
export function Markdown({ blocks, doc }: { blocks: readonly Block[]; doc: string }): ReactNode {
  const t = useT();
  return blocks.map((b, i) => {
    if (b.t === 'heading') return createElement('h' + Math.min(6, b.level + 1), { key: i, id: b.id, tabIndex: -1 }, <Words of={b.of} doc={doc} />);
    if (b.t === 'para') return <p key={i}><Words of={b.of} doc={doc} /></p>;
    // What is wider than the screen moves by itself, and with the arrow keys.
    if (b.t === 'code') return <pre key={i} tabIndex={0} role="group" aria-label={t('Commands or text of a file', 'Arahan atau teks fail')}><code>{b.text}</code></pre>;
    if (b.t === 'table') return (
      <div key={i} className="table-wrap" tabIndex={0} role="group" aria-label={t('Table', 'Jadual')}><table>
        <thead><tr>{b.head.map((c, n) => (c.length ? <th key={n} scope="col"><Words of={c} doc={doc} /></th> : <td key={n} />))}</tr></thead>
        <tbody>{b.rows.map((r, n) => <tr key={n}>{r.map((c, k) => <td key={k}><Words of={c} doc={doc} /></td>)}</tr>)}</tbody>
      </table></div>);
    const items = b.items.map((x, n) => <li key={n}><Markdown blocks={x} doc={doc} /></li>);
    return b.start === null ? <ul key={i}>{items}</ul> : <ol key={i} start={b.start}>{items}</ol>;
  });
}
