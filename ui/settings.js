// The settings page.
import {
  S, $, esc, icon, brand, gb, animateIn, loadImage, mediaBase, listen, call, invoke, sizeText, afterViews, actions, views, render, reloadAndRender, saveSettings, memoryMax, toast, openMenu,
} from './core.js';
import { syncSliders } from './motion.js';
import { prefsPage, setRow, setStack } from './prefs.js';

const CF_CONSOLE = 'https://console.curseforge.com/';
const MEMORY_STEPS = [2, 4, 6, 8, 12, 16];

const toggle = (key, label, hint) => setRow(label, hint, `<button class="switch ${S.data.settings[key] ? 'on' : ''}" data-a="toggleSetting" data-key="${key}" role="switch" aria-checked="${S.data.settings[key]}" aria-label="${label}"></button>`);
const choice = (id, label, current, options) => `<select class="field slim" id="${id}" aria-label="${label}">${options.map(([k, v]) => `<option value="${k}" ${current === k ? 'selected' : ''}>${v}</option>`).join('')}</select>`;

const memoryHint = (mb) => (mb > S.totalMem - 1536
  ? `<span class="warn-text">Bilgisayarında ${gb(S.totalMem)} var, bu kadarı sistemi yavaşlatır.</span>`
  : `Bilgisayarında ${gb(S.totalMem)} var.`);

function markMemory(mb) {
  document.querySelectorAll('[data-a=memPreset]').forEach((b) => b.classList.toggle('on', Number(b.dataset.mb) === mb));
  syncSliders();
}

views.settings = () => {
  const s = S.data.settings;
  const presets = MEMORY_STEPS.map((n) => n * 1024).filter((mb) => mb <= memoryMax());
  return prefsPage({
    page: 'settings',
    title: 'Ayarlar',
    sections: [
      {
        id: 'game', icon: 'gamepad', title: 'Oyun',
        body: `${setStack('Bellek', '', `<input type="range" id="set-mem" min="1024" max="${memoryMax()}" step="512" value="${s.memoryMb}" aria-label="Bellek" />
            <div class="mem-row"><div class="seg small">${presets.map((mb) => `<button class="${s.memoryMb === mb ? 'on' : ''}" data-a="memPreset" data-mb="${mb}">${gb(mb)}</button>`).join('')}</div><span class="hint" id="mem-hint">${memoryHint(s.memoryMb)}</span></div>`, `<span class="value" id="mem-val">${gb(s.memoryMb)}</span>`)}
          ${setRow('Oyun dili', 'Yeni profiller bu dille açılır.', choice('set-lang', 'Oyun dili', s.gameLanguage, [['tr_tr', 'Türkçe'], ['en_us', 'English'], ['', 'Oyunun varsayılanı']]))}
          ${setRow('Pencere boyutu', 'Boş bırakırsan oyun kendi boyutunda açılır.', `<div class="size-inputs">
            <input class="field" id="set-width" type="number" min="0" max="7680" value="${s.width || ''}" placeholder="Genişlik" aria-label="Genişlik" />
            <span>×</span>
            <input class="field" id="set-height" type="number" min="0" max="4320" value="${s.height || ''}" placeholder="Yükseklik" aria-label="Yükseklik" />
          </div>`)}
          ${toggle('autoBackup', 'Otomatik dünya yedeği', 'Oyun açılmadan önce son dünyanı yedekler, en fazla 5 tane tutar.')}
          ${toggle('showSnapshots', 'Snapshot sürümleri', 'Sürüm listesinde deneme sürümlerini de göster.')}
          ${toggle('showOld', 'Eski sürümler', 'Sürüm listesinde alpha ve beta sürümlerini de göster.')}`,
      },
      {
        id: 'speed', icon: 'zap', title: 'Performans',
        body: `${toggle('performanceJvm', 'Performans ayarları', 'Java bellek temizliğini kısa takılmalar için ayarlar.')}
          ${setRow('Oyun önceliği', 'Arka planda çok şey açıkken takılmayı azaltır.', choice('set-priority', 'Oyun önceliği', s.priority, [['normal', 'Normal'], ['above', 'Yüksek'], ['high', 'En yüksek']]))}
          ${toggle('hideOnLaunch', 'Oyun açılınca gizlen', 'Oyun kapanınca launcher geri gelir.')}`,
      },
      {
        id: 'java', icon: 'cpu', title: 'Java',
        body: `${setStack('Java yolu', 'Boş bırakırsan her sürüm için doğru Java kendiliğinden iner.', `<div class="inline">
            <input class="field" id="set-java" placeholder="Otomatik" value="${esc(s.javaPath)}" spellcheck="false" />
            <button class="btn" data-a="findJava">${icon('search', 15)} Bul</button>
            <button class="btn" data-a="pickJava" aria-label="Java seç" title="Dosyadan seç">${icon('folder-open', 15)}</button>
          </div>`)}
          ${setStack('JVM argümanları', 'Bütün profillere eklenir.', `<input class="field" id="set-jvm" placeholder="Boş bırakabilirsin" value="${esc(s.jvmArgs)}" spellcheck="false" />`)}`,
      },
      {
        id: 'net', icon: 'download', title: 'İndirme',
        body: `${setRow('Aynı anda indirme', 'İnternetin zayıfsa düşür.', choice('set-downloads', 'Aynı anda indirme', s.maxDownloads, [[0, 'Otomatik'], [8, '8 dosya'], [16, '16 dosya'], [32, '32 dosya']]))}
          ${setStack('HTTP proxy', 'İki ayar da launcher yeniden açılınca geçerli olur.', `<input class="field" id="set-proxy" placeholder="http://adres:port" value="${esc(s.proxy)}" spellcheck="false" autocomplete="off" />`)}`,
      },
      {
        id: 'disk', icon: 'hard-drive', title: 'Depolama',
        body: `<div class="set stack"><div class="storage" id="storage">Hesaplanıyor</div></div>
          ${setRow('Kullanılmayan sürümler', '<span id="unused-hint">Hiçbir profilin kullanmadığı oyun dosyaları.</span>', `<button class="btn" data-a="storageClean" id="storage-clean" data-arm disabled>${icon('trash-2', 15)} Temizle</button>`)}
          ${setRow('Veri klasörü', `<span class="path-hint">${esc(S.dataDir)}</span>`, `<button class="btn" data-a="openFolder">${icon('folder-open', 15)} Aç</button>`)}`,
      },
      {
        id: 'links', icon: 'plug', title: 'Bağlantılar',
        body: `${setStack(`<span class="brand-label">${brand('curseforge', 15)} CurseForge API anahtarı</span>`, 'CurseForge modlarını aramak için gerekir.', `<div class="inline">
            <input class="field" id="set-cf" type="password" placeholder="Ücretsiz anahtarını yapıştır" value="${esc(s.curseforgeKey)}" spellcheck="false" autocomplete="off" />
            <button class="btn" data-a="openCfConsole">${icon('external-link', 15)} Anahtar al</button>
          </div>`, `<span class="value">${S.cfReady ? 'Bağlı' : 'Girilmedi'}</span>`)}
          ${setStack('Microsoft uygulama kimliği', 'Microsoft hesabıyla giriş için gerekir.', `<input class="field" id="set-ms" placeholder="Azure uygulama (client) kimliği" value="${esc(s.microsoftClientId)}" spellcheck="false" autocomplete="off" />`, `<span class="value">${S.msReady ? 'Girildi' : 'Girilmedi'}</span>`)}
          ${setStack('Görsel arama anahtarı', 'Her ekran kartı ve anakartın fotoğrafını bulmak için gerekir. serper.dev üzerinden ücretsiz alınır.', `<div class="inline">
            <input class="field" id="set-image-key" type="password" placeholder="Serper API anahtarı" value="${esc(s.imageSearchKey)}" spellcheck="false" autocomplete="off" />
            <button class="btn" data-a="openLink" data-url="https://serper.dev/">${icon('external-link', 15)} Anahtar al</button>
          </div>`)}`,
      },
      {
        id: 'system', icon: 'circuit-board', title: 'Sistem',
        body: `<div class="set stack"><div class="sys-card" id="sys-card"></div></div>
          ${toggle('hardwarePhotos', 'Donanım fotoğrafları', 'Parçalarının fotoğrafını otomatik arar. Bunun için model adları gönderilir.')}`,
      },
      {
        id: 'about', icon: 'info', title: 'Hakkında',
        body: `${setRow('Keykus Launcher', 'Minecraft, Mojang Studios\'un markasıdır, bu launcher resmî değildir.', '<span class="value" id="app-version"></span>')}
          ${setRow('Karşılama ekranı', 'İlk açılıştaki kurulumu yeniden göster.', `<button class="btn" data-a="openOnboarding">Aç</button>`)}
          ${setRow('Tanıtım turu', "Launcher'ı adım adım tekrar göster.", `<button class="btn" data-a="startTour">Başlat</button>`)}
          ${setRow('Kullanılanlar', 'Lucide, Simple Icons, Geist, authlib-injector', '')}`,
      },
    ],
  });
};

async function loadStorage() {
  const info = await invoke('storage_info').catch(() => null);
  const root = $('storage');
  if (!info || !root) return;
  const parts = [['Profiller', info.profiles], ['Oyun dosyaları', info.game], ['Görseller ve sesler', info.assets], ['Java', info.java]];
  const total = parts.reduce((sum, [, v]) => sum + v, 0) || 1;
  root.innerHTML = `<div class="storage-bar">${parts.map(([, v], i) => `<i class="s${i}" style="width:${(v / total) * 100}%"></i>`).join('')}</div>
    <div class="storage-legend">${parts.map(([k, v], i) => `<span><i class="s${i}"></i>${k} <b>${sizeText(v)}</b></span>`).join('')}</div>`;
  $('unused-hint').textContent = info.unusedCount ? `${info.unusedCount} klasör, ${sizeText(info.unused)} yer açılır. Gerekirse yeniden iner.` : 'Temizlenecek bir şey yok.';
  $('storage-clean').disabled = !info.unusedCount;
}

function uptimeText(secs) {
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  return days ? `${days}g ${hours}sa` : `${hours}sa ${Math.floor((secs % 3600) / 60)}dk`;
}

const PARTS = [['cpu', 'cpu', 'İşlemci'], ['gpu', 'microchip', 'Ekran kartı'], ['board', 'circuit-board', 'Anakart']];
let systemInfo = null;

/** Product shots sit on white, which would be a bright box on this card, so the white is cleared. */
function cutOut(image) {
  const scale = Math.min(1, 460 / Math.max(image.width, image.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.round(image.width * scale);
  canvas.height = Math.round(image.height * scale);
  const g = canvas.getContext('2d', { willReadFrequently: true });
  g.drawImage(image, 0, 0, canvas.width, canvas.height);
  const { width: w, height: h } = canvas;
  const pixels = g.getImageData(0, 0, w, h);
  const light = (i) => Math.min(pixels.data[i], pixels.data[i + 1], pixels.data[i + 2]) > 226;
  const edge = [];
  for (let x = 0; x < w; x++) edge.push(x, x + (h - 1) * w);
  for (let y = 0; y < h; y++) edge.push(y * w, y * w + w - 1);
  if (edge.filter((p) => light(p * 4)).length / edge.length < 0.6) {
    canvas.classList.add('boxed');
    return canvas;
  }
  const seen = new Uint8Array(w * h);
  const stack = edge.filter((p) => light(p * 4));
  while (stack.length) {
    const p = stack.pop();
    if (seen[p] || !light(p * 4)) continue;
    seen[p] = 1;
    pixels.data[p * 4 + 3] = 0;
    if (p % w) stack.push(p - 1);
    if ((p + 1) % w) stack.push(p + 1);
    if (p >= w) stack.push(p - w);
    if (p < w * (h - 1)) stack.push(p + w);
  }
  g.putImageData(pixels, 0, 0);
  return canvas;
}

function partName(part) {
  return part === 'cpu' ? systemInfo.cpu : part === 'gpu' ? systemInfo.gpu : systemInfo.board;
}

const emptyPicture = (part) => `${icon(PARTS.find(([k]) => k === part)[1], 38)}<em>Fotoğraf bul</em>`;

async function showPhoto(part, photo, fresh = false) {
  const slot = $(`hw-${part}`);
  if (!slot) return;
  if (!photo) {
    slot.innerHTML = emptyPicture(part);
    slot.classList.remove('has-photo');
  } else {
    const image = await loadImage(`${mediaBase}/hw/${photo.id}${fresh ? `?${Date.now()}` : ''}`).catch(() => null);
    if (!image || !$(`hw-${part}`)) return;
    slot.replaceChildren(cutOut(image));
    slot.classList.add('has-photo');
    animateIn(slot);
  }
  systemInfo.credits[part] = photo?.credit ?? '';
  const credits = $('hw-credit');
  if (credits) credits.textContent = [...new Set(Object.values(systemInfo.credits).filter(Boolean))].join(' · ');
}

async function loadSystem() {
  const info = await invoke('system_info').catch(() => null);
  const root = $('sys-card');
  if (!info || !root) return;
  systemInfo = { ...info, credits: {} };
  const onOff = (v) => (v ? 'Açık' : 'Kapalı');
  const parts = PARTS.filter(([k]) => partName(k));
  const rows = [
    ['memory-stick', `${Math.ceil(S.totalMem / 2048) * 2} GB RAM`],
    ['key-round', info.tpm ? `TPM ${info.tpm}.0` : 'TPM yok'],
    ['shield-check', info.secureBoot === null ? 'Secure Boot yok' : `Secure Boot ${onOff(info.secureBoot)}`],
    ['monitor', info.windows],
    ['clock', `${uptimeText(info.uptimeSecs)} açık`],
  ].filter(([, text]) => text);
  root.innerHTML = `<div class="hw-tiles">${parts.map(([k, , label]) => `<button class="hw-tile" data-a="hwTile" data-part="${k}">
      <span class="hw-pic" id="hw-${k}">${icon('loader-circle', 22, 'spin')}</span>
      <span class="hw-text"><small>${label}</small><b>${esc(partName(k))}</b></span>
    </button>`).join('')}</div>
    <form class="hw-key" id="hw-key" data-form="hwKey" hidden autocomplete="off">
      <span>Fotoğraflar kendiliğinden gelsin ister misin? Ücretsiz anahtarı yapıştır.</span>
      <input class="field" name="key" type="password" placeholder="Serper API anahtarı" spellcheck="false" autocomplete="off" />
      <button class="btn primary">Kaydet</button>
      <button type="button" class="btn" data-a="openLink" data-url="https://serper.dev/">${icon('external-link', 14)} Anahtar al</button>
    </form>
    <ul class="sys-list">${rows.map(([ic, text]) => `<li>${icon(ic, 15)}<span>${esc(text)}</span></li>`).join('')}</ul>
    <p class="hw-credit" id="hw-credit"></p>`;
  animateIn(root);

  const found = await Promise.all(parts.map(async ([k]) => {
    const photo = await invoke('hardware_photo', { part: k, name: partName(k) }).catch(() => null);
    await showPhoto(k, photo);
    return photo;
  }));
  if ($('hw-key')) $('hw-key').hidden = S.imageReady || found.every(Boolean);
}

async function useImageKey(key) {
  S.data.settings.imageSearchKey = key;
  await saveSettings();
  await invoke('hardware_retry');
  await reloadAndRender();
}

const findPhoto = (part) => call('hardware_find', { part, name: partName(part) });

Object.assign(actions, {
  hwTile: ({ part }, el) => {
    if (!$(`hw-${part}`).classList.contains('has-photo')) {
      findPhoto(part);
      return;
    }
    openMenu(el, [
      { label: 'Başka fotoğraf bul', icon: 'search', on: () => findPhoto(part) },
      { label: 'Dosyadan seç', icon: 'image', on: async () => {
        const photo = await call('hardware_pick', { name: partName(part) });
        if (photo) showPhoto(part, photo, true);
      } },
      { label: 'Fotoğrafı kaldır', icon: 'x', on: async () => {
        await call('hardware_clear', { name: partName(part) });
        showPhoto(part, null);
      } },
    ]);
  },
});

listen('hardware-picked', ({ payload }) => {
  toast('Fotoğraf eklendi');
  showPhoto(payload.part, payload.photo, true);
});
listen('hardware-failed', ({ payload }) => toast(String(payload), true));

document.addEventListener('submit', (e) => {
  if (e.target.dataset.form !== 'hwKey') return;
  e.preventDefault();
  useImageKey(e.target.elements.key.value.trim());
});

afterViews.settings = () => {
  loadStorage();
  loadSystem();
  invoke('app_version').then((v) => { if ($('app-version')) $('app-version').textContent = `Sürüm ${v}`; });
};

function showMemory(mb) {
  S.data.settings.memoryMb = mb;
  $('mem-val').textContent = gb(mb);
  $('mem-hint').innerHTML = memoryHint(mb);
  markMemory(mb);
}

Object.assign(actions, {
  memPreset: ({ mb }) => {
    $('set-mem').value = mb;
    showMemory(Number(mb));
    saveSettings();
  },
  storageClean: async () => {
    const freed = await call('storage_clean');
    toast(`${sizeText(freed)} yer açıldı`);
    loadStorage();
  },
  toggleSetting: async ({ key }, el) => {
    S.data.settings[key] = !S.data.settings[key];
    el.classList.toggle('on', S.data.settings[key]);
    el.setAttribute('aria-checked', S.data.settings[key]);
    await saveSettings();
  },
  findJava: async (_, el) => {
    const found = await call('java_find');
    if (!found.length) {
      toast('Bilgisayarında Java bulunamadı', true);
      return;
    }
    openMenu(el, found.map((j) => ({
      label: `Java ${j.version}${j.vendor ? ` · ${j.vendor}` : ''}`,
      icon: 'cpu',
      checked: j.path === S.data.settings.javaPath,
      on: async () => {
        S.data.settings.javaPath = j.path;
        await saveSettings();
        render();
      },
    })));
  },
  pickJava: async () => {
    const path = await call('pick_java');
    if (path) {
      S.data.settings.javaPath = path;
      await saveSettings();
      render();
    }
  },
  openCfConsole: () => call('open_url', { url: CF_CONSOLE }),
  openLink: ({ url }) => call('open_url', { url }),
});

document.addEventListener('input', (e) => {
  if (e.target.id === 'set-mem') showMemory(Number(e.target.value));
});

document.addEventListener('change', async (e) => {
  const t = e.target;
  const s = S.data?.settings;
  if (!s) return;
  if (t.id === 'set-mem') saveSettings();
  if (t.id === 'set-java') { s.javaPath = t.value.trim(); saveSettings(); }
  if (t.id === 'set-jvm') { s.jvmArgs = t.value; saveSettings(); }
  if (t.id === 'set-priority') { s.priority = t.value; saveSettings(); }
  if (t.id === 'set-downloads') { s.maxDownloads = Number(t.value); saveSettings(); }
  if (t.id === 'set-proxy') { s.proxy = t.value.trim(); saveSettings(); }
  if (t.id === 'set-lang') { s.gameLanguage = t.value; saveSettings(); }
  if (t.id === 'set-width') { s.width = Number(t.value) || 0; saveSettings(); }
  if (t.id === 'set-height') { s.height = Number(t.value) || 0; saveSettings(); }
  if (t.id === 'set-image-key') useImageKey(t.value.trim());
  if (t.id === 'set-ms') {
    s.microsoftClientId = t.value.trim();
    await saveSettings();
    await reloadAndRender();
  }
  if (t.id === 'set-cf') {
    s.curseforgeKey = t.value.trim();
    await saveSettings();
    await reloadAndRender();
    toast(S.cfReady ? 'CurseForge bağlandı' : 'Anahtar silindi');
  }
});
