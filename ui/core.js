// Shared state, helpers and the small render pipeline every view plugs into.
import { ICONS, BRANDS } from './icons.js';
import { hydrateBanners } from './banner.js';
import { animateIn, crossfade, motionOn, setHidden, speed } from './motion.js';

export { BRANDS, hydrateBanners, animateIn };
export const { invoke } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;

export const LOADERS = { vanilla: 'Vanilla', fabric: 'Fabric', quilt: 'Quilt', forge: 'Forge', neoforge: 'NeoForge' };
export const KINDS = { mod: 'Mod', resourcepack: 'Kaynak paketi', shader: 'Shader' };

export const NAV = [
  ['home', 'house', 'Ana sayfa'],
  ['profiles', 'layers', 'Profiller'],
  ['packs', 'package', 'Modpack'],
  ['bedrock', 'gamepad', 'Bedrock'],
  ['mods', 'puzzle', 'Modlar'],
  ['account', 'user-round', 'Hesap'],
  ['customize', 'paintbrush', 'Görünüm'],
  ['settings', 'sliders-horizontal', 'Ayarlar'],
  ['servers', 'server', 'Sunucular'],
];
/** The brand mark, drawn in the accent colour. */
/** The Keykus block, in the theme's accent. The K is left off where it would only be a smudge. */
export const logo = (size = 28) => `<svg class="logo-mark" width="${size}" height="${size}" viewBox="0 0 32 32" aria-hidden="true">`
  + '<rect x=".5" y=".5" width="31" height="31" rx="7.6" fill="#1e1e21" stroke="#fff" stroke-opacity=".13"/>'
  + '<g fill="none" stroke-width="3.6" stroke-linecap="round"><path d="M11 8.6v14.8" stroke="#ece9e4"/><path d="M21.4 8.6 13.4 16.1" stroke="#ece9e4"/>'
  + '<path d="M14.6 15.2 21.8 23.4" stroke="var(--accent)"/></g></svg>';

export const THEMES = [
  { id: 'koyu', name: 'Koyu', bg: '#151413', surface: '#1e1d1b' },
  { id: 'gri', name: 'Gri', bg: '#1a1a1b', surface: '#232325' },
  { id: 'lacivert', name: 'Gece', bg: '#0f131b', surface: '#171c27' },
  { id: 'siyah', name: 'Siyah', bg: '#000000', surface: '#111111' },
  { id: 'mor', name: 'Mor', bg: '#17121a', surface: '#211a25' },
  { id: 'kar', name: 'Açık', bg: '#f2f1ee', surface: '#ffffff' },
];
/** Themes of earlier designs open as the default tone. */
export const themeId = (id) => (THEMES.some((t) => t.id === id) ? id : 'koyu');

export const S = {
  data: null, totalMem: 8192, dataDir: '', cfReady: false, versions: [], view: 'home',
  page: { id: null, tab: 'overview' },
  run: {}, logs: {}, consoleOpen: false, consoleLevel: 'all', consoleQuery: '',
  draft: null, loaderVersions: {},
  kind: 'mod', modTab: 'installed', query: '', source: 'all', sort: 'popular', category: '', offset: 0,
  packGame: '', packLoader: '',
  hits: [], hasMore: false, needsKey: false, installed: [], filter: '', updates: [],
  checking: false, canUndo: false, boosting: false, modSort: 'name', modState: 'all',
  profileQuery: '', profileSort: 'recent', profileGroup: '', packWorld: null, configEdit: null, news: null,
  installing: new Set(), identified: new Set(),
  detail: null, lightbox: null, crash: null, precheck: null, onboard: null, tour: null, palette: null,
  library: [], skinTab: 'skin', importList: null, worldsCache: [],
  dialogResolve: null,
  hosts: {}, srv: { id: null, tab: 'console' },
};

export const actions = {};
export const views = {};
export const afterViews = {};

export const $ = (id) => document.getElementById(id);
export const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
export const icon = (name, size = 18, cls = '') => `<svg class="i ${cls}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${Math.min(2.5, Math.max(1.5, 38 / size)).toFixed(2)}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] ?? ICONS.box}</svg>`;
export const banner = (seed, w = 200, h = 70, cls = '') => `<canvas class="${cls}" data-banner="${esc(seed)}" width="${w}" height="${h}" aria-hidden="true"></canvas>`;

export const mediaBase = window.__KEYKUS_MEDIA ?? 'http://keykus.localhost';
const faceOf = (seed) => [...String(seed)].reduce((sum, c) => sum + c.charCodeAt(0), 0) % 4;
/** The game's own title-screen view for this profile's version. */
export const artImg = (p, cls = '') => `<img class="${cls} art-img" data-art="${mediaBase}/panorama/${encodeURIComponent(p.version || 'latest')}/${faceOf(p.id)}" alt="" />`;
export const scene = (p, w = 200, h = 70) => `<div class="scene">${banner(p.id, w, h)}${artImg(p)}</div>`;
/** Swaps a hero image for the player's own newest screenshot, when there is one. */
let bedrockCover;
/** The newest picture from the player's own worlds: this profile's screenshots, any profile's, then Bedrock's. */
async function ownPicture(p) {
  const newest = async (profile) => {
    const list = await invoke('screenshots_list', { profileId: profile.id }).catch(() => []);
    return list?.length ? `${mediaBase}/shot/${profile.id}/${encodeURIComponent(list[0].file)}` : null;
  };
  const own = await newest(p);
  if (own) return own;
  const others = (S.data?.profiles ?? []).filter((o) => o.id !== p.id && o.lastPlayed).sort((a, b) => b.lastPlayed - a.lastPlayed).slice(0, 5);
  for (const o of others) {
    const url = await newest(o);
    if (url) return url;
  }
  bedrockCover ??= invoke('bedrock_worlds', { sizes: false }).then((w) => w.find((x) => x.icon)?.icon ?? null).catch(() => null);
  return bedrockCover;
}

export async function useOwnScreenshot(p, root) {
  const url = await ownPicture(p);
  if (!url) return;
  root?.querySelectorAll('img.art-img').forEach((img) => { img.src = url; });
}

let gameFontLoaded = false;
/** The real game font, available once a version has been downloaded. */
export function loadGameFont() {
  if (gameFontLoaded) return;
  new FontFace('Minecraft', `url(${mediaBase}/mcfont.ttf)`).load().then((face) => {
    document.fonts.add(face);
    gameFontLoaded = true;
  }).catch(() => {});
}
export const brand = (s, size = 14) => {
  const b = BRANDS[s];
  return b ? `<svg class="brand" width="${size}" height="${size}" viewBox="0 0 24 24" fill="${b.color}" role="img" aria-label="${b.label}"><title>${b.label}</title><path d="${b.path}"/></svg>` : '';
};
/** Placeholder rows while a list loads, shaped like the rows that will replace them. */
export const skeleton = (rows = 6) => `<div class="skel" aria-hidden="true">${'<div class="skel-row"><i></i><span><b></b><b></b></span></div>'.repeat(rows)}</div>`;
export const spinner = (size = 22) => `<div class="empty">${icon('loader-circle', size, 'spin')}</div>`;

export const gb = (mb) => `${(mb / 1024).toFixed(mb % 1024 ? 1 : 0)} GB`;
export const compact = (n) => new Intl.NumberFormat('tr-TR', { notation: 'compact', maximumFractionDigits: 1 }).format(n);
export const dateTr = (iso) => { const d = new Date(iso); return isNaN(d) ? '' : d.toLocaleDateString('tr-TR', { day: 'numeric', month: 'short', year: 'numeric' }); };
export const sizeText = (b) => {
  if (b >= 1073741824) return `${(b / 1073741824).toFixed(1)} GB`;
  if (b >= 1048576) return `${(b / 1048576).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(b / 1024))} KB`;
};
export const playTime = (sec) => {
  if (sec < 60) return '';
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  return h ? `${h} sa ${m} dk` : `${m} dk`;
};
export const timeAgo = (secs) => {
  const diff = Date.now() / 1000 - secs;
  if (diff < 90) return 'az önce';
  if (diff < 3600) return `${Math.round(diff / 60)} dk önce`;
  if (diff < 86400) return `${Math.round(diff / 3600)} sa önce`;
  if (diff < 86400 * 14) return `${Math.round(diff / 86400)} gün önce`;
  return new Date(secs * 1000).toLocaleDateString('tr-TR', { day: 'numeric', month: 'short', year: 'numeric' });
};
/** Quick Play exists from 1.20 on; snapshots have no comparable number and are left out. */
export const supportsQuickPlay = (version) => {
  const m = String(version).match(/^(\d+)\.(\d+)/);
  return Boolean(m) && (Number(m[1]) > 1 || Number(m[2]) >= 20);
};
export const memoryMax = () => Math.max(2048, Math.floor(S.totalMem / 512) * 512);

export const selectedProfile = () => S.data.profiles.find((p) => p.id === S.data.selectedProfile) ?? S.data.profiles[0] ?? null;
export const selectedAccount = () => S.data.accounts.find((a) => a.id === S.data.selectedAccount) ?? null;
export const profileById = (id) => S.data.profiles.find((p) => p.id === id) ?? null;
export const profileLine = (p) => (p.version ? `${esc(p.version)} · ${LOADERS[p.loader]}` : 'Kuruluyor');
export const accountLabel = (a) => ({ offline: 'Offline', microsoft: 'Microsoft' }[a.kind ?? 'offline'] ?? a.serviceName);
export const logsFor = (id) => (S.logs[id] ??= []);

export function toast(message, isError = false) {
  const el = document.createElement('div');
  el.className = `toast${isError ? ' err' : ''}`;
  el.innerHTML = `${icon(isError ? 'triangle-alert' : 'circle-check', 16)}<span></span>`;
  el.querySelector('span').textContent = message;
  $('toasts').append(el);
  setTimeout(() => {
    el.classList.add('out');
    setTimeout(() => el.remove(), motionOn() ? 200 * speed() : 0);
  }, isError ? 6000 : 2600);
}

export async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

export async function reload() {
  const s = await invoke('get_state');
  S.data = s.data;
  S.totalMem = s.totalMemoryMb;
  S.dataDir = s.dataDir;
  S.cfReady = s.curseforgeReady;
  S.msReady = s.microsoftReady;
  S.imageReady = s.imageSearchReady;
  S.hosts = Object.fromEntries((s.hosts ?? []).map((h) => [h.id, h]));
  return s;
}

export async function reloadAndRender() {
  await reload();
  render();
}

export async function saveSettings() {
  await call('save_settings', { settings: S.data.settings });
}

export function applyTheme(id) {
  document.documentElement.dataset.theme = themeId(id);
}

function markTheme() {
  const current = S.data.settings.theme;
  document.querySelectorAll('.theme').forEach((b) => {
    const on = b.dataset.id === themeId(current);
    b.classList.toggle('on', on);
    b.setAttribute('aria-pressed', on);
  });
}

export async function setTheme(id) {
  S.data.settings.theme = id;
  crossfade(() => {
    applyTheme(id);
    applyAppearance();
    markTheme();
  });
  await saveSettings();
}

// ---- Appearance ------------------------------------------------------------

const LOOK_DEFAULTS = {
  accent: '', bg: 'auto', wallpaper: 0, bgBlur: 40, veil: 84, bgMotion: false, blur: 0, panel: 100, radius: 'normal',
  titleFont: 'body', bodyFont: 'google', zoom: 100, navLabels: 'text', sidePanel: true, density: 'compact', motion: '', profilesView: 'grid',
  start: 'home', showRecent: false, homeWorlds: true, homeServers: true, homeNews: true, css: '',
};
const GAME_FONT = '"Minecraft", "Geist", system-ui, sans-serif';
const BODY_FONTS = { google: '"Google Sans", "Segoe UI", system-ui, sans-serif', geist: '"Geist", "Segoe UI", system-ui, sans-serif', segoe: '"Segoe UI", system-ui, sans-serif', mono: '"GeistMono", Consolas, monospace' };
const RADII = { sharp: 0.3, normal: 1, round: 1.6 };
const LOOK_VERSION = 6;
const SPEEDS = { off: 1, fast: 0.6, normal: 1, slow: 1.7 };

/** The player's choices, minus values that belonged to an earlier design. */
function savedLook() {
  const saved = { ...(S.data?.settings.appearance ?? {}) };
  if ((saved.v ?? 0) < 2) ['blur', 'panel', 'radius', 'veil', 'bgBlur'].forEach((k) => delete saved[k]);
  if ((saved.v ?? 0) < 3) ['density', 'showRecent'].forEach((k) => delete saved[k]);
  if ((saved.v ?? 0) < 4) ['veil', 'bgBlur', 'bgMotion'].forEach((k) => delete saved[k]);
  if ((saved.v ?? 0) < 5) ['veil', 'bgBlur', 'titleFont', 'bodyFont', 'radius'].forEach((k) => delete saved[k]);
  // The ShowMyTemps look: its own font, words in the tab bar, flat panels and its purple.
  if ((saved.v ?? 0) < 6) ['titleFont', 'bodyFont', 'navLabels', 'blur', 'panel', 'radius', 'accent'].forEach((k) => delete saved[k]);
  return saved;
}

export const look = () => ({ ...LOOK_DEFAULTS, ...savedLook() });

function readableOn(hex) {
  const n = parseInt(hex.slice(1), 16);
  const light = 0.299 * (n >> 16) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255);
  return light > 140 ? '#0a120a' : '#ffffff';
}

export function applyAppearance() {
  const a = look();
  const html = document.documentElement;
  const css = html.style;
  // Until the player picks a speed, the system's "reduce motion" choice decides.
  const motion = a.motion || (matchMedia('(prefers-reduced-motion: reduce)').matches ? 'off' : 'normal');
  html.dataset.motion = motion;
  html.dataset.bgMotion = a.bgMotion ? 'on' : 'off';
  html.dataset.bgMode = a.bg;
  document.body.dataset.nav = a.navLabels;
  document.body.dataset.density = a.density;
  css.setProperty('--sp', SPEEDS[motion]);
  css.setProperty('--blur', `${a.blur}px`);
  css.setProperty('--bg-blur', `${a.bgBlur}px`);
  css.setProperty('--pa', a.panel / 100);
  css.setProperty('--va', a.veil / 62);
  const bodyFont = BODY_FONTS[a.bodyFont] ?? BODY_FONTS.google;
  const gameTitles = false;
  css.setProperty('--r', RADII[a.radius] ?? 1);
  css.setProperty('--pixel', gameTitles ? GAME_FONT : bodyFont);
  css.setProperty('--title-ls', gameTitles ? '0em' : '-.024em');
  css.setProperty('--title-w', gameTitles ? 400 : 700);
  css.setProperty('--body', bodyFont);
  if (a.accent) {
    css.setProperty('--accent', a.accent);
    css.setProperty('--live', a.accent);
    css.setProperty('--accent-hover', `color-mix(in srgb, ${a.accent} 82%, white)`);
    css.setProperty('--on-accent', readableOn(a.accent));
  } else {
    ['--accent', '--live', '--accent-hover', '--on-accent'].forEach((v) => css.removeProperty(v));
  }
  let custom = $('custom-css');
  if (!custom) {
    custom = document.createElement('style');
    custom.id = 'custom-css';
    document.head.append(custom);
  }
  custom.textContent = a.css;
}

/** Changes one choice now; pass `save = false` while a slider is still being dragged. */
export function setLook(key, value, save = true) {
  S.data.settings.appearance = { ...savedLook(), [key]: value, v: LOOK_VERSION };
  applyAppearance();
  if (['bg', 'wallpaper'].includes(key)) renderBackdrop();
  if (save) saveSettings();
}

export function setAccent(color, save = true) {
  if (save) crossfade(() => setLook('accent', color));
  else setLook('accent', color, false);
}

export async function resetLook() {
  S.data.settings.appearance = null;
  applyAppearance();
  renderBackdrop();
  await saveSettings();
}

// ---- Avatars ---------------------------------------------------------------

export const skinUrl = (hash) => `${mediaBase}/skin/${hash}`;

const images = new Map();
export function loadImage(url) {
  if (!images.has(url)) {
    images.set(url, new Promise((resolve, reject) => {
      const img = new Image();
      img.crossOrigin = 'anonymous';
      img.onload = () => resolve(img);
      img.onerror = reject;
      img.src = url;
    }));
  }
  return images.get(url);
}

let steve = null;
/** Resolves to the default character's texture once it is available on this PC. */
export const steveTexture = () => (steve ??= invoke('steve_ensure').catch(() => {}).then(() => `${mediaBase}/steve`));

export const head = (account, size = 38) => `<canvas class="head" data-head="${account?.skin ?? 'steve'}" width="8" height="8" style="width:${size}px;height:${size}px"></canvas>`;

/** Paints any head canvases that were just added to the page. */
export function hydrateHeads(root = document) {
  root.querySelectorAll('canvas[data-head]:not([data-done])').forEach((canvas) => {
    canvas.dataset.done = '1';
    const texture = canvas.dataset.head === 'steve' ? steveTexture() : Promise.resolve(skinUrl(canvas.dataset.head));
    texture.then(loadImage).then((img) => {
      const g = canvas.getContext('2d');
      g.imageSmoothingEnabled = false;
      g.drawImage(img, 8, 8, 8, 8, 0, 0, 8, 8);
      g.drawImage(img, 40, 8, 8, 8, 0, 0, 8, 8);
    }).catch(() => {});
  });
}

// ---- Shared pieces ---------------------------------------------------------

export function tile({ image, fallback = 'puzzle', sources = [], local = false }) {
  const pic = image
    ? `<img class="tile" src="${esc(image)}" alt="" loading="lazy" />`
    : `<div class="tile">${icon(fallback, 18)}</div>`;
  const badges = sources.map((s) => `<i class="badge">${brand(s, 12)}</i>`).join('')
    + (local ? `<i class="badge" title="Elle eklendi">${icon('hard-drive', 11)}</i>` : '');
  return `<span class="tile-wrap">${pic}${badges ? `<span class="badges">${badges}</span>` : ''}</span>`;
}

/** A profile's own picture, stored by the launcher, when its icon is one. */
export const profileImage = (p) => (p?.icon?.startsWith('img:') ? `${mediaBase}/icon/${encodeURIComponent(p.icon.slice(4))}` : null);

/** The small icon for a profile wherever it's listed: its picture, its pack's picture, or a drawn icon. */
export const profileGlyph = (p, size = 15) => {
  const img = profileImage(p) ?? p?.pack?.icon;
  return img ? `<img class="glyph-img" src="${esc(img)}" alt="" style="width:${size}px;height:${size}px" />` : icon(p?.icon || 'box', size);
};

/** For `openMenu` items. */
export const menuIcon = (p) => ({ html: profileGlyph(p, 15) });

export const profileTile = (p, size = 19, cls = '') => {
  const img = profileImage(p) ?? p.pack?.icon;
  return img
    ? `<img class="tile ${cls}" src="${esc(img)}" alt="" />`
    : `<div class="tile ${cls}">${icon(p.icon || 'box', size)}</div>`;
};

export function themeCards() {
  const current = themeId(S.data.settings.theme);
  return `<div class="themes">${THEMES.map((t) => `<button class="theme ${t.id === current ? 'on' : ''}" data-a="pickTheme" data-id="${t.id}" aria-pressed="${t.id === current}">
    <span class="theme-prev" style="background:${t.bg}"><i style="background:${t.surface}"></i><b></b></span>
    <span class="name">${t.name}${icon('check', 14)}</span>
  </button>`).join('')}</div>`;
}

export function playButton(p) {
  const run = p && S.run[p.id];
  if (run?.state === 'preparing') return `<button class="play busy" data-a="stop" data-id="${p.id}">${icon('loader-circle', 18, 'spin')} İptal</button>`;
  if (run?.state === 'running') return `<button class="play live" data-a="stop" data-id="${p.id}"><i class="dot"></i> Durdur</button>`;
  return `<button class="play" data-a="play" data-id="${p.id}">${icon('play', 18)} Oyna</button>`;
}

export function renderPlaySlots() {
  document.querySelectorAll('[data-play-slot]').forEach((el) => {
    const p = profileById(el.dataset.playSlot);
    if (!p) return;
    el.innerHTML = playButton(p);
  });
  document.body.classList.toggle('gaming', Object.values(S.run).some((r) => r.state === 'running'));
  renderSide();
}

// ---- Render pipeline -------------------------------------------------------

/** Pages in the top bar's tabs; console, appearance, settings and the account sit at its right. */
const MAIN_NAV = ['home', 'profiles', 'servers', 'mods', 'packs', 'bedrock'];
const TIPS = [
  'Ctrl+K ile her şeyi klavyeden bul: profiller, sunucular, ayarlar.',
  'Ctrl+1 … Ctrl+9 sayfalar arasında geçer.',
  'Mod ya da modpack dosyasını pencereye sürükleyip bırakabilirsin.',
  'Oyun çökerse sebebini senin için açıklarım; ayrıntılar konsolda.',
  'Sunucular sayfasından kendi sunucunu açıp arkadaşlarınla oynayabilirsin.',
  'Profil sayfasındaki Oyun ayarları, oyunu açmadan ayarları değiştirir.',
  'Bir profili Dışa aktar > Tam yedek ile tek dosyaya alabilirsin.',
  'Görünüm sayfasından tema, vurgu rengi ve bu paneli değiştirebilirsin.',
  'Hızlandır düğmesi kanıtlanmış performans modlarını kurar.',
  'Ekran görüntülerini launcher arka planı yapabilirsin.',
];

export function renderRail() {
  const active = { profile: 'profiles', server: 'servers' }[S.view] ?? S.view;
  const page = (v) => NAV.find(([id]) => id === v);
  const item = ([v, ic, label]) => `<button class="nav-item ${active === v ? 'on' : ''}" data-a="nav" data-view="${v}">${icon(ic, 16)}<span>${label}</span></button>`;
  $('tb-brand').innerHTML = `${logo(20)}<b>Keykus</b>`;
  $('rail').innerHTML = MAIN_NAV.map(page).filter(Boolean).map(item).join('');
  const account = S.data && selectedAccount();
  const tool = (attrs, ic, label, on) => `<button class="tb-btn ${on ? 'on' : ''}" ${attrs} title="${label}" aria-label="${label}">${icon(ic, 17)}</button>`;
  $('tb-actions').innerHTML = tool('data-a="toggleConsole"', 'terminal', 'Konsol', S.consoleOpen)
    + tool('data-a="nav" data-view="customize"', 'paintbrush', 'Görünüm', active === 'customize')
    + tool('data-a="nav" data-view="settings"', 'sliders-horizontal', 'Ayarlar', active === 'settings')
    + (account
      ? `<button class="tb-account ${active === 'account' ? 'on' : ''}" data-a="accountMenu" title="${esc(account.name)}">${head(account, 22)}</button>`
      : `<button class="tb-account signin" data-a="nav" data-view="account" title="Giriş yap">${icon('user-round', 16)}</button>`);
  const btn = $('side-btn');
  if (btn) {
    btn.innerHTML = icon('panel-right', 15);
    btn.classList.toggle('on', look().sidePanel !== false);
  }
  hydrateHeads($('tb-actions'));
  renderSide();
}

/** Live values at the right of the top bar, like ShowMyTemps' temperatures: what's running and the profile Play starts. */
export function renderReadouts() {
  const el = $('tb-read');
  if (!el || !S.data) return;
  const items = [];
  const running = S.data.profiles.filter((p) => S.run[p.id]?.state === 'running');
  if (running.length) items.push(`<button class="rd live" data-a="openProfile" data-id="${running[0].id}" title="Çalışan oyun"><small>Oyun</small><b>${esc(running[0].name)}${running.length > 1 ? ` +${running.length - 1}` : ''}</b></button>`);
  const up = (S.data.hosted ?? []).filter((h) => S.hosts?.[h.id]?.state === 'running');
  if (up.length) {
    const players = up.reduce((n, h) => n + (S.hosts[h.id].players?.length ?? 0), 0);
    items.push(`<button class="rd live" data-a="nav" data-view="servers" title="Açık sunucular"><small>Sunucu</small><b>${up.length} açık${players ? ` · ${players} oyuncu` : ''}</b></button>`);
  }
  const p = selectedProfile();
  if (p && !running.length) items.push(`<button class="rd" data-a="profileMenu" title="Oyna düğmesinin açacağı profil"><small>Profil</small><b>${esc(p.name || 'Kuruluyor')}</b></button>`);
  el.innerHTML = items.join('');
}

const newsHtml = () => {
  if (!S.news) return skeleton(2);
  if (!S.news.length) return '<p class="sd-none">Haberlere şu an ulaşılamadı.</p>';
  return S.news.slice(0, 3).map((n, i) => `<button class="sd-news" data-a="openNews" data-i="${i}">
    ${n.image ? `<img src="${esc(n.image)}" alt="" loading="lazy" />` : `<span class="sd-noimg">${icon('flag', 16)}</span>`}
    <span><b>${esc(n.title)}</b><small>${esc(n.kind || 'Haber')}${n.date ? ` · ${dateTr(n.date)}` : ''}</small></span></button>`).join('');
};
let newsAsked = false;

/** The right-hand panel: who's playing, what to play next, servers, news and a tip. */
export function renderSide() {
  renderReadouts();
  const el = $('side');
  if (!el || !S.data) return;
  const on = look().sidePanel !== false;
  document.body.classList.toggle('side-on', on);
  if (!on) {
    el.innerHTML = '';
    return;
  }
  const a = selectedAccount();
  const recent = [...S.data.profiles].filter((p) => p.version).sort((x, y) => y.lastPlayed - x.lastPlayed).slice(0, 4);
  const hosts = S.data.hosted ?? [];
  const tip = TIPS[Math.floor(Date.now() / 3600000) % TIPS.length];
  const hostLine = (h) => {
    const st = S.hosts?.[h.id];
    const state = st?.state ?? 'stopped';
    const led = state === 'running' ? 'on' : ['installing', 'starting', 'stopping'].includes(state) ? 'busy' : '';
    const text = state === 'running' ? `Açık · ${st.players?.length ?? 0} oyuncu` : { installing: 'Kuruluyor', starting: 'Açılıyor', stopping: 'Kapanıyor', crashed: 'Çöktü' }[state] ?? (h.installed ? 'Kapalı' : 'Kurulmadı');
    return `<button class="sd-row" data-a="hostOpen" data-id="${h.id}"><i class="sd-led ${led}"></i><span class="sd-name"><b>${esc(h.name)}</b><small>${text} · ${esc(h.version)}</small></span>${icon('chevron-right', 14, 'sd-go')}</button>`;
  };
  el.innerHTML = `<section class="sd-card sd-account">
      ${a ? `${head(a, 46)}<div class="sd-who"><b>${esc(a.name)}</b><small><i class="on-dot"></i>${esc(accountLabel(a))} hesap</small></div>
        <button class="icon-btn" data-a="nav" data-view="account" title="Hesap ve skin">${icon('shirt', 17)}</button>`
    : `<div class="sd-who"><b>Hoş geldin</b><small>Oynamak için bir hesap ekle</small></div><button class="btn primary small" data-a="nav" data-view="account">Giriş yap</button>`}
    </section>
    <section class="sd-card">
      <h4>${icon('play', 14)} Hızlı oyna</h4>
      ${recent.length ? recent.map((p) => `<div class="sd-row">
          ${scene(p, 48, 30)}
          <button class="sd-name" data-a="openProfile" data-id="${p.id}"><b>${esc(p.name)}</b><small>${esc(p.version)} · ${LOADERS[p.loader]}</small></button>
          ${S.run[p.id] ? '<i class="dot"></i>' : `<button class="sd-play" data-a="play" data-id="${p.id}" title="Oyna" aria-label="${esc(p.name)} oyna">${icon('play', 14)}</button>`}
        </div>`).join('') : `<button class="sd-link" data-a="newProfile">${icon('plus', 14)} İlk profilini oluştur</button>`}
    </section>
    <section class="sd-card">
      <h4>${icon('server', 14)} Sunucular ${hosts.length ? `<small>${hosts.length}</small>` : ''}</h4>
      ${hosts.length ? hosts.slice(0, 4).map(hostLine).join('') : `<button class="sd-link" data-a="nav" data-view="servers">${icon('plus', 14)} Kendi sunucunu aç</button>`}
    </section>
    <section class="sd-card">
      <h4>${icon('flag', 14)} Minecraft haberleri</h4>
      <div id="sd-news">${newsHtml()}</div>
    </section>
    <section class="sd-card sd-tip"><h4>${icon('info', 14)} İpucu</h4><p>${tip}</p></section>`;
  hydrateHeads(el);
  hydrateBanners(el);
  if (!S.news && !newsAsked) {
    newsAsked = true;
    invoke('news_list').then((n) => { S.news = n; if ($('sd-news')) $('sd-news').innerHTML = newsHtml(); }).catch(() => { S.news = []; if ($('sd-news')) $('sd-news').innerHTML = newsHtml(); });
  }
}

actions.toggleSide = () => {
  setLook('sidePanel', look().sidePanel === false);
  renderRail();
};

/** Whatever is downloading right now: a game getting ready, else a server installing. */
function currentJob() {
  const profiles = S.data?.profiles ?? [];
  const gameRun = Object.entries(S.run).find(([, r]) => r.state === 'preparing');
  if (gameRun) {
    const [id, r] = gameRun;
    return { name: profileById(id)?.name ?? '', stage: r.stage || 'Hazırlanıyor', done: r.done, total: r.total, speed: r.speed, open: `data-a="openProfile" data-id="${id}"` };
  }
  const host = Object.values(S.hosts ?? {}).find((h) => h.state === 'installing');
  if (host && profiles) {
    const server = (S.data?.hosted ?? []).find((h) => h.id === host.id);
    return { name: server?.name ?? 'Sunucu', stage: host.stage || 'Kuruluyor', done: host.done, total: host.total, speed: 0, open: `data-a="hostOpen" data-id="${host.id}"` };
  }
  return null;
}

/** Downloads show as a small ring in the top bar instead of a bar over the page. */
export function renderStatus() {
  const slot = $('tb-progress');
  if (!slot) return;
  const job = currentJob();
  if (!job) {
    slot.innerHTML = '';
    return;
  }
  const known = job.total > 0;
  const part = known ? Math.min(1, job.done / job.total) : 0.25;
  const C = 2 * Math.PI * 8;
  const detail = known
    ? `%${Math.floor(part * 100)} · ${(job.done / 1048576).toFixed(0)} / ${(job.total / 1048576).toFixed(0)} MB${job.speed > 0 ? ` · ${(job.speed / 1048576).toFixed(1)} MB/sn` : ''}`
    : esc(job.name);
  const html = `<button class="tb-progress" ${job.open} title="${esc(job.name)}">
      <svg class="tp-ring ${known ? '' : 'spin'}" width="22" height="22" viewBox="0 0 22 22" aria-hidden="true"><circle cx="11" cy="11" r="8" /><circle class="tp-val" cx="11" cy="11" r="8" style="stroke-dasharray:${C};stroke-dashoffset:${C * (1 - part)}" /></svg>
      <span class="tp-text"><b>${esc(job.stage)}</b><small>${detail}</small></span>
    </button>`;
  // Update in place while it runs so the ring animates instead of being redrawn.
  const ring = slot.querySelector('.tp-val');
  if (ring && slot.firstElementChild?.getAttribute('title') === job.name && slot.querySelector('.tp-ring').classList.contains('spin') === !known) {
    ring.style.strokeDashoffset = C * (1 - part);
    slot.querySelector('.tp-text b').textContent = job.stage;
    slot.querySelector('.tp-text small').innerHTML = detail;
    return;
  }
  slot.innerHTML = html;
}

let lastViewKey = '';


export function render() {
  renderRail();
  document.body.dataset.view = S.view;
  renderBackdrop();
  const root = $('view');
  root.innerHTML = views[S.view]();
  afterViews[S.view]?.();
  hydrateHeads(root);
  hydrateBanners(root);
  // Only arriving somewhere animates; redraws of the page you're on stay still.
  const key = { profile: `profile:${S.page.id}:${S.page.tab}`, server: `server:${S.srv.id}:${S.srv.tab}` }[S.view] ?? S.view;
  if (key !== lastViewKey) {
    lastViewKey = key;
    animateIn(root);
  }
  renderStatus();
}

let backdropKey = null;

function backdropScene(a, target) {
  if (a.bg === 'solid') return '';
  if (a.bg === 'image' && a.wallpaper) return `<img src="${mediaBase}/wallpaper/${a.wallpaper}" alt="" />`;
  return `${banner(target.id, 320, 180)}${artImg(target)}`;
}

/** The selected profile's world, or the player's own picture, fills the window behind every page. */
export function renderBackdrop() {
  const a = look();
  const p = S.view === 'profile' ? profileById(S.page.id) : selectedProfile();
  const target = p ?? { id: 'keykus-welcome', version: '' };
  const key = `${a.bg}:${a.wallpaper}:${target.id}:${target.version}`;
  if (key === backdropKey) return;
  backdropKey = key;

  const root = $('backdrop');
  const old = [...root.children];
  const layer = document.createElement('div');
  layer.className = 'bd-layer';
  const content = backdropScene(a, target);
  // A sharp and a blurred copy, so leaving the home page is a cheap crossfade between the two.
  layer.innerHTML = `<div class="bd-sharp">${content}</div><div class="bd-soft">${content}</div>`;
  root.append(layer);
  hydrateBanners(layer);
  if (p && a.bg === 'auto') useOwnScreenshot(p, layer);

  if (!old.length || !motionOn()) {
    old.forEach((el) => el.remove());
    return;
  }
  layer.animate({ opacity: [0, 1] }, { duration: 600 * speed(), easing: 'ease' }).onfinish = () => old.forEach((el) => el.remove());
}

export function go(view) {
  S.view = view;
  $('view').scrollTop = 0;
  render();
}

// ---- Popover menu ----------------------------------------------------------

export function closeMenu() {
  const menu = document.querySelector('.menu:not(.out)');
  if (!menu) return;
  menu.classList.add('out');
  setTimeout(() => menu.remove(), motionOn() ? 120 * speed() : 0);
}

export function openMenu(anchor, items) {
  closeMenu();
  const menu = document.createElement('div');
  menu.className = 'menu';
  items.forEach((item) => {
    const b = document.createElement('button');
    const lead = item.color ? `<i class="swatch" style="background:${item.color}"></i>` : item.html ?? (item.icon ? icon(item.icon, 15) : '');
    b.innerHTML = `${lead}<span>${esc(item.label)}</span>${item.checked ? icon('check', 14) : ''}`;
    b.onclick = (e) => { e.stopPropagation(); closeMenu(); item.on(); };
    menu.append(b);
  });
  const a = anchor.getBoundingClientRect();
  menu.style.minWidth = `${Math.round(a.width)}px`;
  document.body.append(menu);
  hydrateHeads(menu);
  const m = menu.getBoundingClientRect();
  // Whichever side has room, never over the title bar; a long list scrolls instead.
  const spaceBelow = innerHeight - a.bottom - 14;
  const spaceAbove = a.top - 50;
  const below = m.height <= spaceBelow || spaceBelow >= spaceAbove;
  const room = Math.max(120, below ? spaceBelow : spaceAbove);
  if (m.height > room) menu.style.maxHeight = `${room}px`;
  const height = Math.min(m.height, room);
  menu.style.top = `${below ? a.bottom + 6 : a.top - height - 6}px`;
  menu.style.left = `${Math.max(8, Math.min(a.left, innerWidth - m.width - 10))}px`;
}

// ---- Dialog ----------------------------------------------------------------

export function closeDialog(value) {
  $('dialog').innerHTML = '';
  S.dialogResolve?.(value);
  S.dialogResolve = null;
}

/**
 * Shows a modal question and resolves with the chosen button's value.
 * `body` is HTML: callers escape anything that came from outside.
 */
export function ask({ iconName = 'triangle-alert', tone = 'warn', title, body, buttons }) {
  return new Promise((resolve) => {
    S.dialogResolve = resolve;
    const render = (b) => `<button class="btn ${b.primary ? 'primary' : ''}" data-a="dialog" data-v="${b.value}">${esc(b.label)}</button>`;
    const left = buttons.filter((b) => b.left).map(render).join('');
    const right = buttons.filter((b) => !b.left).map(render).join('');
    $('dialog').innerHTML = `<div class="scrim top"><div class="sheet dialog" role="alertdialog" aria-label="${esc(title)}">
      <div class="dialog-icon ${tone}">${icon(iconName, 26)}</div>
      <h2>${esc(title)}</h2>
      <p>${body}</p>
      <div class="sheet-foot">${left}<div class="grow"></div>${right}</div>
    </div></div>`;
    $('dialog').querySelector('.btn:not(.primary)')?.focus();
  });
}
actions.dialog = ({ v }) => closeDialog(v);

/**
 * A small form in the dialog. `fields` are text inputs, or choices when they carry `options`.
 * Resolves with the values by field name, or null when cancelled.
 */
export function askForm({ iconName = 'pencil', title, fields, okLabel = 'Kaydet' }) {
  return new Promise((resolve) => {
    S.dialogResolve = (v) => resolve(v && typeof v === 'object' ? v : null);
    const field = (f) => (f.options
      ? `<div class="dlg-field"><span>${esc(f.label)}</span><div class="seg small" data-field="${f.name}">${f.options.map(([v, l]) => `<button type="button" class="${String(f.value) === v ? 'on' : ''}" data-a="dlgSeg" data-v="${v}">${esc(l)}</button>`).join('')}</div></div>`
      : `<label class="dlg-field"><span>${esc(f.label)}</span><input class="field" name="${f.name}" value="${esc(f.value ?? '')}" placeholder="${esc(f.placeholder ?? '')}" maxlength="${f.max ?? 100}" autocomplete="off" spellcheck="false" /></label>`);
    $('dialog').innerHTML = `<div class="scrim top"><form class="sheet dialog form-dialog" data-form="askForm" role="dialog" aria-label="${esc(title)}">
      <div class="dialog-icon info">${icon(iconName, 26)}</div>
      <h2>${esc(title)}</h2>
      ${fields.map(field).join('')}
      <div class="sheet-foot"><div class="grow"></div><button type="button" class="btn" data-a="dialog" data-v="cancel">Vazgeç</button><button class="btn primary">${esc(okLabel)}</button></div>
    </form></div>`;
    $('dialog').querySelector('input')?.select();
  });
}
actions.dlgSeg = (_, el) => el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
document.addEventListener('submit', (e) => {
  if (e.target.dataset.form !== 'askForm') return;
  e.preventDefault();
  const values = {};
  e.target.querySelectorAll('input[name]').forEach((i) => { values[i.name] = i.value; });
  e.target.querySelectorAll('[data-field]').forEach((g) => { values[g.dataset.field] = g.querySelector('button.on')?.dataset.v ?? ''; });
  closeDialog(values);
});

// ---- Lightbox --------------------------------------------------------------

export function showLightbox(url, extraButtons = '') {
  S.lightbox = url;
  $('lightbox').innerHTML = `<div class="lightbox" data-a="closeLightbox"><div class="lightbox-tools">${extraButtons}<button class="icon-btn" data-a="closeLightbox" aria-label="Kapat">${icon('x', 18)}</button></div><img src="${esc(url)}" alt="" /></div>`;
}

export function closeLightbox() {
  S.lightbox = null;
  $('lightbox').innerHTML = '';
}
actions.closeLightbox = closeLightbox;
