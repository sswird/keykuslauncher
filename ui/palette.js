// Ctrl+K: reach anything from the keyboard.
import { S, $, esc, icon, actions, NAV, THEMES, go, setTheme, render, profileLine } from './core.js';
import { launch } from './run.js';

function commands() {
  const list = [];
  NAV.forEach(([view, ic, label]) => list.push({ label, hint: 'Git', ic, run: () => go(view) }));
  S.data.profiles.filter((p) => p.version).forEach((p) => {
    list.push({ label: `${p.name} oyna`, hint: profileLine(p), ic: 'play', run: () => launch(p) });
    list.push({ label: `${p.name} profilini aç`, hint: 'Profil', ic: 'layers', run: () => actions.openProfile({ id: p.id }) });
  });
  list.push({ label: 'Yeni profil', hint: 'Oluştur', ic: 'plus', run: () => actions.newProfile() });
  list.push({ label: 'Yeni sunucu', hint: 'Oluştur', ic: 'server', run: () => actions.hostNew() });
  (S.data.hosted ?? []).forEach((h) => list.push({ label: `${h.name} sunucusunu aç`, hint: `Sunucu · ${h.version}`, ic: 'server', run: () => actions.hostOpen({ id: h.id }) }));
  list.push({ label: 'Modpack dosyası içe aktar', hint: '.mrpack / .zip', ic: 'file-up', run: () => actions.packFile() });
  list.push({ label: "Başka launcher'dan taşı", hint: 'İçe aktar', ic: 'history', run: () => actions.openImport() });
  list.push({ label: 'Konsolu aç/kapat', hint: 'Görünüm', ic: 'terminal', run: () => actions.toggleConsole() });
  list.push({ label: 'Tanıtım turu', hint: 'Yardım', ic: 'circle-help', run: () => actions.startTour() });
  THEMES.forEach((t) => list.push({
    label: `${t.name} teması`, hint: 'Tema', ic: 'palette',
    run: async () => { await setTheme(t.id); if (S.view === 'settings') render(); },
  }));
  return list;
}

const matches = (item, q) => item.label.toLocaleLowerCase('tr').includes(q);

function renderList() {
  const p = S.palette;
  const q = p.query.trim().toLocaleLowerCase('tr');
  p.results = (q ? p.all.filter((c) => matches(c, q)) : p.all).slice(0, 40);
  p.index = Math.min(p.index, Math.max(0, p.results.length - 1));
  $('pal-list').innerHTML = p.results.map((c, i) => `<button class="pal-item ${i === p.index ? 'on' : ''}" data-a="palRun" data-i="${i}">
    ${icon(c.ic, 16)}<span>${esc(c.label)}</span><small>${c.hint}</small>
  </button>`).join('') || '<div class="pal-empty">Sonuç yok</div>';
  $('pal-list').querySelector('.on')?.scrollIntoView({ block: 'nearest' });
}

export function openPalette() {
  if (!S.data || S.onboard) return;
  S.palette = { all: commands(), query: '', index: 0, results: [] };
  $('palette').innerHTML = `<div class="scrim pal-scrim" data-a="palScrim"><div class="palette" role="dialog" aria-label="Komutlar">
    <div class="pal-input">${icon('search', 16)}<input id="pal-q" placeholder="Ne yapmak istiyorsun?" spellcheck="false" autocomplete="off" /></div>
    <div class="pal-list" id="pal-list"></div>
  </div></div>`;
  renderList();
  $('pal-q').focus();
}

export function closePalette() {
  S.palette = null;
  $('palette').innerHTML = '';
}

export const paletteOpen = () => Boolean(S.palette);

function runAt(index) {
  const item = S.palette.results[index];
  closePalette();
  item?.run();
}

Object.assign(actions, {
  openPalette,
  palScrim: (_, el, e) => { if (e.target === el) closePalette(); },
  palRun: ({ i }) => runAt(Number(i)),
});

document.addEventListener('input', (e) => {
  if (e.target.id !== 'pal-q') return;
  S.palette.query = e.target.value;
  S.palette.index = 0;
  renderList();
});

document.addEventListener('keydown', (e) => {
  if (!S.palette) return;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    const size = S.palette.results.length || 1;
    S.palette.index = (S.palette.index + (e.key === 'ArrowDown' ? 1 : size - 1)) % size;
    renderList();
  }
  if (e.key === 'Enter') {
    e.preventDefault();
    runAt(S.palette.index);
  }
});
