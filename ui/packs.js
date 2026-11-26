// Modpacks: browsing, installing, importing, and moving in from other launchers.
import {
  S, $, esc, icon, spinner, toast, call, actions, views, afterViews, LOADERS, reload, renderStatus,
  renderPlaySlots, go,
} from './core.js';
import { browseControls, loadBrowse } from './content.js';

const PACK_CATEGORIES = [
  ['', 'Tüm kategoriler'], ['optimization', 'Performans'], ['adventure', 'Macera'], ['magic', 'Büyü'],
  ['technology', 'Teknoloji'], ['quests', 'Görevler'], ['multiplayer', 'Çok oyunculu'],
  ['lightweight', 'Hafif'], ['kitchen-sink', 'Dev paketler'],
];

export const packInstalled = (source, id) => S.data.profiles.some((p) => p.pack?.source === source && p.pack?.project === id);

views.packs = () => {
  const games = S.versions.filter((v) => v.kind === 'release').map((v) => v.id);
  const extra = `
    <select class="field slim" id="pack-game" aria-label="Oyun sürümü">
      <option value="">Tüm sürümler</option>
      ${games.map((g) => `<option value="${esc(g)}" ${S.packGame === g ? 'selected' : ''}>${esc(g)}</option>`).join('')}
    </select>
    <select class="field slim" id="pack-loader" aria-label="Mod yükleyici">
      <option value="">Tüm yükleyiciler</option>
      ${Object.entries(LOADERS).filter(([k]) => k !== 'vanilla').map(([k, v]) => `<option value="${k}" ${S.packLoader === k ? 'selected' : ''}>${v}</option>`).join('')}
    </select>`;
  return `<div class="page wide">
    <div class="head">
      <h1>Modpack</h1>
      <button class="btn" data-a="packFile">${icon('file-up', 15)} Dosyadan</button>
      <button class="btn" data-a="openImport">${icon('history', 15)} Başka launcher'dan</button>
    </div>
    ${browseControls(extra, PACK_CATEGORIES)}
  </div>`;
};

afterViews.packs = () => loadBrowse();

async function afterPackStarted(profileId) {
  await reload();
  S.run[profileId] = { state: 'preparing', stage: 'Modpack hazırlanıyor', done: 0, total: 0, speed: 0 };
  go('home');
  renderPlaySlots();
  renderStatus();
}

export async function installPack(target, version = null) {
  const id = await call('pack_install', { source: target.source, id: target.id, version, updateProfile: null, title: target.title ?? null });
  await afterPackStarted(id);
}

export async function importPackFile(path) {
  const id = await call('pack_import', { path });
  await afterPackStarted(id);
}

actions.packFile = async () => {
  const id = await call('pack_pick');
  if (id) await afterPackStarted(id);
};

// ---- Moving in from other launchers ----------------------------------------

function renderImport() {
  const root = $('overlay');
  if (S.importList === null) {
    root.innerHTML = '';
    return;
  }
  const list = S.importList;
  let body = spinner();
  if (list !== 'loading') {
    body = list.length
      ? `<div class="list">${list.map((f, i) => `<div class="row">
          <div class="tile">${icon('history', 18)}</div>
          <div class="body"><div class="title">${esc(f.name)}</div><div class="sub">${esc(f.launcher)}${f.game ? ` · ${esc(f.game)}` : ''} · ${LOADERS[f.loader]}</div></div>
          <button class="btn" data-a="importRun" data-i="${i}">Taşı</button>
        </div>`).join('')}</div>`
      : `<div class="empty" style="padding:30px 0">${icon('search', 28)}Başka launcher bulunamadı.<br />Resmi Launcher, Prism, PolyMC ve CurseForge'a baktım.</div>`;
  }
  root.innerHTML = `<div class="scrim" data-a="importScrim"><div class="sheet" style="width:480px">
    <h2>Başka launcher'dan taşı</h2>
    <p class="sheet-hint">Dünyaların, modların ve ayarların kopyalanır. Eski launcher'a dokunulmaz.</p>
    ${body}
    <div class="sheet-foot"><div class="grow"></div><button class="btn" data-a="importClose">Kapat</button></div>
  </div></div>`;
}

actions.openImport = async () => {
  S.importList = 'loading';
  renderImport();
  S.importList = await call('import_scan').catch(() => []);
  renderImport();
};
actions.importClose = () => { S.importList = null; renderImport(); };
actions.importScrim = (_, el, e) => { if (e.target === el) actions.importClose(); };
actions.importRun = async ({ i }) => {
  const found = S.importList[Number(i)];
  actions.importClose();
  toast(`${found.name} taşınıyor`);
  const id = await call('import_run', { found });
  await afterPackStarted(id);
};
