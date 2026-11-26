// The landing page: one screen with the selected profile's world, Play, and what to jump back into.
import {
  S, $, esc, icon, dateTr, closeLightbox, views, afterViews, actions, invoke, head, playButton, LOADERS, playTime, timeAgo,
  selectedProfile, selectedAccount, supportsQuickPlay, openMenu, call, reloadAndRender, go, look, animateIn, menuIcon,
} from './core.js';
import { launch } from './run.js';

const NEWS_SHOWN = 4;
const NEWS_SECONDS = 7;
const STRIP_TILES = 4;

/** Servers of this PC that are up right now, for a shortcut from the landing page. */
const runningServers = () => (S.data.hosted ?? [])
  .map((h) => ({ h, s: S.hosts?.[h.id] }))
  .filter(({ s }) => s?.state === 'running')
  .map(({ h, s }) => ({ h, players: s.players?.length ?? 0 }));

function greeting() {
  const h = new Date().getHours();
  if (h < 5) return 'İyi geceler';
  if (h < 12) return 'Günaydın';
  if (h < 18) return 'İyi günler';
  if (h < 22) return 'İyi akşamlar';
  return 'İyi geceler';
}

function welcome(card) {
  return `<section class="home hm hm-empty"><div class="hm-stage"><div class="hm-body">${card}</div></div></section>`;
}

views.home = () => {
  const account = selectedAccount();
  if (!account) {
    return welcome(`<span class="hm-kicker hm-a">${icon('user-round', 14)} Hesap yok</span>
      <h1 class="hm-a">Hoş geldin</h1>
      <p class="hm-lead hm-a">Oyunda görünecek adını yaz, şifre gerekmez.</p>
      <form class="hm-login hm-a" data-form="login">
        <input class="field" name="name" placeholder="Kullanıcı adı" maxlength="16" autocomplete="off" spellcheck="false" />
        <button class="btn primary big">Giriş</button>
      </form>
      <div class="hm-links hm-a"><button class="btn" data-a="addAccount">Microsoft ya da başka hesapla gir</button></div>`);
  }
  const p = selectedProfile();
  if (!p) {
    return welcome(`<span class="hm-kicker hm-a">${icon('layers', 14)} Henüz profil yok</span>
      <h1 class="hm-a">Dünyan seni bekliyor</h1>
      <p class="hm-lead hm-a">Bir profil oluştur ya da hazır bir modpack kur.</p>
      <div class="hm-cta"><button class="play" data-a="newProfile">${icon('plus', 22)} Profil oluştur</button></div>
      <div class="hm-links hm-a">
        <button class="btn" data-a="nav" data-view="packs">${icon('package', 16)} Modpack kur</button>
        <button class="btn" data-a="openImport">${icon('history', 16)} Başka launcher'dan taşı</button>
      </div>`);
  }
  const time = playTime(p.playSeconds);
  const a = look();
  const side = a.homeNews;
  return `<section class="home hm ${side ? 'has-side' : ''}">
    ${side ? '<aside class="hm-side"><div class="h-news" id="h-news"></div></aside>' : ''}
    <div class="hm-head hm-a"><div><h1>${greeting()}, ${esc(account.name)}</h1><p>${S.data.profiles.length} profil${(S.data.hosted ?? []).length ? ` · ${(S.data.hosted ?? []).length} sunucu` : ''}</p></div></div>
    <div class="hm-stage hm-a" id="hm-stage">
    <div class="hm-body">
      <span class="hm-kicker">${p.lastPlayed ? `Son oynama ${timeAgo(p.lastPlayed)}` : 'Yeni profil'}</span>
      <h1 class="hm-name">${esc(p.name || 'Kuruluyor')}</h1>
      <div class="hm-meta">
        ${p.version ? `<span>Minecraft ${esc(p.version)}</span><span>${LOADERS[p.loader]}</span>` : '<span>Kuruluyor</span>'}
        <span id="home-mods" hidden></span>
        ${time ? `<span>${time}</span>` : ''}
      </div>
      <div class="hm-cta hm-a">
        <div data-play-slot="${p.id}">${playButton(p)}</div>
        <button class="hm-switch" data-a="profileMenu" title="Profil değiştir">${icon('layers', 17)}<span>Profil değiştir</span>${icon('chevrons-up-down', 14)}</button>
      </div>
      <div class="hm-quick">
        ${p.loader !== 'vanilla' ? `<button data-a="nav" data-view="mods">${icon('puzzle', 15)}<span>Modlar</span></button>` : ''}
        <button data-a="homeTab" data-tab="worlds">${icon('earth', 15)}<span>Dünyalar</span></button>
        <button data-a="homeTab" data-tab="shots">${icon('images', 15)}<span>Görüntüler</span></button>
        <button data-a="homeTab" data-tab="overview">${icon('wrench', 15)}<span>Profil ayarları</span></button>
        <button data-a="homeFolder">${icon('folder-open', 15)}<span>Klasör</span></button>
        ${runningServers().map(({ h, players }) => `<button class="hm-host" data-a="hostOpen" data-id="${h.id}" title="Sunucuyu aç"><i class="dot"></i><span>${esc(h.name)}${players ? ` · ${players} oyuncu` : ''}</span></button>`).join('')}
      </div>
    </div>
    </div>
    <div class="hm-strip hm-a" id="h-strip" hidden></div>
  </section>`;
};

// ---- The strip of things to jump back into ------------------------------------

const stripTile = (attrs, picture, title, sub, subId = '') => `<button class="h-tile" ${attrs}>
  ${picture}
  <span class="txt"><b>${esc(title)}</b><small ${subId ? `id="${subId}"` : ''}>${esc(sub)}</small></span>
  ${icon('play', 15, 'go')}
</button>`;

let stripSeq = 0;

async function fillStrip(p) {
  const seq = ++stripSeq;
  const a = look();
  const [worlds, servers] = await Promise.all([
    a.homeWorlds ? invoke('worlds_list', { profileId: p.id }).catch(() => []) : [],
    a.homeServers ? invoke('servers_list', { profileId: p.id }).catch(() => []) : [],
  ]);
  const root = $('h-strip');
  if (!root || seq !== stripSeq) return;
  root.hidden = !worlds.length && !servers.length;

  const shownWorlds = worlds.slice(0, servers.length ? STRIP_TILES / 2 : STRIP_TILES);
  S.homeServers = servers.slice(0, worlds.length ? STRIP_TILES / 2 : STRIP_TILES);
  const canEnter = supportsQuickPlay(p.version);
  const worldTiles = shownWorlds.map((w) => stripTile(
    canEnter ? `data-a="continueWorld" data-folder="${esc(w.folder)}" title="Bu dünyaya gir"` : 'data-a="homeTab" data-tab="worlds"',
    w.icon ? `<img class="thumb" src="${w.icon}" alt="" />` : `<span class="thumb">${icon('earth', 17)}</span>`,
    w.name,
    timeAgo(w.lastPlayed),
  ));
  const serverTiles = S.homeServers.map((s, i) => stripTile(
    `data-a="homeServer" data-i="${i}" title="Sunucuya katıl"`,
    `<span class="thumb" id="hs-pic-${i}">${icon('server', 17)}</span>`,
    s.name,
    'Bakılıyor',
    `hs-stat-${i}`,
  ));
  root.innerHTML = `<div class="hm-label">Kaldığın yerden</div><div class="hm-tiles">${[...worldTiles, ...serverTiles].join('')}</div>`;
  animateIn(root);

  S.homeServers.forEach((s, i) => {
    invoke('server_ping', { address: s.address }).then((st) => {
      const stat = $(`hs-stat-${i}`);
      if (stat) stat.textContent = `${st.online}/${st.max} oyuncu · ${st.latencyMs} ms`;
      if (st.favicon) $(`hs-pic-${i}`)?.replaceWith(Object.assign(new Image(), { className: 'thumb', src: st.favicon, alt: '' }));
    }).catch(() => {
      const stat = $(`hs-stat-${i}`);
      if (stat) stat.textContent = 'Kapalı';
    });
  });
}

/** Keeps the backdrop (the profile's world) inside the stage's rounded frame while the home page is shown. */
let stageWatch = null;
export function syncStage() {
  const el = $('hm-stage');
  const css = document.documentElement.style;
  if (!el) return;
  const r = el.getBoundingClientRect();
  css.setProperty('--stage-x', `${r.left}px`);
  css.setProperty('--stage-y', `${r.top}px`);
  css.setProperty('--stage-w', `${r.width}px`);
  css.setProperty('--stage-h', `${r.height}px`);
}
function watchStage() {
  stageWatch?.disconnect();
  const el = $('hm-stage');
  if (!el) return;
  stageWatch = new ResizeObserver(syncStage);
  stageWatch.observe(el);
  // The page's entrance animation moves the stage for a moment; follow it until it settles.
  const until = performance.now() + 900;
  const follow = () => {
    syncStage();
    if (performance.now() < until && $('hm-stage') === el) requestAnimationFrame(follow);
  };
  follow();
}
addEventListener('resize', () => { if (S.view === 'home') syncStage(); });
document.addEventListener('scroll', (e) => { if (S.view === 'home' && e.target.id === 'view') syncStage(); }, true);

afterViews.home = () => {
  watchStage();
  const p = selectedProfile();
  if (!p || !selectedAccount()) return;
  if (p.loader !== 'vanilla') {
    invoke('mods_count', { profileId: p.id }).then((n) => {
      const el = $('home-mods');
      if (el && n) {
        el.hidden = false;
        el.textContent = `${n} mod`;
      }
    });
  }
  fillStrip(p);
  if (look().homeNews) loadNews();
};

// ---- News ---------------------------------------------------------------------

let newsTimer = 0;
let newsAt = 0;

function showNews(index) {
  newsAt = index;
  document.querySelectorAll('.nc-slide').forEach((el, i) => el.classList.toggle('on', i === index));
  document.querySelectorAll('.nc-dots button').forEach((el, i) => el.classList.toggle('on', i === index));
}

function renderNews() {
  const root = $('h-news');
  if (!root || !S.news?.length) return;
  const items = S.news.slice(0, NEWS_SHOWN);
  newsAt = 0;
  root.innerHTML = `<div class="nc">${items.map((n, i) => `<button class="nc-slide ${i ? '' : 'on'}" data-a="openNews" data-i="${i}">
      <img src="${esc(n.image)}" alt="" />
      <span class="nc-text"><em>${n.kind === 'release' ? 'Sürüm' : 'Snapshot'} · ${dateTr(n.date)}</em><b>${esc(n.title)}</b></span>
    </button>`).join('')}</div>
    <div class="nc-dots">${items.map((_, i) => `<button class="${i ? '' : 'on'}" data-a="newsGo" data-i="${i}" aria-label="Haber ${i + 1}"></button>`).join('')}</div>`;
  animateIn(root);

  clearInterval(newsTimer);
  newsTimer = setInterval(() => {
    const live = $('h-news');
    if (!live) {
      clearInterval(newsTimer);
      return;
    }
    // A story shouldn't change under the cursor, or while nobody is looking.
    if (!live.matches(':hover') && !document.body.classList.contains('still')) showNews((newsAt + 1) % items.length);
  }, NEWS_SECONDS * 1000);
}

async function loadNews() {
  if (!S.news) S.news = await invoke('news_list').catch(() => []);
  renderNews();
}

actions.newsGo = ({ i }) => showNews(Number(i));

actions.openNews = async ({ i }) => {
  const item = S.news[Number(i)];
  const html = await call('news_read', { path: item.path });
  S.lightbox = 'news';
  // The body has been through the backend's allowlist sanitizer.
  $('lightbox').innerHTML = `<div class="scrim top" data-a="newsScrim"><section class="sheet wide" role="dialog" aria-label="${esc(item.title)}">
    <div class="d-head"><div class="body"><h2>${esc(item.title)}</h2><p>${dateTr(item.date)}</p></div><button class="icon-btn" data-a="closeLightbox" aria-label="Kapat">${icon('x', 17)}</button></div>
    <div class="d-body"><article class="prose">${html}</article></div>
  </section></div>`;
};
actions.newsScrim = (_, el, e) => { if (e.target === el) closeLightbox(); };

actions.homeFolder = () => call('open_folder', { profileId: selectedProfile().id });
actions.continueWorld = ({ folder }) => launch(selectedProfile(), { quick: { world: folder } });
actions.homeServer = ({ i }) => launch(selectedProfile(), { quick: { server: S.homeServers[Number(i)].address } });
actions.homeTab = async ({ tab }) => {
  const p = selectedProfile();
  await actions.openProfile({ id: p.id });
  S.page.tab = tab;
  go('profile');
};

actions.profileMenu = (_, el) => openMenu(el, S.data.profiles.map((p) => ({
  label: p.name || 'Kuruluyor', ...menuIcon(p), checked: p.id === S.data.selectedProfile,
  on: () => actions.pickProfile({ id: p.id }),
})).concat([
  { label: 'Bedrock Edition', icon: 'gamepad', on: () => go('bedrock') },
  { label: 'Yeni profil', icon: 'plus', on: () => actions.newProfile() },
]));

actions.accountMenu = (_, el) => openMenu(el, S.data.accounts.map((a) => ({
  label: a.name, html: head(a, 18), checked: a.id === S.data.selectedAccount,
  on: () => actions.pickAccount({ id: a.id }),
})).concat([{ label: 'Hesabı yönet', icon: 'shirt', on: () => go('account') }]));

actions.pickProfile = async ({ id }) => {
  await call('select_profile', { id });
  S.updates = [];
  await reloadAndRender();
};
actions.pickAccount = async ({ id }) => {
  await call('select_account', { id });
  await reloadAndRender();
};
