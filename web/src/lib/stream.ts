import { BY_ITSELF } from './api';

/** One event from a text/event-stream. */
export interface Message { event: string; data: string; id: string | null }

/** Reads the event-stream format piece by piece; network reads may cut a line anywhere. */
export class StreamParser {
  private rest = '';
  private event = '';
  private data: string[] = [];
  private id: string | null = null;
  push(text: string): Message[] {
    this.rest += text;
    const out: Message[] = [];
    // A lone carriage return at the end may be half of a line end: wait for the next piece.
    const lines = this.rest.split(/\r\n|\n|\r(?!$)/);
    this.rest = lines.pop()!;
    for (const line of lines) {
      if (line === '') {
        if (this.data.length) out.push({ event: this.event || 'message', data: this.data.join('\n'), id: this.id });
        this.event = ''; this.data = [];
        continue;
      }
      const at = line.indexOf(':');
      if (at === 0) continue;
      const field = at < 0 ? line : line.slice(0, at);
      const value = at < 0 ? '' : line.slice(at + 1).replace(/^ /, '');
      if (field === 'event') this.event = value; else if (field === 'data') this.data.push(value); else if (field === 'id' && !value.includes('\0')) this.id = value;
    }
    return out;
  }
}

/**
 * Listens for as long as the page is open. EventSource gives up for good when a proxy answers with an error page and
 * cannot be told where to carry on from, so this reads the stream itself: it reconnects with Last-Event-ID, waits a
 * little longer after each failure, and treats silence as a lost connection.
 */
export function listen(url: string, on: { message: (m: Message) => void; back: () => void; /** The session has ended or the device was handed over. */ refused: () => void }): () => void {
  let stopped = false;
  let last: string | null = null;
  let tries = 0;
  let abort = new AbortController();
  let wake: (() => void) | null = null;
  const nudge = () => wake?.();
  const run = async () => {
    while (!stopped) {
      abort = new AbortController();
      let quiet = 0;
      const beat = () => { clearTimeout(quiet); quiet = window.setTimeout(() => abort.abort(), 50_000); };
      try {
        beat();
        const res = await fetch(url, { headers: { Accept: 'text/event-stream', ...BY_ITSELF, ...(last ? { 'Last-Event-ID': last } : {}) }, credentials: 'same-origin', cache: 'no-store', signal: abort.signal });
        if (res.status === 401 || res.status === 403) { on.refused(); return; }
        if (!res.ok || !res.body) throw new Error('status ' + res.status);
        if (tries > 0) on.back();
        tries = 0;
        const parser = new StreamParser();
        const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          beat();
          for (const m of parser.push(value)) { if (m.id) last = m.id; on.message(m); }
        }
      } catch { /* reconnect below */ } finally { clearTimeout(quiet); }
      if (stopped) return;
      tries++;
      await new Promise<void>((r) => { wake = r; setTimeout(r, Math.min(30_000, 1000 * 2 ** Math.min(tries - 1, 5)) * (0.75 + Math.random() / 2)); });
      wake = null;
    }
  };
  window.addEventListener('online', nudge);
  void run();
  return () => { stopped = true; window.removeEventListener('online', nudge); abort.abort(); nudge(); };
}
