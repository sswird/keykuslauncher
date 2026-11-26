// Entry point: wires the views together and starts the app.
import {
  S, $, icon, actions, views, invoke, listen, call, toast, reload, render, go, closeMenu, closeDialog, closeLightbox,
  applyTheme, applyAppearance, look, setTheme, selectedProfile, profileById, NAV, loadGameFont, animateIn,
} from './core.js';
import { renderConsole } from './console.js';
import { launch, precheckOpen, cancelPrecheck, crashOpen, closeCrash } from './run.js';
import './home.js';
import './bedrock.js';
import { hostSheetOpen, closeHostSheet, hostDropTarget, dropOnHost } from './servers.js';
import { closeDetail, detailOpen } from './content.js';
import { importPackFile } from './packs.js';
import { closeSheet, sheetOpen } from './profiles.js';
import { addSkinPath } from './account.js';
import './settings.js';
import './customize.js';
import { openOnboarding, tourOpen, endTour } from './onboarding.js';
import { startMotion, watchLayers } from './motion.js';
import { openPalette, closePalette, paletteOpen } from './palette.js';

// call() has already shown the error; rethrowing only stops the caller's flow.
window.addEventListener('unhandledrejection', (e) => e.preventDefault());

Object.assign(actions, {
  winMin: () => invoke('win_minimize'),
  winMax: () => invoke('win_toggle_maximize'),
  winClose: () => invoke('win_close'),
  nav: ({ view }) => { go(view); document.body.classList.remove('scrolled'); },
  pickTheme: ({ id }) => setTheme(id),
});

// Destructive buttons need a second click within a few seconds.
function armed(el) {
  if (el.classList.contains('armed')) return true;
  el.classList.add('armed');
  setTimeout(() => el.classList.remove('armed'), 3000);
  toast('Silmek için tekrar tıkla');
  return false;
}

document.addEventListener('click', (e) => {
  if (!e.target.closest('.menu')) closeMenu();

  // Links in mod descriptions open in the real browser, never inside the launcher.
  const anchor = e.target.closest('a[href]');
  if (anchor) {
    e.preventDefault();
    call('open_url', { url: anchor.href });
    return;
  }

  const el = e.target.closest('[data-a]');
  if (!el) return;
  if ('arm' in el.dataset && !armed(el)) return;
  actions[el.dataset.a]?.(el.dataset, el, e);
});

document.addEventListener('submit', async (e) => {
  const form = e.target.dataset.form;
  if (form !== 'login') return;
  e.preventDefault();
  const input = e.target.elements.name;
  await call('add_account', { name: input.value });
  input.value = '';
  await reload();
  render();
});

document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    if (paletteOpen()) closePalette();
    else openPalette();
    return;
  }
  if (e.ctrlKey && /^[1-9]$/.test(e.key) && NAV[Number(e.key) - 1] && !S.onboard) {
    e.preventDefault();
    go(NAV[Number(e.key) - 1][0]);
    return;
  }
  if (e.key !== 'Escape') return;
  closeMenu();
  if (paletteOpen()) closePalette();
  else if (tourOpen()) endTour();
  else if (S.lightbox) closeLightbox();
  else if (S.dialogResolve) closeDialog('cancel');
  else if (precheckOpen()) cancelPrecheck();
  else if (crashOpen()) closeCrash();
  else if (detailOpen()) closeDetail();
  else if (S.importList !== null) actions.importClose();
  else if (S.addAccount) actions.addAccountClose();
  else if (S.configEdit) actions.configClose();
  else if (S.packWorld) actions.packWorldClose();
  else if (hostSheetOpen()) closeHostSheet();
  else if (sheetOpen()) closeSheet();
  else if (S.consoleOpen) actions.toggleConsole();
});

document.addEventListener('contextmenu', (e) => {
  if (!e.target.closest('input, pre, .prose')) e.preventDefault();
});

// ---- Tooltips ----------------------------------------------------------------

let tipFor = null;
let tipTimer = 0;
function hideTip() {
  clearTimeout(tipTimer);
  tipFor = null;
  $('tipbox').hidden = true;
}
document.addEventListener('mouseover', (e) => {
  const el = e.target.closest('[title], [data-tip]');
  if (!el || el === tipFor) return;
  if (el.hasAttribute('title')) {
    // The page's own bubble replaces the system one.
    el.dataset.tip = el.getAttribute('title');
    el.removeAttribute('title');
  }
  hideTip();
  if (!el.dataset.tip) return;
  tipFor = el;
  tipTimer = setTimeout(() => {
    if (tipFor !== el || !el.isConnected) return;
    const box = $('tipbox');
    box.textContent = el.dataset.tip;
    box.hidden = false;
    const r = el.getBoundingClientRect();
    const b = box.getBoundingClientRect();
    const below = r.bottom + 8 + b.height < innerHeight;
    box.style.top = `${below ? r.bottom + 8 : r.top - b.height - 8}px`;
    box.style.left = `${Math.max(8, Math.min(r.left + r.width / 2 - b.width / 2, innerWidth - b.width - 8))}px`;
  }, 380);
});
document.addEventListener('mouseout', (e) => {
  if (tipFor && !tipFor.contains(e.relatedTarget)) hideTip();
});
document.addEventListener('mousedown', hideTip, true);
$('view').addEventListener('scroll', () => {
  hideTip();
  document.body.classList.toggle('scrolled', $('view').scrollTop > 6);
}, { passive: true });

// ---- Files dropped on the window -------------------------------------------

const modsTarget = () => {
  const p = S.data && selectedProfile();
  return S.view === 'mods' && p && !(S.kind === 'mod' && p.loader === 'vanilla') ? p : null;
};

function dropHint() {
  if (S.view === 'packs') return 'Modpack dosyasını bırak';
  const host = hostDropTarget();
  if (host) return `${host.name} sunucusuna bırak`;
  if (S.view === 'account') return 'Skin PNG dosyasını bırak';
  const p = modsTarget();
  return p ? `${p.name} profiline bırak` : null;
}

listen('tauri://drag-enter', () => {
  const hint = dropHint();
  if (!hint) return;
  $('drop').hidden = false;
  $('drop').textContent = hint;
});
listen('tauri://drag-leave', () => { $('drop').hidden = true; });
listen('tauri://drag-drop', async ({ payload }) => {
  $('drop').hidden = true;
  const files = payload.paths;
  if (hostDropTarget()) {
    await dropOnHost(files);
    return;
  }
  const pack = files.find((f) => /\.(mrpack|keykus\.zip)$/i.test(f)) ?? (S.view === 'packs' || S.view === 'profiles' ? files.find((f) => /\.zip$/i.test(f)) : null);
  if (pack) {
    await importPackFile(pack);
    return;
  }
  const png = files.find((f) => /\.png$/i.test(f));
  if (png && S.view === 'account') {
    await addSkinPath(png);
    return;
  }
  const p = modsTarget();
  if (!p) return;
  const n = await call('mods_add', { profileId: p.id, kind: S.kind, files });
  toast(n ? `${n} dosya eklendi` : `Sadece ${S.kind === 'mod' ? '.jar' : '.zip'} dosyaları eklenir`, !n);
  S.modTab = 'installed';
  S.identified.delete(`${p.id}:${S.kind}`);
  render();
});

// ---- Boot ------------------------------------------------------------------

const SPLASH_MIN_MS = 650;
const bootedAt = performance.now();
const glyph = (d) => `<svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1" aria-hidden="true">${d}</svg>`;
$('palette-btn').innerHTML = `${icon('search', 14)}<span>Ara</span><kbd>Ctrl K</kbd>`;
$('w-min').innerHTML = glyph('<path d="M0 5.5h10" />');
$('w-max').innerHTML = glyph('<rect x=".5" y=".5" width="9" height="9" rx="1.5" />');
$('w-close').innerHTML = glyph('<path d="M.5.5l9 9M9.5.5l-9 9" />');

loadGameFont();
const boot = await reload();
applyTheme(S.data.settings.theme);
applyAppearance();
startMotion();
watchLayers(['overlay', 'detail', 'crash', 'dialog', 'lightbox', 'palette', 'onboard']);
if (S.data.settings.onboarded && views[look().start]) S.view = look().start;
render();
renderConsole();
if (!S.data.settings.onboarded) {
  openOnboarding();
}
document.fonts.ready.then(() => setTimeout(() => {
  $('splash').classList.add('out');
  animateIn($('view'));
  setTimeout(() => $('splash').remove(), 700);
}, Math.max(0, SPLASH_MIN_MS - (performance.now() - bootedAt))));
invoke('list_versions')
  .then((v) => {
    S.versions = v.map((x) => ({ id: x.id, kind: x.type }));
    if (S.view === 'packs') render();
  })
  .catch(() => toast('Sürüm listesi alınamadı', true));

if (boot.pendingPlay && profileById(boot.pendingPlay)) launch(profileById(boot.pendingPlay));
