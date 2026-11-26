// Mods, resource packs and shaders: installed lists, the catalog browser and detail pages.
import {
  S, $, esc, icon, brand, spinner, skeleton, compact, dateTr, sizeText, toast, call, invoke, actions, views, afterViews,
  selectedProfile, KINDS, BRANDS, tile, ask, openMenu, showLightbox, closeLightbox, render, animateIn, profileGlyph, LOADERS,
} from './core.js';
import { installPack, packInstalled } from './packs.js';

const CATEGORIES = [
  ['', 'Tüm kategoriler'], ['optimization', 'Performans'], ['adventure', 'Macera'], ['magic', 'Büyü'],
  ['technology', 'Teknoloji'], ['storage', 'Depolama'], ['worldgen', 'Dünya'], ['decoration', 'Dekor'],
  ['equipment', 'Ekipman'], ['food', 'Yemek'], ['utility', 'Araçlar'], ['mobs', 'Yaratıklar'], ['library', 'Kütüphane'],
];
const SOURCES = [['all', 'Tümü'], ['modrinth', 'Modrinth'], ['curseforge', 'CurseForge']];
const SORTS = [['popular', 'Popüler'], ['updated', 'Son güncellenen'], ['new', 'En yeni']];

export const currentKind = () => (S.view === 'packs' ? 'modpack' : S.kind);
const hitKey = (h) => `${h.source}:${h.id}`;
const hitByKey = (key) => S.hits.find((h) => hitKey(h) === key);
const originLabel = (o) => BRANDS[o]?.label ?? 'Elle eklenmiş';

function modsBlocked(p) {
  return !p || (S.kind === 'mod' && p.loader === 'vanilla');
}

export function browseControls(extra = '', categories = CATEGORIES) {
  const kind = currentKind();
  const placeholder = kind === 'modpack' ? 'Modpack ara' : `${KINDS[kind]} ara`;
  const showCategory = kind === 'mod' || kind === 'modpack';
  return `<div class="search-row"><div class="search">${icon('search', 16)}<input class="field" id="mod-q" placeholder="${placeholder}" value="${esc(S.query)}" spellcheck="false" autocomplete="off" /></div>
      <div class="seg">${SOURCES.map(([k, v]) => `<button class="${S.source === k ? 'on' : ''}" data-a="modSource" data-source="${k}">${k === 'all' ? '' : brand(k, 13)}${v}</button>`).join('')}</div>
    </div>
    <div class="toolbar">
      <div class="toolbar-group">
        ${extra}
        ${showCategory ? `<select class="field slim" id="mod-category" aria-label="Kategori">${categories.map(([k, v]) => `<option value="${k}" ${S.category === k ? 'selected' : ''}>${v}</option>`).join('')}</select>` : ''}
        <select class="field slim" id="mod-sort" aria-label="Sıralama">${SORTS.map(([k, v]) => `<option value="${k}" ${S.sort === k ? 'selected' : ''}>${v}</option>`).join('')}</select>
      </div>
    </div>
    <div id="notice"></div>
    <div class="list hits ${kind === 'modpack' ? 'hit-grid' : ''}" id="mod-list"></div>
    <div class="more" id="more"></div>`;
}

views.mods = () => {
  const p = selectedProfile();
  if (!p) return `<div class="page"><div class="head"><h1>Modlar</h1></div><div class="empty">${icon('puzzle', 28)}Modlar için önce bir profil oluştur.<button class="btn primary" data-a="newProfile">${icon('plus', 15)} Profil oluştur</button></div></div>`;

  const installed = S.modTab === 'installed';
  const kindIcons = { mod: 'puzzle', resourcepack: 'paintbrush', shader: 'sparkles' };
  const header = `<div class="head">
    <div class="grow"><h1>Modlar</h1><p class="head-sub">Profilin modları, kaynak paketleri ve shader'ları</p></div>
    <button class="prof-switch" data-a="profileMenu" title="Profil değiştir">
      <span class="ps-tile">${profileGlyph(p, 18)}</span>
      <span class="ps-text"><b>${esc(p.name)}</b><small>${esc(p.version || '')} · ${LOADERS[p.loader]}</small></span>
      ${icon('chevrons-up-down', 14)}
    </button>
  </div>
  <div class="toolbar mods-tabs">
    <div class="seg big">
      <button class="${installed ? 'on' : ''}" data-a="modTab" data-tab="installed">${icon('hard-drive', 14)} Yüklü</button>
      <button class="${installed ? '' : 'on'}" data-a="modTab" data-tab="browse">${icon('compass', 14)} Keşfet</button>
    </div>
    <div class="seg big push">${Object.entries(KINDS).map(([k, v]) => `<button class="${S.kind === k ? 'on' : ''}" data-a="modKind" data-kind="${k}">${icon(kindIcons[k], 14)} ${v}</button>`).join('')}</div>
  </div>`;

  if (S.kind === 'mod' && p.loader === 'vanilla') {
    return `<div class="page">${header}<div class="empty">${icon('puzzle', 28)}Bu profil Vanilla, mod çalıştırmaz.<br />Mod desteği seçersen modlar burada açılır.<button class="btn primary" data-a="editProfile" data-id="${p.id}">${icon('pencil', 15)} Profili düzenle</button></div></div>`;
  }
  if (installed) {
    return `<div class="page wide">${header}
      <div class="toolbar" id="inst-tools"></div>
      <div class="toolbar" id="inst-tools2"></div>
      <div class="list" id="mod-list"></div>
    </div>`;
  }
  return `<div class="page wide">${header}${browseControls()}</div>`;
};

afterViews.mods = () => {
  const p = selectedProfile();
  if (modsBlocked(p)) return;
  if (S.modTab === 'installed') loadInstalled(p);
  else loadBrowse();
};

// ---- Installed -------------------------------------------------------------

// Each load takes a ticket, so a slow response can't overwrite a newer tab or query.
let listSeq = 0;
// Set by anything that redraws the list in place, such as flipping one mod's switch.
let quietList = false;

async function loadInstalled(p) {
  const seq = ++listSeq;
  const kind = S.kind;
  const animate = !quietList;
  quietList = false;
  const [mods, canUndo, active] = await Promise.all([
    call('mods_list', { profileId: p.id, kind }),
    invoke('mods_can_undo', { profileId: p.id, kind }),
    kind === 'mod' ? null : invoke('packs_active', { profileId: p.id }).catch(() => null),
  ]);
  if (seq !== listSeq || !$('mod-list')) return;
  S.installed = mods;
  S.canUndo = canUndo;
  S.packsActive = active;
  renderInstalled();
  if (animate) animateIn($('mod-list'));

  // Dropped-in files get linked to their Modrinth pages once per session.
  const key = `${p.id}:${kind}`;
  if (!S.identified.has(key) && mods.some((m) => !m.source)) {
    S.identified.add(key);
    const found = await invoke('mods_identify', { profileId: p.id, kind }).catch(() => 0);
    if (found && seq === listSeq && $('mod-list')) {
      quietList = true;
      loadInstalled(p);
    }
  }
}

function updateFor(file) {
  const plain = file.replace(/\.disabled$/, '');
  return S.updates.find((u) => u.file === plain);
}

const kindIcon = () => (S.kind === 'mod' ? 'puzzle' : S.kind === 'shader' ? 'sparkles' : 'paintbrush');

// ---- Packs the game starts with --------------------------------------------

/** Resource packs and the shader pack are picked here instead of in the game's menus. */
function activeButton(m) {
  const a = S.packsActive;
  if (!a || S.kind === 'mod' || !m.enabled) return '';
  if (S.kind === 'shader' && !a.shader.loader) return '';
  const on = S.kind === 'shader' ? a.shader.active === m.file : a.resource.includes(m.file);
  const label = S.kind === 'shader' ? (on ? 'Kullanılıyor' : 'Kullan') : (on ? 'Oyunda açık' : 'Oyunda aç');
  return `<button class="chip-btn ${on ? 'on' : ''}" data-a="packActive" data-file="${esc(m.file)}" title="${on ? 'Oyunda kapat' : 'Oyun açılınca kullanılsın'}">${icon(on ? 'check' : 'plus', 13)}${label}</button>`;
}

const SHADER_LOADERS = {
  fabric: ['YL57xq9U', "Iris'i kur", 'Iris'],
  quilt: ['YL57xq9U', "Iris'i kur", 'Iris'],
  neoforge: ['YL57xq9U', "Iris'i kur", 'Iris'],
  forge: ['GchcoXML', "Oculus'u kur", 'Oculus'],
};

function activeBanner() {
  const a = S.packsActive;
  if (!a || S.kind !== 'shader' || a.shader.loader || !S.installed.length) return '';
  const pick = SHADER_LOADERS[selectedProfile().loader];
  return `<div class="notice">${icon('sparkles', 16)}<span>${pick ? `Shader'ların oyunda çalışması için ${pick[2]} gerekiyor.` : 'Shader kullanmak için Fabric, Quilt, Forge ya da NeoForge profili gerekir.'}</span>
    ${pick ? `<button class="btn primary push" data-a="shaderLoaderInstall" data-id="${pick[0]}">${icon('download', 15)} ${pick[1]}</button>` : ''}</div>`;
}

// ---- Exporting the list ----------------------------------------------------

function contentLink(m) {
  if (m.source === 'modrinth' && m.project) return `https://modrinth.com/${S.kind}/${encodeURIComponent(m.slug || m.project)}`;
  if (m.source === 'curseforge' && m.slug) {
    const type = { mod: 'mc-mods', resourcepack: 'texture-packs', shader: 'shaders' }[S.kind];
    return `https://www.curseforge.com/minecraft/${type}/${encodeURIComponent(m.slug)}`;
  }
  return '';
}

async function exportList(format) {
  const p = selectedProfile();
  const items = S.installed.filter((m) => m.enabled);
  const kindName = KINDS[S.kind].toLocaleLowerCase('tr');
  const summary = `${LOADERS[p.loader]} · Minecraft ${p.version} · ${items.length} ${kindName}`;
  const md = (v) => String(v).replace(/([\\`*_[\]|<>#])/g, '\\$1');
  const cell = (v) => `"${String(v ?? '').replace(/"/g, '""')}"`;
  let content;
  if (format === 'md') {
    content = [`# ${md(p.name)}`, '', md(summary), '', ...items.map((m) => {
      const link = contentLink(m);
      return `- ${link ? `[${md(m.name)}](${link})` : md(m.name)}${m.version ? ` ${md(m.version)}` : ''}`;
    })].join('\n');
  } else if (format === 'html') {
    content = `<!doctype html><meta charset="utf-8"><title>${esc(p.name)}</title><h1>${esc(p.name)}</h1><p>${esc(summary)}</p><ul>${items.map((m) => {
      const link = contentLink(m);
      return `<li>${link ? `<a href="${esc(link)}">${esc(m.name)}</a>` : esc(m.name)}${m.version ? ` <small>${esc(m.version)}</small>` : ''}</li>`;
    }).join('')}</ul>`;
  } else if (format === 'csv') {
    // Semicolons and a byte-order mark: what Excel expects on a Turkish system.
    content = `\uFEFF${['Ad;Sürüm;Dosya;Kaynak;Bağlantı', ...items.map((m) => [m.name, m.version, m.file, m.source || 'elle', contentLink(m)].map(cell).join(';'))].join('\r\n')}`;
  } else {
    content = items.map((m) => (m.version ? `${m.name} ${m.version}` : m.name)).join('\r\n');
  }
  const saved = await call('save_text', { title: 'Listeyi kaydet', fileName: `${p.name} ${kindName}.${format}`, extension: format, content, path: null });
  if (saved) toast(`${items.length} satır kaydedildi`);
}

function renderInstalled() {
  const tools = $('inst-tools');
  const list = $('mod-list');
  if (!tools || !list) return;

  const ready = S.updates.length;
  const canCheck = S.installed.some((m) => m.source);
  const filterBox = S.installed.length > 6
    ? `<div class="search grow" style="margin:0">${icon('search', 16)}<input class="field" id="mod-filter" placeholder="Yüklülerde ara" value="${esc(S.filter)}" spellcheck="false" autocomplete="off" /></div>`
    : '';
  // A short list has no search box, so its buttons join the row below instead of sitting alone.
  const buttons = `
    ${ready ? `<button class="btn primary" data-a="updateAll">${icon('circle-arrow-up', 15)} ${ready} güncelleme</button>` : ''}
    ${S.canUndo ? `<button class="btn" data-a="undoUpdate" title="Son güncellemeyi geri al">${icon('undo-2', 15)} Geri al</button>` : ''}
    ${S.kind === 'mod' ? `<button class="btn" data-a="boost" ${S.boosting ? 'disabled' : ''} title="Sodium, Lithium gibi kanıtlanmış performans modlarını kurar">${icon(S.boosting ? 'loader-circle' : 'rocket', 15, S.boosting ? 'spin' : '')} Hızlandır</button>` : ''}
    ${canCheck ? `<button class="btn" data-a="checkUpdates" ${S.checking ? 'disabled' : ''}>${icon('refresh-cw', 15, S.checking ? 'spin' : '')} Denetle</button>` : ''}
    <button class="btn" data-a="modAdd" aria-label="Dosya ekle" title="Dosya ekle">${icon('file-plus-2', 15)}</button>`;
  tools.innerHTML = filterBox ? `${filterBox}${buttons}` : (S.installed.length ? '' : `<div class="grow"></div>${buttons}`);

  const active = S.installed.filter((m) => m.enabled).length;
  const totalSize = S.installed.reduce((sum, m) => sum + m.size, 0);
  $('inst-tools2').innerHTML = S.installed.length ? `<div class="stat-pills">
      <span class="stat-pill">${icon(kindIcon(), 13)} ${S.installed.length} ${S.kind === 'mod' ? 'mod' : 'dosya'}</span>
      <span class="stat-pill on"><i></i>${active} açık</span>
      ${S.installed.length - active ? `<span class="stat-pill">${S.installed.length - active} kapalı</span>` : ''}
      <span class="stat-pill">${icon('hard-drive', 13)} ${sizeText(totalSize)}</span>
    </div>
    <div class="push toolbar-group">
      <select class="field slim" id="mod-state" aria-label="Filtre">${[['all', 'Hepsi'], ['on', 'Açık olanlar'], ['off', 'Kapalı olanlar']].map(([k, v]) => `<option value="${k}" ${S.modState === k ? 'selected' : ''}>${v}</option>`).join('')}</select>
      <select class="field slim" id="mod-order" aria-label="Sıralama">${[['name', 'Ada göre'], ['size', 'Boyuta göre']].map(([k, v]) => `<option value="${k}" ${S.modSort === k ? 'selected' : ''}>${v}</option>`).join('')}</select>
      <button class="btn" data-a="modMore2" aria-label="Diğer" title="Diğer">${icon('ellipsis', 15)}</button>
      ${filterBox ? '' : buttons}
    </div>` : '';

  if (!S.installed.length) {
    const ext = S.kind === 'mod' ? '.jar' : '.zip';
    list.innerHTML = `<div class="empty">${icon('package-open', 28)}Burası boş.<br />Keşfet'ten kur ya da ${ext} dosyalarını buraya sürükle.
      <div class="empty-acts"><button class="btn primary" data-a="modTab" data-tab="browse">${icon('compass', 15)} Keşfet'e git</button><button class="btn" data-a="modAdd">${icon('file-plus-2', 15)} Dosya ekle</button></div></div>`;
    return;
  }
  const q = S.filter.trim().toLocaleLowerCase('tr');
  let shown = q ? S.installed.filter((m) => m.name.toLocaleLowerCase('tr').includes(q)) : S.installed;
  if (S.modState !== 'all') shown = shown.filter((m) => m.enabled === (S.modState === 'on'));
  if (S.modSort === 'size') shown = [...shown].sort((a, b) => b.size - a.size);
  list.innerHTML = activeBanner() + shown.map((m) => {
    const update = updateFor(m.file);
    return `<div class="row ${m.enabled ? '' : 'off'} ${m.source ? 'click' : ''}" ${m.source ? `data-a="openInstalled" data-file="${esc(m.file)}"` : ''}>
      ${tile({ image: m.icon, fallback: kindIcon(), sources: m.source ? [m.source] : [], local: !m.source })}
      <div class="body"><div class="title">${esc(m.name)}${update ? ' <span class="upd-badge">Güncelleme var</span>' : ''}</div><div class="sub">${esc(update ? `Yeni sürüm: ${update.versionName}` : (m.version || m.file))} · ${sizeText(m.size)}${m.source ? ` · ${BRANDS[m.source].label}` : ' · Elle eklendi'}</div></div>
      ${activeButton(m)}
      ${update ? `<button class="icon-btn" data-a="updateNotes" data-file="${esc(m.file)}" aria-label="Neler yeni" title="Neler yeni">${icon('file-text', 16)}</button>` : ''}
      ${update ? `<button class="icon-btn accent" data-a="updateOne" data-file="${esc(m.file)}" aria-label="Güncelle" title="Güncelle">${icon('circle-arrow-up', 17)}</button>` : ''}
      <div class="acts"><button class="icon-btn" data-a="modRemove" data-file="${esc(m.file)}" data-arm aria-label="Sil">${icon('trash-2', 16)}</button></div>
      <button class="switch ${m.enabled ? 'on' : ''}" data-a="modToggle" data-file="${esc(m.file)}" role="switch" aria-checked="${m.enabled}" aria-label="${esc(m.name)}"></button>
    </div>`;
  }).join('') || `<div class="empty">${icon('search', 28)}Eşleşen yok.</div>`;
}

const refreshMods = () => {
  if (S.view !== 'mods') return;
  quietList = true;
  afterViews.mods();
};

// ---- Browse ----------------------------------------------------------------

function searchArgs() {
  const kind = currentKind();
  const pack = kind === 'modpack';
  return {
    profileId: pack ? null : selectedProfile().id,
    kind,
    source: S.source,
    query: S.query,
    sort: S.sort,
    category: kind === 'mod' || pack ? S.category : '',
    offset: S.offset,
    game: pack ? (S.packGame || null) : null,
    loader: pack ? (S.packLoader || null) : null,
  };
}

export async function loadBrowse(append = false) {
  const seq = ++listSeq;
  if (!append) {
    S.offset = 0;
    $('mod-list').innerHTML = skeleton(7);
    $('more').innerHTML = '';
    $('notice').innerHTML = '';
  }
  let res;
  try {
    res = await invoke('catalog_search', { args: searchArgs() });
  } catch (e) {
    if (seq === listSeq && $('mod-list')) $('mod-list').innerHTML = `<div class="empty">${icon('search', 28)}${esc(e)}</div>`;
    return;
  }
  if (seq !== listSeq || !$('mod-list')) return;
  S.hits = append ? S.hits.concat(res.hits) : res.hits;
  S.hasMore = res.hasMore;
  S.needsKey = res.needsKey;
  res.notices.forEach((n) => toast(n, true));
  renderHits();
  if (!append) animateIn($('mod-list'));
}

function browsing() {
  return S.view === 'packs' || (S.view === 'mods' && S.modTab === 'browse');
}

function renderHits() {
  const list = $('mod-list');
  if (!list || !browsing()) return;

  if (S.needsKey && S.source === 'curseforge') {
    $('notice').innerHTML = '';
    $('more').innerHTML = '';
    list.innerHTML = `<div class="empty">${brand('curseforge', 30)}
      <div style="margin-top:8px">CurseForge mod aramak için ücretsiz bir API anahtarı istiyor.<br />Bir kere girmen yeter.</div>
      <form data-form="cfkey">
        <input class="field" name="key" type="password" placeholder="API anahtarını yapıştır" autocomplete="off" spellcheck="false" />
        <button class="btn primary">Kaydet</button>
      </form>
      <button class="btn" data-a="openCfConsole">${icon('external-link', 15)} Anahtar al</button>
    </div>`;
    return;
  }

  $('notice').innerHTML = S.needsKey
    ? `<div class="notice">${brand('curseforge', 15)}<span class="grow">CurseForge sonuçlarını da görmek için API anahtarı ekle.</span><button class="btn" data-a="modSource" data-source="curseforge">Ekle</button></div>`
    : '';

  list.innerHTML = S.hits.length
    ? S.hits.map(hitRow).join('')
    : `<div class="empty">${icon('search', 28)}Sonuç yok.</div>`;
  $('more').innerHTML = S.hasMore ? `<button class="btn" data-a="modMore">Daha fazla</button>` : '';
}

function installControl(h) {
  const key = hitKey(h);
  if (S.installing.has(key)) return `<span class="btn small hit-btn busy">${icon('loader-circle', 14, 'spin')} Kuruluyor</span>`;
  if (h.installed && currentKind() !== 'modpack') return `<span class="hit-done">${icon('check', 14)} Kurulu</span>`;
  return `<button class="btn small hit-btn ${h.duplicateOf ? 'alert' : ''}" data-a="hitInstall" data-key="${esc(key)}" aria-label="Kur">${icon('download', 14)} Kur</button>`;
}

function hitRow(h) {
  const sources = [h.source, ...(h.alt ? [h.alt.source] : [])];
  const pack = currentKind() === 'modpack';
  const dup = h.duplicateOf ? `<div class="warn-line">${icon('triangle-alert', 12)}${h.duplicateOf === 'local' ? 'Elle eklenmiş olarak kurulu' : `${originLabel(h.duplicateOf)} üzerinden kurulu`}</div>` : '';
  const meta = `<div class="hit-meta"><span>${icon('download', 12)} ${compact(h.downloads)}</span>${sources.map((s) => `<span>${brand(s, 12)} ${BRANDS[s].label}</span>`).join('')}</div>`;
  const by = h.author ? `<span class="hit-by">${esc(h.author)}</span>` : '';
  if (pack) {
    return `<div class="hit-card click" data-a="openHit" data-key="${esc(hitKey(h))}">
      <div class="hc-top">${tile({ image: h.icon, fallback: 'package', sources })}<div class="hc-name"><b>${esc(h.title)}</b>${by}</div></div>
      <p class="hit-desc">${esc(h.description)}</p>
      <div class="hc-bottom">${meta}${installControl(h)}</div>
    </div>`;
  }
  return `<div class="row click hit" data-a="openHit" data-key="${esc(hitKey(h))}">
    ${tile({ image: h.icon, fallback: 'puzzle', sources })}
    <div class="body"><div class="title">${esc(h.title)} ${by}</div>${dup || `<div class="sub hit-desc">${esc(h.description)}</div>`}${meta}</div>
    ${installControl(h)}
  </div>`;
}

// ---- Installing ------------------------------------------------------------

function askDuplicate(target, dup) {
  const from = dup.source
    ? `<span class="dup-from">${brand(dup.source, 14)} ${BRANDS[dup.source].label}</span> üzerinden`
    : 'elle eklenmiş olarak';
  return ask({
    title: 'Bu mod zaten kurulu',
    body: `<b>${esc(dup.title)}</b> bu profilde ${from} var. Aynı modun iki kopyası oyunun açılmasını engeller.`,
    buttons: [
      { label: 'Yine de kur', value: 'anyway', left: true },
      { label: 'Vazgeç', value: 'cancel' },
      { label: `${BRANDS[target.source].label} ile değiştir`, value: 'replace', primary: true },
    ],
  });
}

function isInstalled(source, id) {
  return S.installed.some((m) => m.source === source && m.project === id);
}

function relabelHits() {
  S.hits.forEach((h) => {
    h.installed = isInstalled(h.source, h.id) || (h.alt && isInstalled(h.alt.source, h.alt.id));
    if (h.installed) h.duplicateOf = null;
  });
}

function refreshInstallViews() {
  if (S.view === 'mods' && S.modTab !== 'browse') renderInstalled();
  else renderHits();
  renderDetail();
}

/** Shaders do nothing without a loader mod; offer the right one when it's missing. */
async function offerShaderLoader(p) {
  if (p.loader === 'vanilla') {
    toast('Shader için profilin Fabric ya da NeoForge olmalı', true);
    return;
  }
  const mods = await invoke('mods_list', { profileId: p.id, kind: 'mod' });
  if (mods.some((m) => ['iris', 'oculus'].includes(m.modId))) return;
  const slug = p.loader === 'forge' ? 'oculus' : 'iris';
  const name = slug === 'iris' ? 'Iris' : 'Oculus';
  const answer = await ask({
    iconName: 'sparkles',
    tone: 'info',
    title: `Shader için ${name} gerekli`,
    body: `Shader'lar ${esc(name)} modu olmadan çalışmaz. Şimdi kurulsun mu?`,
    buttons: [{ label: 'Sonra', value: 'no' }, { label: `${name} kur`, value: 'yes', primary: true }],
  });
  if (answer !== 'yes') return;
  await call('catalog_install', { profileId: p.id, kind: 'mod', source: 'modrinth', id: slug, version: null, replace: null });
  toast(`${name} kuruldu`);
}

export async function tryInstall(target, version = null) {
  if (currentKind() === 'modpack') {
    closeDetail();
    await installPack(target, version);
    return;
  }
  const p = selectedProfile();
  const kind = S.kind;
  const key = `${target.source}:${target.id}`;
  if (S.installing.has(key)) return;

  const dup = await call('catalog_check', { profileId: p.id, kind, source: target.source, id: target.id, slug: target.slug ?? '', title: target.title ?? '' });
  let replace = null;
  if (dup) {
    const choice = await askDuplicate(target, dup);
    if (choice === 'cancel') return;
    if (choice === 'replace') replace = dup.file;
  }

  S.installing.add(key);
  refreshInstallViews();
  try {
    const res = await call('catalog_install', { profileId: p.id, kind, source: target.source, id: target.id, version, replace });
    toast(res.files.length > 1 ? `${res.files.length} dosya kuruldu, gerekli modlarla birlikte` : 'Kuruldu');
    res.warnings.forEach((w) => toast(w, true));
    S.installed = await invoke('mods_list', { profileId: p.id, kind });
    relabelHits();
    if (kind === 'shader') offerShaderLoader(p);
  } finally {
    S.installing.delete(key);
    refreshInstallViews();
  }
}

// ---- Mod details -----------------------------------------------------------

let detailSeq = 0;

export async function openDetail(ref) {
  S.detail = { ...ref, tab: 'about', data: null, versions: null, kind: currentKind() };
  renderDetail();
  const seq = ++detailSeq;
  const pack = S.detail.kind === 'modpack';
  const profileId = pack ? null : selectedProfile().id;
  try {
    const [data, installed] = await Promise.all([
      invoke('catalog_detail', { profileId, kind: S.detail.kind, source: ref.source, id: ref.id }),
      pack ? Promise.resolve([]) : invoke('mods_list', { profileId, kind: S.detail.kind }),
    ]);
    if (seq !== detailSeq || !S.detail) return;
    S.installed = installed;
    S.detail.data = data;
  } catch (e) {
    if (seq !== detailSeq || !S.detail) return;
    S.detail.error = String(e);
  }
  renderDetail();
}

export function closeDetail() {
  S.detail = null;
  closeLightbox();
  detailSeq++;
  renderDetail();
}

export const detailOpen = () => Boolean(S.detail);

async function loadVersions() {
  const d = S.detail;
  if (!d || d.versions) return;
  const seq = detailSeq;
  const profileId = d.kind === 'modpack' ? null : selectedProfile().id;
  try {
    const list = await invoke('catalog_versions', { profileId, kind: d.kind, source: d.source, id: d.id });
    if (seq === detailSeq && S.detail) S.detail.versions = list;
  } catch (e) {
    if (seq === detailSeq && S.detail) {
      S.detail.versions = [];
      toast(String(e), true);
    }
  }
  renderDetail();
}

function detailBody() {
  const d = S.detail;
  const m = d.data;
  if (d.tab === 'about') {
    const tags = m.categories.map((c) => `<span class="tag">${esc(c)}</span>`).join('');
    const links = m.links.map((l) => `<button class="tag" data-a="openLink" data-url="${esc(l.url)}">${icon('external-link', 12)}${esc(l.label)}</button>`).join('');
    // bodyHtml has been through the backend's allowlist sanitizer.
    return `${tags || links ? `<div class="tags">${links}${tags}</div>` : ''}<article class="prose">${m.bodyHtml || `<p>${esc(m.summary)}</p>`}</article>`;
  }
  if (d.tab === 'gallery') {
    return m.gallery.length
      ? `<div class="gallery">${m.gallery.map((g) => `<button data-a="galleryOpen" data-url="${esc(g.url)}" aria-label="${esc(g.title || 'Görsel')}"><img src="${esc(g.url)}" alt="${esc(g.title)}" loading="lazy" /></button>`).join('')}</div>`
      : `<div class="empty">${icon('images', 28)}Görsel eklenmemiş.</div>`;
  }
  if (!d.versions) return spinner();
  if (!d.versions.length) return `<div class="empty">${icon('history', 28)}Bu profile uygun sürüm yok.</div>`;
  const current = S.installed.find((x) => x.source === d.source && x.project === d.id);
  return `<div class="list">${d.versions.map((v) => {
    const isCurrent = current && current.file.replace(/\.disabled$/, '') === v.filename;
    return `<div class="row">
      <div class="body"><div class="title">${esc(v.name)}</div><div class="sub">${dateTr(v.date)} · ${sizeText(v.size)} · ${esc(v.gameVersions.slice(0, 4).join(', '))}</div></div>
      ${v.channel !== 'release' ? `<span class="tag beta">${esc(v.channel)}</span>` : ''}
      <button class="icon-btn ${d.notes === v.id ? 'on' : ''}" data-a="versionNotes" data-version="${esc(v.id)}" aria-label="Değişiklikler" title="Değişiklikler">${icon('file-text', 16)}</button>
      ${isCurrent ? `<span class="icon-btn check" title="Kurulu">${icon('check', 16)}</span>`
        : !v.url ? `<span class="tag" title="Yazar launcher'dan indirmeye izin vermiyor">Sitede</span>`
        : `<button class="icon-btn" data-a="versionInstall" data-version="${esc(v.id)}" aria-label="Bu sürümü kur" title="Bu sürümü kur">${icon('download', 16)}</button>`}
    </div>${d.notes === v.id ? `<div class="v-notes prose" id="v-notes">${d.notesHtml ?? spinner()}</div>` : ''}`;
  }).join('')}</div>`;
}

export function renderDetail() {
  const root = $('detail');
  const d = S.detail;
  if (!d) {
    root.innerHTML = '';
    return;
  }
  const body = root.querySelector('.d-body');
  const keepScroll = body && root.dataset.tab === d.tab ? body.scrollTop : 0;
  root.dataset.tab = d.tab;

  const closeBtn = `<button class="icon-btn" data-a="closeDetail" aria-label="Kapat">${icon('x', 17)}</button>`;
  let inner;
  if (d.error) {
    inner = `<div class="d-top">${closeBtn}</div><div class="empty">${icon('triangle-alert', 28)}${esc(d.error)}</div>`;
  } else if (!d.data) {
    inner = `<div class="d-top">${closeBtn}</div>${spinner(24)}`;
  } else {
    const m = d.data;
    const key = `${d.source}:${d.id}`;
    const pack = d.kind === 'modpack';
    const installed = pack ? false : isInstalled(d.source, d.id);
    const label = pack ? (packInstalled(d.source, d.id) ? 'Yeniden kur' : 'Yeni profil olarak kur') : 'Kur';
    const action = S.installing.has(key)
      ? `<button class="btn" disabled>${icon('loader-circle', 15, 'spin')} Kuruluyor</button>`
      : installed
        ? `<button class="btn" disabled>${icon('check', 15)} Kurulu</button>`
        : `<button class="btn primary" data-a="detailInstall">${icon('download', 15)} ${label}</button>`;
    const switcher = d.alt
      ? `<div class="seg">${[d.source, d.alt.source].sort().map((s) => `<button class="${s === d.source ? 'on' : ''}" data-a="detailSource" data-source="${s}">${brand(s, 13)}${BRANDS[s].label}</button>`).join('')}</div>`
      : '';
    inner = `<header class="d-head">
        ${m.icon ? `<img class="tile" src="${esc(m.icon)}" alt="" />` : `<div class="tile">${icon(pack ? 'package' : 'puzzle', 26)}</div>`}
        <div class="body">
          <h2>${esc(m.title)}</h2>
          <p>${esc(m.summary)}</p>
          <div class="d-meta">
            <span>${brand(d.source, 13)}${BRANDS[d.source].label}</span>
            ${m.author ? `<span>${icon('user-round', 13)}${esc(m.author)}</span>` : ''}
            <span>${icon('download', 13)}${compact(m.downloads)}</span>
            ${m.updated ? `<span>${icon('clock', 13)}${dateTr(m.updated)}</span>` : ''}
            ${m.license ? `<span>${esc(m.license)}</span>` : ''}
          </div>
        </div>
        ${closeBtn}
      </header>
      <div class="d-actions">
        ${action}
        ${switcher}
        ${m.url ? `<button class="btn push" data-a="openLink" data-url="${esc(m.url)}">${icon('external-link', 15)} Sitede aç</button>` : ''}
      </div>
      <nav class="d-tabs">
        <button class="${d.tab === 'about' ? 'on' : ''}" data-a="detailTab" data-tab="about">Açıklama</button>
        <button class="${d.tab === 'gallery' ? 'on' : ''}" data-a="detailTab" data-tab="gallery">Görseller${m.gallery.length ? ` (${m.gallery.length})` : ''}</button>
        <button class="${d.tab === 'versions' ? 'on' : ''}" data-a="detailTab" data-tab="versions">Sürümler</button>
      </nav>
      <div class="d-body">${detailBody()}</div>`;
  }
  root.innerHTML = `<div class="scrim" data-a="detailScrim"><section class="sheet wide" role="dialog" aria-label="Detay">${inner}</section></div>`;
  const fresh = root.querySelector('.d-body');
  if (fresh) fresh.scrollTop = keepScroll;
}

// ---- Actions ---------------------------------------------------------------

Object.assign(actions, {
  modTab: ({ tab }) => { S.modTab = tab; render(); },
  modKind: ({ kind }) => { S.kind = kind; S.updates = []; S.filter = ''; S.category = ''; render(); },
  modSource: ({ source }) => { S.source = source; render(); },
  modMore: () => { S.offset += 30; loadBrowse(true); },
  modAdd: async () => {
    const n = await call('mods_pick', { profileId: selectedProfile().id, kind: S.kind });
    if (n) {
      toast(`${n} dosya eklendi`);
      S.identified.delete(`${selectedProfile().id}:${S.kind}`);
      refreshMods();
    }
  },
  modSetAll: async ({ on }) => {
    await call('mods_set_all', { profileId: selectedProfile().id, kind: S.kind, enabled: Boolean(on) });
    refreshMods();
  },
  modMore2: (_, el) => openMenu(el, [
    { label: 'Hepsini aç', icon: 'check', on: () => actions.modSetAll({ on: '1' }) },
    { label: 'Hepsini kapat', icon: 'x', on: () => actions.modSetAll({}) },
    { label: 'Listeyi kopyala', icon: 'clipboard-list', on: () => actions.modCopyList() },
    { label: 'Listeyi dışa aktar', icon: 'file-down', on: () => actions.modExportMenu({}, el) },
    { label: 'Klasörü aç', icon: 'folder-open', on: () => actions.modFolder() },
  ]),
  modExportMenu: (_, el) => openMenu(el, [
    { label: 'Markdown (.md)', icon: 'file-text', on: () => exportList('md') },
    { label: 'Web sayfası (.html)', icon: 'external-link', on: () => exportList('html') },
    { label: 'Tablo (.csv)', icon: 'layout-grid', on: () => exportList('csv') },
    { label: 'Düz metin (.txt)', icon: 'type', on: () => exportList('txt') },
  ]),
  packActive: async ({ file }, el, e) => {
    e?.stopPropagation();
    const p = selectedProfile();
    const kind = S.kind;
    const on = kind === 'shader' ? S.packsActive?.shader?.active !== file : !S.packsActive?.resource?.includes(file);
    await call('pack_set_active', { profileId: p.id, kind, file, on });
    toast(kind === 'shader' ? (on ? 'Oyun bu shader ile açılacak' : 'Shader kapatıldı') : (on ? 'Paket oyunda açık' : 'Paket oyunda kapalı'));
    refreshMods();
  },
  shaderLoaderInstall: async ({ id }) => {
    const p = selectedProfile();
    toast('Kuruluyor');
    await call('catalog_install', { profileId: p.id, kind: 'mod', source: 'modrinth', id, version: null, replace: null });
    toast('Kuruldu');
    refreshMods();
  },
  updateNotes: async ({ file }, _el, e) => {
    e?.stopPropagation();
    const u = updateFor(file);
    if (!u) return;
    const html = await call('catalog_changelog', { source: u.source, project: u.project, version: u.versionId });
    S.lightbox = 'notes';
    // The changelog has been through the backend's allowlist sanitizer.
    $('lightbox').innerHTML = `<div class="scrim top" data-a="notesScrim"><section class="sheet wide notes-sheet" role="dialog" aria-label="Neler yeni">
      <div class="d-head"><div class="body"><h2>${esc(u.title || file)}</h2><p>Yeni sürüm: ${esc(u.versionName)}</p></div><button class="icon-btn" data-a="closeLightbox" aria-label="Kapat">${icon('x', 17)}</button></div>
      <div class="d-body"><article class="prose">${html || '<p>Yazar bu sürüm için not yazmamış.</p>'}</article></div>
    </section></div>`;
  },
  notesScrim: (_, el, e) => { if (e.target === el) closeLightbox(); },
  versionNotes: async ({ version }) => {
    const d = S.detail;
    if (!d) return;
    if (d.notes === version) {
      d.notes = null;
      renderDetail();
      return;
    }
    d.notes = version;
    d.notesHtml = null;
    renderDetail();
    try {
      const html = await call('catalog_changelog', { source: d.source, project: d.id, version });
      if (S.detail !== d || d.notes !== version) return;
      d.notesHtml = html || '<p>Yazar bu sürüm için not yazmamış.</p>';
    } catch {
      if (S.detail !== d) return;
      d.notesHtml = '<p>Notlar yüklenemedi.</p>';
    }
    renderDetail();
  },
  modCopyList: async () => {
    const lines = S.installed.filter((m) => m.enabled).map((m) => (m.version ? `${m.name} (${m.version})` : m.name));
    await navigator.clipboard.writeText(lines.join('\n'));
    toast(`${lines.length} satır kopyalandı`);
  },
  modFolder: () => call('open_content_folder', { profileId: selectedProfile().id, kind: S.kind }),
  modToggle: async ({ file }, el) => {
    // Flip it now so the switch can slide; the redraw afterwards would cut the motion off.
    el.classList.toggle('on');
    el.closest('.row')?.classList.toggle('off');
    await call('mods_toggle', { profileId: selectedProfile().id, kind: S.kind, file });
    setTimeout(refreshMods, 220);
  },
  modRemove: async ({ file }) => { await call('mods_remove', { profileId: selectedProfile().id, kind: S.kind, file }); refreshMods(); },

  boost: async () => {
    S.boosting = true;
    renderInstalled();
    try {
      const res = await call('mods_boost', { profileId: selectedProfile().id });
      toast(res.files.length ? `${res.files.length} dosya kuruldu, oyun hızlandı` : 'Performans modları zaten kurulu');
    } finally {
      S.boosting = false;
      refreshMods();
    }
  },
  undoUpdate: async () => {
    const n = await call('mods_undo', { profileId: selectedProfile().id, kind: S.kind });
    S.updates = [];
    toast(`${n} dosya eski haline döndü`);
    refreshMods();
  },

  hitInstall: ({ key }) => {
    const h = hitByKey(key);
    if (h) tryInstall(h);
  },
  openHit: ({ key }) => {
    const h = hitByKey(key);
    if (h) openDetail({ source: h.source, id: h.id, slug: h.slug, title: h.title, alt: h.alt });
  },
  openInstalled: ({ file }) => {
    const m = S.installed.find((x) => x.file === file);
    if (m?.source) openDetail({ source: m.source, id: m.project, slug: m.slug, title: m.name, alt: null });
  },

  checkUpdates: async () => {
    S.checking = true;
    renderInstalled();
    try {
      S.updates = await call('catalog_updates', { profileId: selectedProfile().id, kind: S.kind });
      if (!S.updates.length) toast('Hepsi güncel');
    } finally {
      S.checking = false;
      renderInstalled();
    }
  },
  updateOne: async ({ file }) => {
    const u = updateFor(file);
    if (!u) return;
    await call('catalog_install', { profileId: selectedProfile().id, kind: S.kind, source: u.source, id: u.project, version: u.versionId, replace: null });
    S.updates = S.updates.filter((x) => x !== u);
    toast(`${u.title} güncellendi`);
    refreshMods();
  },
  updateAll: async () => {
    const pending = [...S.updates];
    for (const u of pending) {
      await call('catalog_install', { profileId: selectedProfile().id, kind: S.kind, source: u.source, id: u.project, version: u.versionId, replace: null });
      S.updates = S.updates.filter((x) => x !== u);
    }
    toast('Hepsi güncellendi');
    refreshMods();
  },

  closeDetail,
  detailScrim: (_, el, e) => { if (e.target === el) closeDetail(); },
  detailTab: ({ tab }) => {
    S.detail.tab = tab;
    renderDetail();
    if (tab === 'versions') loadVersions();
  },
  detailSource: ({ source }) => {
    const d = S.detail;
    if (!d.alt || source === d.source) return;
    openDetail({ source, id: d.alt.id, slug: d.slug, title: d.title, alt: { source: d.source, id: d.id } });
  },
  detailInstall: () => {
    const { source, id, data } = S.detail;
    tryInstall({ source, id, slug: data.slug, title: data.title });
  },
  versionInstall: ({ version }) => {
    const { source, id, data } = S.detail;
    tryInstall({ source, id, slug: data.slug, title: data.title }, version).then(() => {
      if (S.detail) renderDetail();
    });
  },
  galleryOpen: ({ url }) => showLightbox(url),
});

let searchTimer;
document.addEventListener('input', (e) => {
  const t = e.target;
  if (t.id === 'mod-q') {
    S.query = t.value;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => loadBrowse(), 280);
  }
  if (t.id === 'mod-filter') {
    S.filter = t.value;
    const pos = t.selectionStart;
    renderInstalled();
    const again = $('mod-filter');
    again?.focus();
    again?.setSelectionRange(pos, pos);
  }
});

document.addEventListener('change', (e) => {
  const t = e.target;
  if (t.id === 'mod-state') { S.modState = t.value; renderInstalled(); animateIn($('mod-list')); }
  if (t.id === 'mod-order') { S.modSort = t.value; renderInstalled(); animateIn($('mod-list')); }
  if (t.id === 'mod-sort') { S.sort = t.value; loadBrowse(); }
  if (t.id === 'mod-category') { S.category = t.value; loadBrowse(); }
  if (t.id === 'pack-game') { S.packGame = t.value; loadBrowse(); }
  if (t.id === 'pack-loader') { S.packLoader = t.value; loadBrowse(); }
});
