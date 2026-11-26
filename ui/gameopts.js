// A profile's quick game settings: the options.txt values players change most, set before the game opens.
import { S, $, esc, icon, actions, call, toast, profileById } from './core.js';
import { setRow } from './prefs.js';

const LANGS = [
  ['tr_tr', 'Türkçe'], ['en_us', 'English (US)'], ['en_gb', 'English (UK)'], ['de_de', 'Deutsch'],
  ['fr_fr', 'Français'], ['es_es', 'Español'], ['pt_br', 'Português (Brasil)'], ['ru_ru', 'Русский'],
  ['az_az', 'Azərbaycanca'], ['ar_sa', 'العربية'], ['ja_jp', '日本語'], ['zh_cn', '简体中文'],
];

/** Doubles as the game writes them: `0.0`, `0.25`. */
const dbl = (x) => (Number.isInteger(x) ? x.toFixed(1) : String(Number(x.toFixed(4))));
const pct = (n) => `%${n}`;

// Shown value <-> stored value. `def` is what the game uses when the key isn't in the file.
const RANGES = {
  renderDistance: { label: 'Görüş mesafesi', min: 2, max: 32, step: 1, def: 12, show: (n) => `${n} chunk`, put: String, get: Number },
  simulationDistance: { label: 'Simülasyon mesafesi', hint: 'Mob ve bitkilerin ne kadar uzakta yaşamaya devam ettiği. 1.18 ve sonrası.', min: 5, max: 32, step: 1, def: 12, show: (n) => `${n} chunk`, put: String, get: Number },
  fov: { label: 'Görüş alanı', min: 30, max: 110, step: 1, def: 70, show: (n) => (n === 70 ? 'Normal' : n === 110 ? 'Quake Pro' : `${n}°`), put: (n) => dbl((n - 70) / 40), get: (v) => Math.round(70 + Number(v) * 40) },
  maxFps: { label: 'Kare hızı sınırı', min: 10, max: 260, step: 10, def: 120, show: (n) => (n >= 260 ? 'Sınırsız' : `${n} FPS`), put: String, get: Number },
  gamma: { label: 'Parlaklık', min: 0, max: 100, step: 1, def: 50, show: (n) => (n === 0 ? 'Loş' : n === 100 ? 'Parlak' : pct(n)), put: (n) => dbl(n / 100), get: (v) => Math.round(Number(v) * 100) },
  soundCategory_master: { label: 'Ana ses', min: 0, max: 100, step: 1, def: 100, show: pct, put: (n) => dbl(n / 100), get: (v) => Math.round(Number(v) * 100) },
  soundCategory_music: { label: 'Müzik', min: 0, max: 100, step: 1, def: 100, show: pct, put: (n) => dbl(n / 100), get: (v) => Math.round(Number(v) * 100) },
  mouseSensitivity: { label: 'Fare hassasiyeti', min: 0, max: 200, step: 1, def: 100, show: pct, put: (n) => dbl(n / 200), get: (v) => Math.round(Number(v) * 200) },
};

const SEGS = {
  guiScale: { label: 'Arayüz boyutu', hint: 'Ekran küçükse büyük değerleri oyun kendisi küçültür.', def: '0', options: [['0', 'Otomatik'], ['1', '1'], ['2', '2'], ['3', '3'], ['4', '4']] },
  graphicsMode: { label: 'Grafik', def: '1', options: [['0', 'Hızlı'], ['1', 'Şık'], ['2', 'Muhteşem']] },
  particles: { label: 'Parçacıklar', def: '0', options: [['0', 'Hepsi'], ['1', 'Azaltılmış'], ['2', 'En az']] },
};

const TOGGLES = {
  enableVsync: { label: 'Dikey eşitleme', hint: 'Görüntü yırtılmasını önler, FPS ekranın hızını geçmez.', def: true },
  fullscreen: { label: 'Tam ekran', def: false },
  entityShadows: { label: 'Varlık gölgeleri', def: true },
  bobView: { label: 'Kamera sallanması', hint: 'Yürürken görüntü hafifçe sallanır.', def: true },
  showSubtitles: { label: 'Altyazılar', hint: 'Sesler ekranda yazıyla da gösterilir.', def: false },
  autoJump: { label: 'Otomatik zıplama', def: false },
  toggleCrouch: { label: 'Eğilme açık kalsın', hint: 'Bir kez bas eğil, bir daha bas kalk.', def: false },
  toggleSprint: { label: 'Koşma açık kalsın', def: false },
};

const SECTIONS = [
  ['Görüntü', ['renderDistance', 'simulationDistance', 'fov', 'maxFps', 'guiScale', 'graphicsMode', 'particles', 'gamma', 'enableVsync', 'fullscreen', 'entityShadows', 'bobView']],
  ['Ses', ['soundCategory_master', 'soundCategory_music', 'showSubtitles']],
  ['Kontroller', ['mouseSensitivity', 'autoJump', 'toggleCrouch', 'toggleSprint']],
  ['Dil', ['lang']],
];

const stored = (key) => S.page.options?.values?.[key];
const locked = () => Boolean(S.run[S.page.id]);

function control(key) {
  const off = locked() ? 'disabled' : '';
  if (RANGES[key]) {
    const r = RANGES[key];
    const raw = stored(key);
    const n = Math.min(r.max, Math.max(r.min, raw === undefined || Number.isNaN(r.get(raw)) ? r.def : r.get(raw)));
    return setRow(r.label, r.hint ?? '', `<div class="range-ctl">
      <input type="range" data-opt="${key}" min="${r.min}" max="${r.max}" step="${r.step}" value="${n}" aria-label="${r.label}" ${off} />
      <span class="value wide" id="ov-${key}">${r.show(n)}</span></div>`);
  }
  if (SEGS[key]) {
    const g = SEGS[key];
    const cur = stored(key) ?? g.def;
    return setRow(g.label, g.hint ?? '', `<div class="seg small">${g.options.map(([v, l]) => `<button class="${cur === v ? 'on' : ''}" data-a="optSeg" data-k="${key}" data-v="${v}" ${off}>${l}</button>`).join('')}</div>`);
  }
  if (TOGGLES[key]) {
    const t = TOGGLES[key];
    const on = stored(key) === undefined ? t.def : stored(key) === 'true';
    return setRow(t.label, t.hint ?? '', `<button class="switch ${on ? 'on' : ''}" data-a="optToggle" data-k="${key}" role="switch" aria-checked="${on}" aria-label="${t.label}" ${off}></button>`);
  }
  const lang = stored('lang') ?? S.data.settings.gameLanguage ?? 'en_us';
  const known = LANGS.some(([v]) => v === lang);
  return setRow('Oyun dili', '', `<select class="field slim" data-opt-select="lang" aria-label="Oyun dili" ${off}>
    ${known ? '' : `<option value="${esc(lang)}" selected>${esc(lang)}</option>`}
    ${LANGS.map(([v, l]) => `<option value="${v}" ${v === lang ? 'selected' : ''}>${l}</option>`).join('')}</select>`);
}

export async function optionsTab(id) {
  S.page.options = await call('options_read', { profileId: id });
  const p = profileById(id);
  const note = locked()
    ? `<p class="opt-note warn">${icon('triangle-alert', 15)} Oyun açık. Kapanırken kendi ayarlarını yazdığı için şimdilik değiştirilemez.</p>`
    : `<p class="opt-note">${icon('info', 15)} Oyunu açtığında geçerli olur. Burada olmayan her şey oyunun kendi ayarlar ekranında.</p>`;
  return `<div class="toolbar">
      <span class="sub" id="opt-status">${S.page.options.exists ? '' : 'Bu profil henüz açılmadı, oyunun varsayılanları gösteriliyor'}</span>
      <button class="btn push" data-a="copyOptionsMenu" ${locked() ? 'disabled' : ''}>${icon('copy', 15)} Başka profilden al</button>
      <button class="btn" data-a="optDefaults" data-arm ${locked() ? 'disabled' : ''}>${icon('rotate-ccw', 15)} Varsayılanlar</button>
    </div>
    ${note}
    <div class="opt">${SECTIONS.map(([title, keys]) => `<h3 class="section">${title}</h3>${keys.map(control).join('')}`).join('')}</div>
    ${p?.version && /^1\.([0-9]|1[0-5])(\.|$)/.test(p.version) ? `<p class="opt-note">${icon('info', 15)} ${esc(p.version)} eski bir sürüm: simülasyon mesafesi ve bazı ayarlar bu sürümde yok, oyun onları yok sayar.</p>` : ''}`;
}

let statusTimer = 0;
async function save(changes) {
  await call('options_write', { profileId: S.page.id, changes });
  S.page.options.values = { ...S.page.options.values, ...changes };
  S.page.options.exists = true;
  const status = $('opt-status');
  if (!status) return;
  status.textContent = 'Kaydedildi';
  clearTimeout(statusTimer);
  statusTimer = setTimeout(() => { if ($('opt-status')) $('opt-status').textContent = ''; }, 1600);
}

actions.optSeg = async ({ k, v }, el) => {
  el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
  await save({ [k]: v });
};

actions.optToggle = async ({ k }, el) => {
  const on = !el.classList.contains('on');
  el.classList.toggle('on', on);
  el.setAttribute('aria-checked', String(on));
  await save({ [k]: String(on) });
};

actions.optDefaults = async () => {
  const changes = {};
  Object.entries(RANGES).forEach(([k, r]) => { changes[k] = r.put(r.def); });
  Object.entries(SEGS).forEach(([k, g]) => { changes[k] = g.def; });
  Object.entries(TOGGLES).forEach(([k, t]) => { changes[k] = String(t.def); });
  await save(changes);
  toast('Oyun ayarları varsayılana döndü');
  actions.profileTab({ tab: 'options' });
};

const showRange = (input) => {
  const key = input.dataset.opt;
  const label = $(`ov-${key}`);
  if (label) label.textContent = RANGES[key].show(Number(input.value));
};

document.addEventListener('input', (e) => {
  if (e.target.dataset?.opt) showRange(e.target);
});

document.addEventListener('change', (e) => {
  const key = e.target.dataset?.opt;
  if (key) {
    showRange(e.target);
    save({ [key]: RANGES[key].put(Number(e.target.value)) });
    return;
  }
  if (e.target.dataset?.optSelect === 'lang') save({ lang: e.target.value });
});
