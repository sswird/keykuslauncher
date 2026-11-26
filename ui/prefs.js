// The two-pane layout shared by Settings and Appearance: categories on the left, one on the right.
import { $, esc, icon, actions, animateIn } from './core.js';
import { syncSliders } from './motion.js';

// Which category each page shows; lives here so it survives the page being redrawn.
const selected = {};

export const setRow = (label, hint, control) => `<div class="set"><div><div class="label">${label}</div>${hint ? `<div class="hint">${hint}</div>` : ''}</div>${control}</div>`;
export const setStack = (label, hint, control, value = '') => `<div class="set stack">
  <div class="line"><span class="label">${label}</span>${value}</div>
  ${control}
  ${hint ? `<div class="hint">${hint}</div>` : ''}
</div>`;

/** `sections` is a list of `{ id, icon, title, body }`, drawn all at once and shown one at a time. */
export function prefsPage({ page, title, head = '', sections, side = '' }) {
  const active = sections.some((s) => s.id === selected[page]) ? selected[page] : sections[0].id;
  selected[page] = active;
  return `<div class="page wide">
    <div class="head"><h1>${title}</h1>${head}</div>
    <div class="prefs" id="prefs">
      <aside class="prefs-side">
        <div class="search">${icon('search', 15)}<input class="field" id="prefs-q" placeholder="Ayar ara" spellcheck="false" autocomplete="off" /></div>
        <nav class="prefs-nav">${sections.map((s) => `<button class="${s.id === active ? 'on' : ''}" data-a="prefsTab" data-page="${page}" data-sec="${s.id}">${icon(s.icon, 15)}<span>${esc(s.title)}</span></button>`).join('')}</nav>
        ${side}
      </aside>
      <div class="prefs-body">
        ${sections.map((s) => `<section class="prefs-sec" data-sec="${s.id}" ${s.id === active ? '' : 'hidden'}><h2><span class="ps-ic">${icon(s.icon, 16)}</span>${esc(s.title)}</h2>${s.body}</section>`).join('')}
        <div class="empty" id="prefs-none" hidden>${icon('search', 26)}Eşleşen ayar yok.</div>
      </div>
    </div>
  </div>`;
}

actions.prefsTab = ({ page, sec }, el) => {
  selected[page] = sec;
  $('prefs-q').value = '';
  $('prefs').classList.remove('searching');
  el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
  document.querySelectorAll('.prefs-sec').forEach((s) => { s.hidden = s.dataset.sec !== sec; });
  document.querySelectorAll('.prefs-sec .set').forEach((row) => { row.hidden = false; });
  $('prefs-none').hidden = true;
  $('view').scrollTop = 0;
  syncSliders();
  animateIn(document.querySelector('.prefs-body'));
};

/** Searching looks through every category at once, showing only the rows that match. */
document.addEventListener('input', (e) => {
  if (e.target.id !== 'prefs-q') return;
  const query = e.target.value.trim().toLocaleLowerCase('tr');
  const active = document.querySelector('.prefs-nav button.on').dataset.sec;
  $('prefs').classList.toggle('searching', Boolean(query));
  let found = 0;
  document.querySelectorAll('.prefs-sec').forEach((section) => {
    let matches = 0;
    section.querySelectorAll('.set').forEach((row) => {
      row.hidden = Boolean(query) && !row.textContent.toLocaleLowerCase('tr').includes(query);
      if (!row.hidden) matches += 1;
    });
    section.hidden = query ? !matches : section.dataset.sec !== active;
    found += matches;
  });
  $('prefs-none').hidden = !query || found > 0;
  syncSliders();
});
