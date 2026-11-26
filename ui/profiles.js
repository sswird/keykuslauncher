// Profile list, the per-profile page and the edit sheet.
import {
  S, $, esc, icon, scene, spinner, hydrateBanners, animateIn, gb, toast, call, invoke, actions, views, afterViews, render, reload, reloadAndRender,
  selectedAccount, profileLine, playTime, timeAgo, playButton, profileTile, profileById, supportsQuickPlay, sizeText, memoryMax,
  LOADERS, openMenu, showLightbox, closeLightbox, go, look, setLook, menuIcon, askForm, profileImage, mediaBase, loadImage,
} from './core.js';
import { syncSliders } from './motion.js';
import { launch, showCrash } from './run.js';
import { optionsTab } from './gameopts.js';

const PROFILE_ICONS = ['box', 'pickaxe', 'sword', 'shield', 'trees', 'leaf', 'mountain', 'tent', 'compass', 'flame', 'gem', 'moon', 'sparkles', 'rocket', 'package-open', 'puzzle'];
const TAB_LABELS = [['overview', 'Genel'], ['options', 'Oyun ayarları'], ['worlds', 'Dünyalar'], ['servers', 'Sunucular'], ['shots', 'Görüntüler'], ['configs', 'Oyun dosyaları'], ['history', 'Geçmiş']];

// ---- List ------------------------------------------------------------------

const lastPlayed = (p) => (p.lastPlayed ? timeAgo(p.lastPlayed) : 'Henüz oynanmadı');

function cardHtml(p) {
  const running = Boolean(S.run[p.id]);
  const chip = running
    ? `<span class="kind-chip live">Oyunda</span>`
    : p.version ? `<span class="kind-chip" data-kind="${p.loader}">${LOADERS[p.loader]}</span>` : '';
  const facts = p.version ? `${esc(p.version)} · ${p.lastPlayed ? timeAgo(p.lastPlayed) : 'Yeni'}` : 'Kuruluyor';
  return `<article class="pcard ${p.id === S.data.selectedProfile ? 'current' : ''}" data-a="openProfile" data-id="${p.id}" data-menu="profile">
    ${scene(p)}
    ${chip}
    ${p.pinned ? `<span class="pin-mark">${icon('star', 14)}</span>` : ''}
    <div class="tools">
      <button class="icon-btn" data-a="togglePin" data-id="${p.id}" aria-label="Favori" title="${p.pinned ? 'Favoriden çıkar' : 'Favorilere ekle'}">${icon('star', 15)}</button>
      <button class="icon-btn" data-a="profileMenuAt" data-id="${p.id}" aria-label="Diğer" title="Diğer">${icon('ellipsis', 15)}</button>
    </div>
    <div class="pcard-body">
      ${profileTile(p, 17, 'pc-tile')}
      <div class="pc-text"><h3>${esc(p.name || 'Kuruluyor')}</h3><p>${facts}</p></div>
      ${p.version && !running ? `<button class="pc-play" data-a="play" data-id="${p.id}" aria-label="Oyna" title="Oyna">${icon('play', 16)}</button>` : ''}
    </div>
  </article>`;
}

const newCard = () => `<button class="pcard ghost" data-a="newMenu">
    <span class="ghost-ic">${icon('plus', 22)}</span><b>Yeni profil</b><small>Boş profil, modpack ya da içe aktar</small>
  </button>`;

function rowHtml(p) {
  const time = playTime(p.playSeconds);
  return `<div class="prow ${p.id === S.data.selectedProfile ? 'current' : ''}" data-a="openProfile" data-id="${p.id}" data-menu="profile">
    ${scene(p, 64, 40)}
    <div class="prow-main"><b>${p.pinned ? icon('star', 12, 'prow-star') : ''}${esc(p.name || 'Kuruluyor')}</b><small>${profileLine(p)}${p.group ? ` · ${esc(p.group)}` : ''}</small></div>
    <span class="prow-cell">${time || '—'}</span>
    <span class="prow-cell wide">${lastPlayed(p)}</span>
    <div class="acts">
      ${S.run[p.id] ? '<i class="dot"></i>' : p.version ? `<button class="icon-btn" data-a="play" data-id="${p.id}" aria-label="Oyna" title="Oyna">${icon('play', 15)}</button>` : ''}
      <button class="icon-btn" data-a="profileMenuAt" data-id="${p.id}" aria-label="Diğer" title="Diğer">${icon('ellipsis', 15)}</button>
    </div>
  </div>`;
}

function renderCards() {
  const root = $('pcards');
  if (!root) return;
  const q = S.profileQuery.trim().toLocaleLowerCase('tr');
  const order = {
    recent: (a, b) => b.lastPlayed - a.lastPlayed,
    name: (a, b) => a.name.localeCompare(b.name, 'tr'),
    time: (a, b) => b.playSeconds - a.playSeconds,
  }[S.profileSort];
  const groups = [...new Set(S.data.profiles.map((p) => p.group).filter(Boolean))].sort((a, b) => a.localeCompare(b, 'tr'));
  if (!groups.includes(S.profileGroup)) S.profileGroup = '';
  $('pgroups').innerHTML = groups.length ? ['', ...groups].map((g) => `<button class="${S.profileGroup === g ? 'on' : ''}" data-a="profileGroup" data-g="${esc(g)}">${esc(g || 'Hepsi')}</button>`).join('') : '';
  const list = S.data.profiles
    .filter((p) => !S.profileGroup || p.group === S.profileGroup)
    .filter((p) => !q || `${p.name} ${p.version} ${LOADERS[p.loader]} ${p.group}`.toLocaleLowerCase('tr').includes(q))
    .sort((a, b) => Number(b.pinned) - Number(a.pinned) || order(a, b));
  const grid = look().profilesView === 'grid';
  root.className = grid ? 'pcards' : 'prows';
  root.innerHTML = list.length
    ? list.map(grid ? cardHtml : rowHtml).join('') + (grid && !q && !S.profileGroup ? newCard() : '')
    : `<div class="empty">${icon('search', 28)}Eşleşen profil yok.</div>`;
  hydrateBanners(root);
}

const emptyProfiles = () => `<div class="page wide">
  <div class="head"><h1>Profiller</h1></div>
  <div class="p-empty">
    <h2>Henüz profil yok</h2>
    <p>Her profilin kendi sürümü, modları ve dünyaları olur.</p>
    <div class="p-start">
      <button class="p-choice" data-a="newProfile">${icon('plus', 22)}<b>Yeni profil</b><small>Sürümü ve mod desteğini sen seç</small></button>
      <button class="p-choice" data-a="nav" data-view="packs">${icon('package', 22)}<b>Modpack kur</b><small>Hazır paketlerden birini seç</small></button>
      <button class="p-choice" data-a="openImport">${icon('history', 22)}<b>Başka launcher'dan taşı</b><small>Resmî launcher, Prism, CurseForge</small></button>
    </div>
  </div>
</div>`;

views.profiles = () => {
  if (!S.data.profiles.length) return emptyProfiles();
  const total = S.data.profiles.reduce((sum, p) => sum + p.playSeconds, 0);
  const sorts = [['recent', 'Son oynanan'], ['name', 'Ada göre'], ['time', 'En çok oynanan']];
  const view = look().profilesView;
  return `<div class="page wide">
    <div class="head"><div class="grow"><h1>Profiller</h1><p class="head-sub">${S.data.profiles.length} profil${total >= 60 ? ` · ${playTime(total)} oynandı` : ''}</p></div>
      <button class="btn primary" data-a="newMenu">${icon('plus', 16)} Yeni ${icon('chevron-down', 14)}</button></div>
    <div class="toolbar">
      <div class="search grow" style="margin:0">${icon('search', 16)}<input class="field" id="prof-q" placeholder="Profil ara" value="${esc(S.profileQuery)}" spellcheck="false" autocomplete="off" /></div>
      <select class="field slim" id="prof-sort" aria-label="Sıralama">${sorts.map(([k, v]) => `<option value="${k}" ${S.profileSort === k ? 'selected' : ''}>${v}</option>`).join('')}</select>
      <div class="seg view-seg">
        <button class="${view === 'grid' ? 'on' : ''}" data-a="profileView" data-v="grid" aria-label="Kart görünümü" title="Kart">${icon('layout-grid', 15)}</button>
        <button class="${view === 'list' ? 'on' : ''}" data-a="profileView" data-v="list" aria-label="Liste görünümü" title="Liste">${icon('list', 15)}</button>
      </div>
    </div>
    <div class="group-chips" id="pgroups"></div>
    <div class="pcards" id="pcards"></div>
  </div>`;
};

function profileItems(id) {
  const p = profileById(id);
  return [
    ...(p.version && !S.run[id] ? [{ label: 'Oyna', icon: 'play', on: () => launch(p) }] : []),
    ...(p.version && !S.run[id] ? [{ label: 'Demo modunda oyna', icon: 'gamepad', on: () => launch(p, { quick: 'demo' }) }] : []),
    ...(id !== S.data.selectedProfile ? [{ label: 'Seçili yap', icon: 'check', on: async () => { await call('select_profile', { id }); await reload(); renderCards(); } }] : []),
    { label: p.pinned ? 'Favoriden çıkar' : 'Favorilere ekle', icon: 'star', on: () => actions.togglePin({ id }) },
    { label: 'Düzenle', icon: 'pencil', on: () => actions.editProfile({ id }) },
    { label: 'Kopyala', icon: 'copy', on: () => actions.duplicateProfile({ id }) },
    { label: 'Klasörü aç', icon: 'folder-open', on: () => actions.openFolder({ id }) },
  ];
}

actions.profileMenuAt = ({ id }, el) => openMenu(el, profileItems(id));

actions.profileView = ({ v }, el) => {
  setLook('profilesView', v);
  el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
  syncSliders();
  renderCards();
  animateIn($('pcards'));
};

document.addEventListener('contextmenu', (e) => {
  const card = e.target.closest('[data-menu=profile]');
  if (!card) return;
  const spot = { left: e.clientX, top: e.clientY, bottom: e.clientY };
  openMenu({ getBoundingClientRect: () => spot }, profileItems(card.dataset.id));
});

afterViews.profiles = renderCards;

actions.profileGroup = ({ g }) => {
  S.profileGroup = g;
  renderCards();
  animateIn($('pcards'));
};

actions.togglePin = async ({ id }) => {
  const p = profileById(id);
  await call('profile_pin', { id, pinned: !p.pinned });
  await reload();
  renderCards();
};

document.addEventListener('input', (e) => {
  if (e.target.id === 'prof-q') {
    S.profileQuery = e.target.value;
    renderCards();
    animateIn($('pcards'));
  }
  if (e.target.id === 'cfg-q') {
    S.page.cfgQuery = e.target.value;
    $('cfg-list').innerHTML = configRows();
  }
});
document.addEventListener('change', (e) => {
  if (e.target.id !== 'prof-sort') return;
  S.profileSort = e.target.value;
  renderCards();
  animateIn($('pcards'));
});

actions.newMenu = (_, el) => openMenu(el, [
  { label: 'Boş profil', icon: 'box', on: () => actions.newProfile() },
  { label: 'Modpack kur', icon: 'package', on: () => go('packs') },
  { label: 'Dosyadan içe aktar', icon: 'file-up', on: () => actions.packFile() },
  { label: 'Yedekten geri yükle', icon: 'archive-restore', on: () => actions.packFile() },
  { label: "Başka launcher'dan taşı", icon: 'history', on: () => actions.openImport() },
]);

// ---- Profile page ----------------------------------------------------------

actions.openProfile = async ({ id }) => {
  if (S.data.selectedProfile !== id) {
    await call('select_profile', { id });
    await reload();
  }
  S.page = { id, tab: 'overview' };
  go('profile');
};

views.profile = () => {
  const p = profileById(S.page.id);
  if (!p) {
    S.view = 'profiles';
    return views.profiles();
  }
  const time = playTime(p.playSeconds);
  return `<section class="p-banner">
      <div class="p-art">${scene(p, 320, 100)}</div>
      <button class="back" data-a="nav" data-view="profiles">${icon('arrow-left', 12)} Profiller</button>
      <header class="p-head">
        ${profileTile(p, 28, 'xl')}
        <div class="body">
          <h1>${esc(p.name || 'Kuruluyor')}</h1>
          <p>${profileLine(p)}${time ? ` · ${time} oynandı` : ''}</p>
        </div>
        <div data-play-slot="${p.id}">${playButton(p)}</div>
      </header>
    </section>
    <div class="page wide after-banner">
      <nav class="d-tabs page-tabs">${TAB_LABELS.map(([k, v]) => `<button class="${S.page.tab === k ? 'on' : ''}" data-a="profileTab" data-tab="${k}">${v}</button>`).join('')}</nav>
      <div id="p-body">${spinner()}</div>
    </div>`;
};

let tabSeq = 0;

async function loadTab(animate = true) {
  const seq = ++tabSeq;
  const { id, tab } = S.page;
  const html = await TABS[tab](id).catch((e) => `<div class="empty">${icon('triangle-alert', 28)}${esc(e)}</div>`);
  const body = $('p-body');
  if (seq !== tabSeq || !body) return;
  body.innerHTML = html;
  AFTER_TAB[tab]?.(id);
  if (animate) animateIn(body);
}

afterViews.profile = () => loadTab();

actions.profileTab = ({ tab }) => {
  S.page.tab = tab;
  render();
};

const TABS = {
  options: optionsTab,

  async overview(id) {
    const p = profileById(id);
    const [mods, size, update, worlds] = await Promise.all([
      invoke('mods_count', { profileId: id }),
      invoke('profile_stats', { profileId: id }),
      p.pack?.source ? invoke('pack_check_update', { profileId: id }).catch(() => null) : Promise.resolve(null),
      invoke('worlds_list', { profileId: id }).catch(() => []),
    ]);
    S.page.packUpdate = update;
    S.page.worlds = worlds;
    const memory = gb(p.memoryMb || S.data.settings.memoryMb);
    const stat = (ic, value, label) => `<div class="ov-stat"><span class="ov-ic">${icon(ic, 17)}</span><span class="ov-val"><b>${value}</b><small>${label}</small></span></div>`;
    const action = (a, ic, label, extra = '') => `<button class="ov-act" data-a="${a}" ${extra}>${icon(ic, 18)}<span>${label}</span></button>`;
    const canEnter = supportsQuickPlay(p.version);
    const recent = worlds.slice(0, 3).map((w) => `<div class="row ov-world">
        ${w.icon ? `<img class="tile" src="${w.icon}" alt="" />` : `<div class="tile">${icon('earth', 18)}</div>`}
        <div class="body"><div class="title">${esc(w.name)}</div><div class="sub">${esc([w.mode, timeAgo(w.lastPlayed)].filter(Boolean).join(' · '))}</div></div>
        ${canEnter ? `<button class="icon-btn" data-a="worldEnter" data-folder="${esc(w.folder)}" aria-label="Bu dünyaya gir" title="Bu dünyaya gir">${icon('play', 16)}</button>` : ''}
      </div>`).join('');
    return `<div class="ov-stats">
      ${stat('puzzle', p.loader === 'vanilla' ? '—' : mods, 'Mod')}
      ${stat('hard-drive', sizeText(size), 'Disk')}
      ${stat('clock', playTime(p.playSeconds) || '0 dk', 'Oynama')}
      ${stat('memory-stick', memory, 'Bellek')}
    </div>
    ${p.pack ? `<div class="notice pack-row">
      ${icon('package', 17)}<span class="grow"><b>${esc(p.pack.name)}</b> ${esc(p.pack.versionName)}${update ? ` · yeni sürüm: ${esc(update.name)}` : ''}</span>
      ${update ? `<button class="btn primary" data-a="packUpdate">${icon('circle-arrow-up', 15)} Güncelle</button>` : ''}
    </div>` : ''}
    <div class="ov-grid">
      <section class="ov-card">
        <h4>Hızlı işlemler</h4>
        <div class="ov-acts">
          ${p.loader !== 'vanilla' ? action('goMods', 'puzzle', 'Modlar') : action('profileTab', 'sliders-horizontal', 'Oyun ayarları', 'data-tab="options"')}
          ${action('editProfile', 'pencil', 'Düzenle', `data-id="${id}"`)}
          ${action('openFolder', 'folder-open', 'Klasör', `data-id="${id}"`)}
          ${action('profileMore', 'ellipsis', 'Diğer', `data-id="${id}"`)}
        </div>
      </section>
      <section class="ov-card">
        <h4>Son dünyalar ${worlds.length > 3 ? `<button class="ov-link" data-a="profileTab" data-tab="worlds">Hepsi (${worlds.length})</button>` : ''}</h4>
        ${recent ? `<div class="list">${recent}</div>` : `<p class="ov-none">${icon('earth', 15)} Henüz dünya yok. Oyunda bir dünya açınca burada görünür.</p>`}
      </section>
    </div>
    <h3 class="section">Notlar</h3>
    <textarea class="field notes" id="p-notes" placeholder="Bu profil hakkında not al: mod listesi, sunucu şifresi, yapılacaklar" spellcheck="false">${esc(p.notes)}</textarea>`;
  },

  async worlds(id) {
    const p = profileById(id);
    const [worlds, backups] = await Promise.all([
      call('worlds_list', { profileId: id }),
      invoke('worlds_backups', { profileId: id }),
    ]);
    S.page.worlds = worlds;
    const canEnter = supportsQuickPlay(p.version);
    const rows = worlds.map((w) => {
      const facts = [w.mode, w.hardcore ? 'Zorlu' : null, w.version, timeAgo(w.lastPlayed), w.size ? sizeText(w.size) : null].filter(Boolean).join(' · ');
      return `<div class="row">
        ${w.icon ? `<img class="tile" src="${w.icon}" alt="" />` : `<div class="tile">${icon('earth', 18)}</div>`}
        <div class="body"><div class="title">${esc(w.name)}</div><div class="sub">${esc(facts)}</div></div>
        <div class="acts">
          ${canEnter ? `<button class="icon-btn" data-a="worldEnter" data-folder="${esc(w.folder)}" aria-label="Bu dünyaya gir" title="Bu dünyaya gir">${icon('play', 16)}</button>` : ''}
          <button class="icon-btn" data-a="worldBackup" data-folder="${esc(w.folder)}" aria-label="Yedekle" title="Yedekle">${icon('archive', 16)}</button>
          <button class="icon-btn" data-a="worldMore" data-folder="${esc(w.folder)}" aria-label="Diğer" title="Diğer">${icon('ellipsis', 16)}</button>
          <button class="icon-btn" data-a="worldDelete" data-folder="${esc(w.folder)}" data-arm aria-label="Dünyayı sil" title="Sil">${icon('trash-2', 16)}</button>
        </div>
      </div>`;
    }).join('');
    const backupRows = backups.map((b) => `<div class="row">
      <div class="tile">${icon(b.automatic ? 'history' : 'archive', 18)}</div>
      <div class="body"><div class="title">${esc(b.world)}</div><div class="sub">${b.automatic ? 'Otomatik · ' : ''}${timeAgo(b.created)} · ${sizeText(b.size)}</div></div>
      <div class="acts">
        <button class="icon-btn" data-a="backupRestore" data-file="${esc(b.file)}" aria-label="Geri yükle" title="Yeni dünya olarak geri yükle">${icon('archive-restore', 16)}</button>
        <button class="icon-btn" data-a="backupDelete" data-file="${esc(b.file)}" data-arm aria-label="Sil">${icon('trash-2', 16)}</button>
      </div>
    </div>`).join('');
    return `<div class="toolbar"><button class="btn" data-a="worldImport">${icon('file-up', 15)} Zipten dünya ekle</button></div>
      ${rows ? `<div class="list">${rows}</div>` : `<div class="empty">${icon('earth', 28)}Henüz dünya yok.</div>`}
      ${backupRows ? `<h3 class="section">Yedekler</h3><div class="list">${backupRows}</div>` : ''}`;
  },

  async servers(id) {
    const list = await invoke('servers_list', { profileId: id });
    S.page.servers = list;
    const rows = list.map((s, i) => `<div class="row">
      ${s.icon ? `<img class="tile" id="srv-icon-${i}" src="data:image/png;base64,${esc(s.icon)}" alt="" />` : `<div class="tile" id="srv-icon-${i}">${icon('server', 18)}</div>`}
      <div class="body"><div class="title">${esc(s.name)}</div><div class="sub" id="srv-motd-${i}">${esc(s.address)}</div></div>
      <span class="sub dim" id="srv-stat-${i}">${icon('loader-circle', 14, 'spin')}</span>
      <div class="acts">
        <button class="icon-btn" data-a="serverJoin" data-i="${i}" aria-label="Katıl" title="Katıl">${icon('play', 16)}</button>
        <button class="icon-btn" data-a="serverMove" data-i="${i}" data-d="-1" aria-label="Yukarı taşı" title="Yukarı taşı" ${i === 0 ? 'disabled' : ''}>${icon('chevron-up', 16)}</button>
        <button class="icon-btn" data-a="serverMove" data-i="${i}" data-d="1" aria-label="Aşağı taşı" title="Aşağı taşı" ${i === list.length - 1 ? 'disabled' : ''}>${icon('chevron-down', 16)}</button>
        <button class="icon-btn" data-a="serverEdit" data-i="${i}" aria-label="Düzenle" title="Düzenle">${icon('pencil', 16)}</button>
        <button class="icon-btn" data-a="serverRemove" data-i="${i}" data-arm aria-label="Sil">${icon('trash-2', 16)}</button>
      </div>
    </div>`).join('');
    return `<form class="inline server-form" data-form="server">
      <input class="field" name="name" placeholder="Ad (isteğe bağlı)" maxlength="40" autocomplete="off" spellcheck="false" />
      <input class="field" name="address" placeholder="Adres: oyna.ornek.com" maxlength="255" autocomplete="off" spellcheck="false" />
      <button class="btn primary">${icon('plus', 15)} Ekle</button>
    </form>
    ${selectedAccount()?.kind === 'offline' ? '<p class="sheet-hint">Offline hesapla sadece online-mode kapalı sunuculara girilir.</p>' : ''}
    ${rows ? `<div class="list">${rows}</div>` : `<div class="empty">${icon('server', 28)}Henüz sunucu yok.</div>`}`;
  },

  async shots(id) {
    const list = await invoke('screenshots_list', { profileId: id });
    S.page.shots = list;
    return list.length
      ? `<div class="toolbar"><span class="sub">${list.length} görüntü</span><button class="btn push" data-a="shotsFolder">${icon('folder-open', 15)} Klasörü aç</button></div><div class="gallery">${list.map((s) => `<button data-a="shotOpen" data-file="${esc(s.file)}" aria-label="${esc(s.file)}"><img src="http://keykus.localhost/shot/${id}/${encodeURIComponent(s.file)}" alt="" loading="lazy" /></button>`).join('')}</div>`
      : `<div class="empty">${icon('images', 28)}Henüz ekran görüntüsü yok.<br />Oyunda F2'ye basınca burada görünür.</div>`;
  },

  async configs(id) {
    S.page.configs = await call('config_list', { profileId: id });
    S.page.cfgQuery = '';
    return S.page.configs.length
      ? `<div class="search">${icon('search', 16)}<input class="field" id="cfg-q" placeholder="Ayar dosyası ara" spellcheck="false" autocomplete="off" /></div>
         <div class="list" id="cfg-list">${configRows()}</div>`
      : `<div class="empty">${icon('file-text', 28)}Düzenlenecek ayar dosyası yok.<br />Oyun bir kez açılınca burada görünür.</div>`;
  },

  async history(id) {
    const [sessions, reports] = await Promise.all([
      invoke('history_list', { profileId: id }),
      invoke('crash_reports', { profileId: id }),
    ]);
    const outcome = { ok: ['circle-check', 'Normal kapandı'], stopped: ['square', 'Durduruldu'], crashed: ['circle-x', 'Çöktü'], error: ['circle-x', 'Başlatılamadı'] };
    const sessionRows = sessions.slice(0, 40).map((s) => {
      const [ic, text] = outcome[s.outcome] ?? outcome.ok;
      const bad = s.outcome === 'crashed' || s.outcome === 'error';
      return `<div class="row">
        <div class="tile ${bad ? 'bad' : ''}">${icon(ic, 18)}</div>
        <div class="body"><div class="title">${text}</div><div class="sub">${timeAgo(s.at)}${s.seconds >= 60 ? ` · ${playTime(s.seconds)}` : ''}${s.code ? ` · çıkış kodu ${s.code}` : ''}</div></div>
      </div>`;
    }).join('');
    const reportRows = reports.slice(0, 20).map((r) => `<div class="row click" data-a="reportOpen" data-file="${esc(r.file)}">
      <div class="tile">${icon('file-text', 18)}</div>
      <div class="body"><div class="title">${r.file === 'logs/latest.log' ? 'Son oyun kaydı' : esc(r.file.replace('crash-reports/', ''))}</div><div class="sub">${timeAgo(r.at)} · ${sizeText(r.size)}</div></div>
      ${icon('chevron-right', 16)}
    </div>`).join('');
    return `${reportRows ? `<h3 class="section first">Kayıtlar ve çökme raporları</h3><div class="list">${reportRows}</div>` : ''}
      <h3 class="section ${reportRows ? '' : 'first'}">Son oturumlar</h3>
      ${sessionRows ? `<div class="list">${sessionRows}</div>` : `<div class="empty">${icon('history', 28)}Bu profil henüz açılmadı.</div>`}`;
  },
};

const AFTER_TAB = {
  servers() {
    (S.page.servers ?? []).forEach((s, i) => {
      invoke('server_ping', { address: s.address })
        .then((status) => {
          const stat = $(`srv-stat-${i}`);
          if (!stat) return;
          stat.innerHTML = `${icon('users', 13)} ${status.online}/${status.max} · ${status.latencyMs} ms`;
          stat.classList.add('pinged');
          if (status.motd) $(`srv-motd-${i}`).textContent = status.motd;
          if (status.favicon) {
            const old = $(`srv-icon-${i}`);
            const img = document.createElement('img');
            img.className = 'tile';
            img.src = status.favicon;
            img.alt = '';
            old?.replaceWith(img);
          }
        })
        .catch(() => {
          const stat = $(`srv-stat-${i}`);
          if (stat) stat.textContent = 'Kapalı';
        });
    });
  },
};

function configRows() {
  const q = (S.page.cfgQuery ?? '').trim().toLowerCase();
  const list = S.page.configs.filter((f) => !q || f.path.toLowerCase().includes(q)).slice(0, 200);
  return list.map((f) => `<div class="row click" data-a="configOpen" data-file="${esc(f.path)}">
    <div class="tile">${icon('file-text', 18)}</div>
    <div class="body"><div class="title">${esc(f.path.split('/').pop())}</div><div class="sub">${esc(f.path)} · ${sizeText(f.size)}</div></div>
    ${icon('chevron-right', 16)}
  </div>`).join('') || `<div class="empty">${icon('search', 28)}Eşleşen dosya yok.</div>`;
}

Object.assign(actions, {
  configOpen: async ({ file }) => {
    const text = await call('config_read', { profileId: S.page.id, file });
    S.configEdit = file;
    $('overlay').innerHTML = `<div class="scrim"><section class="sheet wide" role="dialog" aria-label="${esc(file)}">
      <div class="d-head"><div class="body"><h2>${esc(file.split('/').pop())}</h2><p>${esc(file)}</p></div><button class="icon-btn" data-a="configClose" aria-label="Kapat">${icon('x', 17)}</button></div>
      <textarea class="code" id="cfg-text" spellcheck="false"></textarea>
      <div class="sheet-foot pad"><span class="sheet-hint">Önceki hali .bak olarak saklanır.</span><div class="grow"></div>
        <button class="btn" data-a="configClose">Vazgeç</button>
        <button class="btn primary" data-a="configSave">${icon('save', 15)} Kaydet</button></div>
    </section></div>`;
    $('cfg-text').value = text;
    $('cfg-text').focus();
  },
  configClose: () => {
    S.configEdit = null;
    $('overlay').innerHTML = '';
  },
  configSave: async () => {
    await call('config_write', { profileId: S.page.id, file: S.configEdit, text: $('cfg-text').value });
    toast('Kaydedildi');
    actions.configClose();
  },
});

async function openPackWorld(folder) {
  const packs = await call('datapacks_list', { profileId: S.page.id, folder });
  S.packWorld = folder;
  const rows = packs.map((p) => `<div class="row">
    <div class="tile">${icon('package-open', 18)}</div>
    <div class="body"><div class="title">${esc(p.file)}</div><div class="sub">${sizeText(p.size)}</div></div>
    <div class="acts"><button class="icon-btn" data-a="packRemove" data-file="${esc(p.file)}" data-arm aria-label="Sil">${icon('trash-2', 16)}</button></div>
  </div>`).join('');
  $('overlay').innerHTML = `<div class="scrim"><section class="sheet" role="dialog" aria-label="Veri paketleri">
    <h2>Veri paketleri</h2>
    <p class="sheet-hint">${esc(folder)} dünyasında çalışır. Oyun açıksa dünyaya yeniden girmen gerekir.</p>
    ${rows ? `<div class="list">${rows}</div>` : `<div class="empty">${icon('package-open', 28)}Bu dünyada veri paketi yok.</div>`}
    <div class="sheet-foot">
      <button class="btn" data-a="packBrowse">${icon('external-link', 15)} Modrinth'te bul</button>
      <div class="grow"></div>
      <button class="btn" data-a="packWorldClose">Kapat</button>
      <button class="btn primary" data-a="packAdd">${icon('plus', 15)} Dosya ekle</button>
    </div>
  </section></div>`;
}

function copyWorldMenu(folder, el) {
  const others = S.data.profiles.filter((p) => p.id !== S.page.id && p.version);
  if (!others.length) {
    toast('Kopyalanacak başka profil yok');
    return;
  }
  openMenu(el, others.map((p) => ({
    label: p.name, ...menuIcon(p),
    on: async () => {
      toast('Kopyalanıyor');
      await call('worlds_copy', { profileId: S.page.id, folder, targetId: p.id });
      toast(`${p.name} profiline kopyalandı`);
    },
  })));
}

async function exportWorld(folder) {
  if (await call('worlds_export', { profileId: S.page.id, folder })) toast('Dünya kaydedildi');
}

const reloadTab = () => { if (S.view === 'profile') loadTab(false); };
const pageProfile = () => profileById(S.page.id);

Object.assign(actions, {
  goMods: () => go('mods'),
  profileMore: ({ id }, el) => openMenu(el, [
    { label: 'Profili kopyala', icon: 'copy', on: () => actions.duplicateProfile({ id }) },
    { label: 'Dışa aktar', icon: 'share-2', on: () => actions.packExport() },
    { label: 'Masaüstü kısayolu', icon: 'monitor', on: () => actions.makeShortcut() },
    { label: 'Oyun ayarlarını kopyala', icon: 'sliders-horizontal', on: () => actions.copyOptionsMenu({}, el) },
    ...(pageProfile()?.version ? [{ label: 'Demo modunda oyna', icon: 'gamepad', on: () => launch(pageProfile(), { quick: 'demo' }) }] : []),
    { label: 'Dosyaları onar', icon: 'wrench', on: () => actions.repairProfile() },
  ]),
  packExport: async () => {
    const choice = await askForm({
      iconName: 'share-2',
      title: 'Dışa aktar',
      okLabel: 'Kaydet',
      fields: [
        { name: 'format', label: 'Biçim', value: 'mrpack', options: [['mrpack', 'Modrinth'], ['curseforge', 'CurseForge'], ['backup', 'Tam yedek']] },
        { name: 'worlds', label: 'Tam yedekte dünyalar', value: '1', options: [['1', 'Dahil'], ['0', 'Hariç']] },
        { name: 'shots', label: 'Tam yedekte ekran görüntüleri', value: '0', options: [['1', 'Dahil'], ['0', 'Hariç']] },
      ],
    });
    if (!choice) return;
    toast('Hazırlanıyor');
    const res = await call('pack_export', {
      profileId: S.page.id, format: choice.format, worlds: choice.worlds === '1', screenshots: choice.shots === '1', path: null,
    });
    if (!res) return;
    if (choice.format === 'backup') toast(`Yedek kaydedildi: ${res.linked} dosya`);
    else toast(`Kaydedildi: ${res.linked} bağlantı, ${res.bundled} dosya içinde`);
  },
  packUpdate: async () => {
    const p = pageProfile();
    const update = S.page.packUpdate;
    if (!update) return;
    await call('pack_install', { source: p.pack.source, id: p.pack.project, version: update.version, updateProfile: p.id, title: null });
    S.run[p.id] = { state: 'preparing', stage: 'Modpack güncelleniyor', done: 0, total: 0, speed: 0 };
    go('home');
  },
  makeShortcut: async () => {
    await call('create_shortcut', { profileId: S.page.id });
    toast('Masaüstüne kısayol eklendi');
  },
  copyOptionsMenu: (_, el) => {
    const others = S.data.profiles.filter((p) => p.id !== S.page.id && p.version);
    if (!others.length) {
      toast('Kopyalanacak başka profil yok');
      return;
    }
    openMenu(el, others.map((p) => ({
      label: p.name, ...menuIcon(p),
      on: async () => {
        const n = await call('copy_game_options', { from: p.id, to: S.page.id });
        toast(n ? 'Tuşlar ve ayarlar kopyalandı' : 'O profilde henüz ayar yok');
      },
    })));
  },
  repairProfile: () => launch(pageProfile(), { repair: true }),
  duplicateProfile: async ({ id }) => {
    toast('Kopyalanıyor');
    await call('duplicate_profile', { id });
    toast('Profil kopyalandı');
    await reload();
    go('profiles');
  },
  openFolder: ({ id }) => call('open_folder', { profileId: id ?? null }),

  worldImport: async () => {
    const name = await call('worlds_import', { profileId: S.page.id });
    if (!name) return;
    toast(`${name} eklendi`);
    reloadTab();
  },
  worldMore: ({ folder }, el) => openMenu(el, [
    { label: 'Yeniden adlandır', icon: 'pencil', on: () => actions.worldRename({ folder }) },
    ...(S.page.worlds?.find((w) => w.folder === folder)?.seed ? [{ label: "Seed'i kopyala", icon: 'dices', on: () => actions.worldSeed({ folder }) }] : []),
    { label: 'Veri paketleri', icon: 'package-open', on: () => openPackWorld(folder) },
    { label: 'Başka profile kopyala', icon: 'copy', on: () => copyWorldMenu(folder, el) },
    { label: 'Zip olarak kaydet', icon: 'file-down', on: () => exportWorld(folder) },
    { label: 'Klasörü aç', icon: 'folder-open', on: () => actions.worldOpen({ folder }) },
  ]),
  packWorldClose: () => {
    S.packWorld = null;
    $('overlay').innerHTML = '';
  },
  packAdd: async () => {
    const n = await call('datapacks_pick', { profileId: S.page.id, folder: S.packWorld });
    if (n) openPackWorld(S.packWorld);
  },
  packRemove: async ({ file }) => {
    await call('datapacks_remove', { profileId: S.page.id, folder: S.packWorld, file });
    openPackWorld(S.packWorld);
  },
  packBrowse: () => call('open_url', { url: 'https://modrinth.com/datapacks' }),
  shotsFolder: () => call('open_screenshots', { profileId: S.page.id }),
  worldEnter: ({ folder }) => launch(pageProfile(), { quick: { world: folder } }),
  worldOpen: ({ folder }) => call('worlds_open', { profileId: S.page.id, folder }),
  worldDelete: async ({ folder }) => {
    await call('worlds_delete', { profileId: S.page.id, folder });
    reloadTab();
  },
  worldBackup: async ({ folder }) => {
    toast('Yedekleniyor');
    await call('worlds_backup', { profileId: S.page.id, folder });
    toast('Dünya yedeklendi');
    reloadTab();
  },
  backupRestore: async ({ file }) => {
    const name = await call('worlds_restore', { profileId: S.page.id, file });
    toast(`${name} olarak geri yüklendi`);
    reloadTab();
  },
  backupDelete: async ({ file }) => {
    await call('worlds_backup_delete', { profileId: S.page.id, file });
    reloadTab();
  },

  serverJoin: ({ i }) => launch(pageProfile(), { quick: { server: S.page.servers[Number(i)].address } }),
  serverRemove: async ({ i }) => {
    await call('servers_remove', { profileId: S.page.id, address: S.page.servers[Number(i)].address });
    reloadTab();
  },
  serverMove: async ({ i, d }) => {
    const index = Number(i) + Number(d);
    if (index < 0 || index >= S.page.servers.length) return;
    await call('servers_move', { profileId: S.page.id, address: S.page.servers[Number(i)].address, index });
    reloadTab();
  },
  serverEdit: async ({ i }) => {
    const s = S.page.servers[Number(i)];
    const policy = s.textures === true ? 'yes' : s.textures === false ? 'no' : 'ask';
    const v = await askForm({
      iconName: 'server',
      title: 'Sunucuyu düzenle',
      fields: [
        { name: 'name', label: 'Ad', value: s.name, max: 40 },
        { name: 'address', label: 'Adres', value: s.address, max: 255 },
        { name: 'textures', label: 'Sunucunun kaynak paketi', value: policy, options: [['ask', 'Sor'], ['yes', 'Kabul et'], ['no', 'Reddet']] },
      ],
    });
    if (!v) return;
    const textures = v.textures === 'yes' ? true : v.textures === 'no' ? false : null;
    await call('servers_update', { profileId: S.page.id, oldAddress: s.address, name: v.name, address: v.address, textures });
    reloadTab();
  },

  shotOpen: ({ file }) => {
    const url = `http://keykus.localhost/shot/${S.page.id}/${encodeURIComponent(file)}`;
    S.page.shot = file;
    showLightbox(url, `<button class="icon-btn" data-a="shotCopy" aria-label="Kopyala" title="Panoya kopyala">${icon('copy', 17)}</button>
      <button class="icon-btn" data-a="shotWallpaper" aria-label="Arka plan yap" title="Launcher'ın arka planı yap">${icon('image', 17)}</button>
      <button class="icon-btn" data-a="shotReveal" aria-label="Klasörde göster" title="Klasörde göster">${icon('folder-open', 17)}</button>
      <button class="icon-btn" data-a="shotDelete" data-file="${esc(file)}" data-arm aria-label="Sil" title="Sil">${icon('trash-2', 17)}</button>`);
  },
  shotCopy: async () => {
    const url = `http://keykus.localhost/shot/${S.page.id}/${encodeURIComponent(S.page.shot)}`;
    try {
      // The page may only fetch from the backend bridge; images load through <img>, which CORS keeps readable.
      const img = await loadImage(url);
      const canvas = document.createElement('canvas');
      canvas.width = img.naturalWidth;
      canvas.height = img.naturalHeight;
      canvas.getContext('2d').drawImage(img, 0, 0);
      const png = await new Promise((resolve) => canvas.toBlob(resolve, 'image/png'));
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })]);
      toast('Görüntü panoya kopyalandı');
    } catch {
      toast('Panoya kopyalanamadı', true);
    }
  },
  shotWallpaper: async () => {
    await call('screenshot_wallpaper', { profileId: S.page.id, file: S.page.shot });
    // A new number makes the backdrop load the new picture instead of the cached one.
    setLook('wallpaper', Date.now());
    setLook('bg', 'image');
    toast('Arka plan değişti');
  },
  shotReveal: () => call('screenshot_reveal', { profileId: S.page.id, file: S.page.shot }),
  worldRename: async ({ folder }) => {
    const w = S.page.worlds?.find((x) => x.folder === folder);
    const v = await askForm({ iconName: 'pencil', title: 'Dünyayı yeniden adlandır', fields: [{ name: 'name', label: 'Yeni ad', value: w?.name ?? folder, max: 64 }] });
    if (!v) return;
    await call('worlds_rename', { profileId: S.page.id, folder, name: v.name });
    toast('Dünyanın adı değişti');
    reloadTab();
  },
  worldSeed: async ({ folder }) => {
    const seed = S.page.worlds?.find((x) => x.folder === folder)?.seed;
    if (!seed) return;
    await navigator.clipboard.writeText(seed);
    toast(`Seed kopyalandı: ${seed}`);
  },
  shotDelete: async ({ file }) => {
    await call('screenshots_delete', { profileId: S.page.id, file });
    closeLightbox();
    reloadTab();
  },

  reportOpen: async ({ file }) => {
    const view = await call('crash_read', { profileId: S.page.id, name: file });
    showCrash({ profileId: S.page.id, findings: view.findings, report: file, text: view.text });
  },
});

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'server') return;
  e.preventDefault();
  const { name, address } = e.target.elements;
  await call('servers_add', { profileId: S.page.id, name: name.value, address: address.value });
  reloadTab();
});

// ---- Edit sheet ------------------------------------------------------------

function versionOptions(current) {
  const list = S.versions.filter((v) => v.kind === 'release' || (S.data.settings.showSnapshots && v.kind === 'snapshot') || (S.data.settings.showOld && v.kind.startsWith('old_')) || v.id === current);
  const ids = list.map((v) => v.id);
  if (current && !ids.includes(current)) ids.unshift(current);
  return ids.map((id) => `<option value="${esc(id)}" ${id === current ? 'selected' : ''}>${esc(id)}</option>`).join('');
}

function loaderVersionOptions(d) {
  const list = S.loaderVersions[`${d.loader}:${d.version}`];
  const options = [`<option value="">En güncel</option>`];
  const ids = list ?? [];
  if (d.loaderVersion && !ids.includes(d.loaderVersion)) options.push(`<option value="${esc(d.loaderVersion)}" selected>${esc(d.loaderVersion)}</option>`);
  ids.slice(0, 60).forEach((v) => options.push(`<option value="${esc(v)}" ${v === d.loaderVersion ? 'selected' : ''}>${esc(v)}</option>`));
  return options.join('');
}

export function renderSheet() {
  const root = $('overlay');
  const d = S.draft;
  if (!d) {
    if (S.importList === null) root.innerHTML = '';
    return;
  }
  root.innerHTML = `<div class="scrim" data-a="scrim">
    <form class="sheet" data-form="profile">
      <h2>${d.id ? 'Profili düzenle' : 'Yeni profil'}</h2>
      <div class="form-row">
        <label>Ad</label>
        <input class="field" id="d-name" value="${esc(d.name)}" placeholder="Hayatta kalma" maxlength="40" autocomplete="off" spellcheck="false" />
      </div>
      <div class="form-row">
        <label>Sürüm</label>
        <select class="field" id="d-version">${versionOptions(d.version)}</select>
      </div>
      <div class="form-row">
        <label>Mod desteği</label>
        <div class="seg">${Object.entries(LOADERS).map(([k, v]) => `<button type="button" class="${d.loader === k ? 'on' : ''}" data-a="draftLoader" data-v="${k}">${v}</button>`).join('')}</div>
      </div>
      <div class="form-row">
        <label>Grup</label>
        <input class="field" id="d-group" value="${esc(d.group)}" placeholder="Boş bırakabilirsin" maxlength="24" list="d-groups" autocomplete="off" spellcheck="false" />
        <datalist id="d-groups">${[...new Set(S.data.profiles.map((p) => p.group).filter(Boolean))].map((g) => `<option value="${esc(g)}"></option>`).join('')}</datalist>
      </div>
      <div class="form-row">
        <label>Bellek <span id="d-mem-val">${d.memoryMb ? gb(d.memoryMb) : 'Varsayılan'}</span></label>
        <input type="range" id="d-mem" min="0" max="${memoryMax()}" step="512" value="${d.memoryMb}" aria-label="Bellek" />
      </div>
      <div class="form-row">
        <label>İkon</label>
        <div class="icons">${PROFILE_ICONS.map((n) => `<button type="button" class="${d.icon === n ? 'on' : ''}" data-a="draftIcon" data-v="${n}" aria-label="${n}">${icon(n, 18)}</button>`).join('')}<button type="button" class="pick-img ${profileImage(d) ? 'on' : ''}" data-a="draftIconImage" aria-label="Görsel seç" title="Kendi görselini seç">${profileImage(d) ? `<img src="${esc(profileImage(d))}" alt="" />` : icon('image', 18)}</button></div>
      </div>
      <details class="adv" ${d.adv ? 'open' : ''}>
        <summary>${icon('chevron-right', 14)} Gelişmiş</summary>
        ${d.loader !== 'vanilla' ? `<div class="form-row"><label>${LOADERS[d.loader]} sürümü</label><select class="field" id="d-loader-version">${loaderVersionOptions(d)}</select></div>` : ''}
        <div class="form-row"><label>Java yolu</label><input class="field" id="d-java" value="${esc(d.javaPath)}" placeholder="Boş: genel ayar" spellcheck="false" /></div>
        <div class="form-row"><label>JVM argümanları</label><input class="field" id="d-jvm" value="${esc(d.jvmArgs)}" placeholder="Boş: genel ayar" spellcheck="false" /></div>
        <div class="form-row"><label>Pencere boyutu</label><div class="inline">
          <input class="field" id="d-width" type="number" min="0" max="7680" value="${d.width || ''}" placeholder="Genişlik" />
          <input class="field" id="d-height" type="number" min="0" max="4320" value="${d.height || ''}" placeholder="Yükseklik" />
        </div></div>
        <div class="set compact"><span>Tam ekran başlat</span><button type="button" class="switch ${d.fullscreen ? 'on' : ''}" data-a="draftFullscreen" role="switch" aria-checked="${d.fullscreen}" aria-label="Tam ekran"></button></div>
        <div class="form-row"><label>Açılınca bu sunucuya gir</label><input class="field" id="d-join" value="${esc(d.joinServer)}" placeholder="oyna.ornek.com" spellcheck="false" autocomplete="off" /></div>
        <div class="form-row"><label>Ortam değişkenleri</label><textarea class="field" id="d-env" rows="2" placeholder="AD=değer, her satıra bir tane" spellcheck="false">${esc(d.envVars)}</textarea></div>
        <div class="form-row"><label>Başlatma öncesi komut</label><input class="field" id="d-pre" value="${esc(d.preLaunch)}" placeholder="Hata verirse oyun açılmaz" spellcheck="false" /></div>
        <div class="form-row"><label>Kapanış sonrası komut</label><input class="field" id="d-post" value="${esc(d.postExit)}" placeholder="Oyun kapanınca çalışır" spellcheck="false" /></div>
        <div class="form-row"><label>Sarmalayıcı program</label><input class="field" id="d-wrap" value="${esc(d.wrapper)}" placeholder="Java bu programın içinden başlar" spellcheck="false" /></div>
      </details>
      <div class="sheet-foot">
        ${d.id ? `<button type="button" class="icon-btn" data-a="deleteProfile" data-id="${d.id}" data-arm aria-label="Profili ve dünyalarını sil" title="Profili ve dünyalarını sil">${icon('trash-2', 16)}</button>` : ''}
        <div class="grow"></div>
        <button type="button" class="btn" data-a="closeSheet">Vazgeç</button>
        <button class="btn primary" id="d-save">Kaydet</button>
      </div>
    </form>
  </div>`;
}

function syncDraft() {
  const d = S.draft;
  if (!d) return;
  d.name = $('d-name').value;
  d.version = $('d-version').value;
  d.memoryMb = Number($('d-mem').value);
  d.adv = document.querySelector('details.adv')?.open ?? false;
  const loaderSelect = $('d-loader-version');
  if (loaderSelect) d.loaderVersion = loaderSelect.value || null;
  d.javaPath = $('d-java').value.trim();
  d.jvmArgs = $('d-jvm').value;
  d.width = Number($('d-width').value) || 0;
  d.height = Number($('d-height').value) || 0;
  d.group = $('d-group').value.trim();
  d.joinServer = $('d-join').value.trim();
  d.envVars = $('d-env').value;
  d.preLaunch = $('d-pre').value;
  d.postExit = $('d-post').value;
  d.wrapper = $('d-wrap').value;
}

async function loadLoaderVersions() {
  const d = S.draft;
  if (!d || d.loader === 'vanilla' || !d.version) return;
  const key = `${d.loader}:${d.version}`;
  if (S.loaderVersions[key]) return;
  S.loaderVersions[key] = await invoke('loader_versions', { loader: d.loader, game: d.version }).catch(() => []);
  if (S.draft && `${S.draft.loader}:${S.draft.version}` === key) {
    syncDraft();
    renderSheet();
  }
}

export function openSheet(profile) {
  const latest = S.versions.find((v) => v.kind === 'release')?.id ?? '';
  S.draft = profile
    ? { ...profile }
    : { id: '', name: '', version: latest, loader: 'vanilla', loaderVersion: null, memoryMb: 0, icon: 'box', lastPlayed: 0, playSeconds: 0, javaPath: '', jvmArgs: '', width: 0, height: 0, fullscreen: false, pack: null, pinned: false, group: '', notes: '', preLaunch: '', postExit: '', wrapper: '', envVars: '', joinServer: '' };
  renderSheet();
  $('d-name')?.focus();
  loadLoaderVersions();
}

export const sheetOpen = () => Boolean(S.draft);
export function closeSheet() {
  S.draft = null;
  renderSheet();
}

Object.assign(actions, {
  newProfile: () => openSheet(null),
  editProfile: ({ id }) => openSheet(profileById(id)),
  scrim: (_, el, e) => { if (e.target === el) closeSheet(); },
  closeSheet,
  draftLoader: ({ v }) => {
    syncDraft();
    S.draft.loader = v;
    S.draft.loaderVersion = null;
    renderSheet();
    loadLoaderVersions();
  },
  draftIcon: ({ v }) => { syncDraft(); S.draft.icon = v; renderSheet(); },
  draftIconImage: async () => {
    syncDraft();
    const picked = await call('profile_icon_pick', { path: null });
    if (!picked) return;
    S.draft.icon = picked;
    renderSheet();
  },
  draftFullscreen: (_, el) => {
    S.draft.fullscreen = !S.draft.fullscreen;
    el.classList.toggle('on', S.draft.fullscreen);
  },
  deleteProfile: async ({ id }) => {
    await call('delete_profile', { id });
    closeSheet();
    await reload();
    go('profiles');
  },
});

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'profile') return;
  e.preventDefault();
  syncDraft();
  const d = S.draft;
  if (!d.name.trim()) d.name = d.version;
  const btn = $('d-save');
  btn.disabled = true;
  btn.textContent = 'Kaydediliyor';
  try {
    const saved = await call('save_profile', { profile: d });
    closeSheet();
    if (S.view === 'profile') S.page.id = saved.id;
    await reloadAndRender();
  } catch {
    btn.disabled = false;
    btn.textContent = 'Kaydet';
  }
});

document.addEventListener('input', (e) => {
  if (e.target.id !== 'd-mem') return;
  const v = Number(e.target.value);
  $('d-mem-val').textContent = v ? gb(v) : 'Varsayılan';
});

document.addEventListener('change', async (e) => {
  if (e.target.id !== 'p-notes') return;
  const p = pageProfile();
  await call('profile_notes', { id: p.id, notes: e.target.value });
  p.notes = e.target.value;
});

document.addEventListener('change', (e) => {
  if (e.target.id !== 'd-version' || !S.draft) return;
  syncDraft();
  S.draft.loaderVersion = null;
  renderSheet();
  loadLoaderVersions();
});
