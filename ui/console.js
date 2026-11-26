// The game output drawer.
import { S, $, esc, icon, toast, actions, selectedProfile, logsFor, renderRail } from './core.js';
import { setHidden } from './motion.js';

const MAX_LOG_LINES = 3000;
const FLUSH_MS = 200;

const levelOf = (line) => {
  if (/\b(ERROR|FATAL)\b|Exception|^\s+at |Caused by:/.test(line)) return 'err';
  if (/\bWARN(ING)?\b/.test(line)) return 'warn';
  return '';
};

export function appendLog(id, line) {
  const lines = logsFor(id);
  lines.push(line);
  if (lines.length > MAX_LOG_LINES) lines.splice(0, lines.length - MAX_LOG_LINES);
}

function visibleHtml() {
  const p = selectedProfile();
  const lines = p ? logsFor(p.id) : [];
  const q = S.consoleQuery.trim().toLocaleLowerCase('tr');
  const wanted = S.consoleLevel;
  const html = [];
  for (const line of lines) {
    const level = levelOf(line);
    if (wanted === 'err' && level !== 'err') continue;
    if (wanted === 'warn' && !level) continue;
    if (q && !line.toLocaleLowerCase('tr').includes(q)) continue;
    html.push(level ? `<span class="l-${level}">${esc(line)}</span>` : esc(line));
  }
  return html.join('\n');
}

function fillLog() {
  const pre = $('log');
  if (!pre) return;
  const stick = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;
  pre.innerHTML = visibleHtml() || '<span class="l-dim">Burada gösterilecek çıktı yok.</span>';
  if (stick) pre.scrollTop = pre.scrollHeight;
}

export function renderConsole() {
  const el = $('console');
  setHidden(el, !S.consoleOpen);
  if (!S.consoleOpen) return;
  const level = S.consoleLevel;
  el.innerHTML = `<div class="console-head">
    <b>Konsol</b>
    <div class="seg small">
      <button class="${level === 'all' ? 'on' : ''}" data-a="logLevel" data-v="all">Hepsi</button>
      <button class="${level === 'warn' ? 'on' : ''}" data-a="logLevel" data-v="warn">Uyarı</button>
      <button class="${level === 'err' ? 'on' : ''}" data-a="logLevel" data-v="err">Hata</button>
    </div>
    <input class="field slim" id="log-q" placeholder="Ara" value="${esc(S.consoleQuery)}" spellcheck="false" autocomplete="off" />
    <button class="icon-btn" data-a="copyLog" aria-label="Kopyala" title="Kopyala">${icon('copy', 15)}</button>
    <button class="icon-btn" data-a="toggleConsole" aria-label="Kapat">${icon('x', 16)}</button>
  </div><pre id="log"></pre>`;
  fillLog();
  const pre = $('log');
  pre.scrollTop = pre.scrollHeight;
}

let flushTimer = null;
export function scheduleLogFlush() {
  if (flushTimer) return;
  flushTimer = setTimeout(() => {
    flushTimer = null;
    fillLog();
  }, FLUSH_MS);
}

actions.toggleConsole = () => {
  S.consoleOpen = !S.consoleOpen;
  renderRail();
  renderConsole();
};
actions.logLevel = ({ v }) => {
  S.consoleLevel = v;
  renderConsole();
};
actions.copyLog = async () => {
  const p = selectedProfile();
  await navigator.clipboard.writeText(p ? logsFor(p.id).join('\n') : '');
  toast('Kopyalandı');
};

document.addEventListener('input', (e) => {
  if (e.target.id !== 'log-q') return;
  S.consoleQuery = e.target.value;
  scheduleLogFlush();
});
