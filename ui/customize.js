// The appearance page: every control applies at once, and the small preview shows the result.
import {
  S, $, esc, icon, scene, actions, views, call, invoke, look, setLook, resetLook, themeCards, NAV, render, renderRail, renderBackdrop, toast, setAccent,
} from './core.js';
import { syncSliders } from './motion.js';
import { prefsPage, setRow, setStack } from './prefs.js';

// ShowMyTemps' accent colours: purple, amber, red, green, turquoise, blue, pink, cream.
const ACCENTS = ['#9b6cff', '#f0b454', '#f0685c', '#68c880', '#56c8c4', '#64a8f5', '#ec8cba', '#e8e4dc'];

// Motion may still be following the system, so show the speed actually in use.
const current = (key) => (key === 'motion' ? document.documentElement.dataset.motion : look()[key]);

export const lookSeg = (key, options) => `<div class="seg">${options.map(([v, label]) => `<button class="${String(current(key)) === String(v) ? 'on' : ''}" data-a="look" data-k="${key}" data-v="${v}">${label}</button>`).join('')}</div>`;

export function accentRow() {
  const current = look().accent;
  const shown = current || getComputedStyle(document.documentElement).getPropertyValue('--accent').trim();
  return `<div class="swatches">
    ${ACCENTS.map((c) => `<button class="swatch-btn ${current === c ? 'on' : ''}" style="--c:${c}" data-a="lookAccent" data-v="${c}" aria-label="Renk ${c}"></button>`).join('')}
    <label class="swatch-btn custom" title="Kendi rengin">${icon('pipette', 14)}<input type="color" id="look-accent" value="${esc(shown)}" aria-label="Kendi rengin" /></label>
    <button class="link-btn" data-a="lookAccent" data-v="">Tema rengi</button>
  </div>`;
}

/** A miniature launcher drawn with the live theme values. */
export const miniLauncher = () => `<div class="mini-app" aria-hidden="true">
  ${scene({ id: S.data.selectedProfile ?? 'keykus-welcome', version: S.data.profiles[0]?.version ?? '' }, 200, 120)}
  <div class="ma-rail"><i class="on"></i><i></i><i></i><i></i><b></b></div>
  <div class="ma-main">
    <span class="ma-title">Hayatta Kalma</span>
    <span class="ma-play">Oyna</span>
    <div class="ma-panels"><i></i><i></i><i></i></div>
  </div>
</div>`;

const toggle = (key, label, hint = '') => setRow(label, hint, `<button class="switch ${look()[key] ? 'on' : ''}" data-a="lookToggle" data-k="${key}" role="switch" aria-checked="${Boolean(look()[key])}" aria-label="${label}"></button>`);
const slider = (key, label, min, max, unit) => setRow(label, '', `<div class="range-ctl">
  <input type="range" data-look="${key}" data-unit="${unit}" min="${min}" max="${max}" value="${look()[key]}" aria-label="${label}" />
  <span class="value" id="v-${key}">${look()[key]}${unit}</span>
</div>`);
const segRow = (label, key, options) => setRow(label, '', lookSeg(key, options));

views.customize = () => prefsPage({
  page: 'customize',
  title: 'Görünüm',
  head: `<button class="btn" data-a="lookReset" data-arm>${icon('rotate-ccw', 15)} Sıfırla</button>`,
  side: miniLauncher(),
  sections: [
    {
      id: 'theme', icon: 'palette', title: 'Tema',
      body: `<div class="set stack">${themeCards()}</div>
        ${setStack('Vurgu rengi', '', accentRow())}`,
    },
    {
      id: 'bg', icon: 'image', title: 'Ana sayfa görseli',
      body: `${setStack('Ne görünsün', 'Ana sayfadaki çerçevede durur. Dünyandan: son ekran görüntün ya da son Bedrock dünyan; ikisi de yoksa oyunun panoraması.', lookSeg('bg', [['auto', 'Dünyandan'], ['panorama', 'Panorama'], ['image', 'Kendi görselin'], ['solid', 'Görsel yok']]))}
        ${setRow('Kendi görselin', 'PNG, JPG, WEBP ya da hareketli GIF.', `<button class="btn" data-a="wallpaperPick">${icon('image', 15)} Görsel seç</button>`)}
        ${toggle('bgMotion', 'Hareket', 'Görsel çok yavaş süzülür.')}`,
    },
    {
      id: 'type', icon: 'type', title: 'Yazı ve boyut',
      body: `${segRow('Yazı tipi', 'bodyFont', [['google', 'Google Sans'], ['geist', 'Geist'], ['segoe', 'Segoe UI']])}
        ${segRow('Arayüz boyutu', 'zoom', [[90, '%90'], [100, '%100'], [110, '%110'], [125, '%125']])}
        ${segRow('Köşeler', 'radius', [['sharp', 'Keskin'], ['normal', 'Normal'], ['round', 'Yuvarlak']])}`,
    },
    {
      id: 'layout', icon: 'panel-right', title: 'Düzen',
      body: `${segRow('Üst sekmeler', 'navLabels', [['text', 'Sadece yazı'], ['icons', 'Simge ve yazı']])}
        ${toggle('sidePanel', 'Sağ bilgi paneli', 'Hesap, hızlı oyna, sunucular, haberler ve ipucu. Geniş pencerelerde sağda durur.')}
        ${setRow('Açılış sayfası', '', `<select class="field slim" id="look-start" aria-label="Açılış sayfası">${NAV.map(([v, , label]) => `<option value="${v}" ${look().start === v ? 'selected' : ''}>${label}</option>`).join('')}</select>`)}
`,
    },
    {
      id: 'home', icon: 'house', title: 'Ana sayfa',
      body: `${toggle('homeWorlds', 'Dünyalar')}
        ${toggle('homeServers', 'Sunucular')}
        ${toggle('homeNews', 'Minecraft haberleri')}
`,
    },
    {
      id: 'motion', icon: 'sparkles', title: 'Animasyon',
      body: segRow('Hız', 'motion', [['off', 'Kapalı'], ['fast', 'Hızlı'], ['normal', 'Normal'], ['slow', 'Yavaş']]),
    },
    {
      id: 'css', icon: 'code', title: 'Özel CSS',
      body: setStack('Stil kodu', "Launcher'ın stiline eklenir. Bir şey bozulursa üstteki Sıfırla düğmesi siler.", `<textarea class="field code-field" id="look-css" rows="5" placeholder=".play { border-radius: 0; }" spellcheck="false">${esc(look().css)}</textarea>`),
    },
  ],
});

function afterChange(key) {
  if (key === 'zoom') invoke('win_set_zoom', { zoom: look().zoom / 100 }).catch(() => {});
  if (key === 'navLabels' || key === 'sidePanel') renderRail();
  requestAnimationFrame(syncSliders);
}

Object.assign(actions, {
  look: ({ k, v }, el) => {
    setLook(k, k === 'zoom' ? Number(v) : v);
    el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
    afterChange(k);
  },
  lookToggle: ({ k }, el) => {
    const next = !look()[k];
    setLook(k, next);
    el.classList.toggle('on', next);
    el.setAttribute('aria-checked', next);
    afterChange(k);
  },
  lookAccent: ({ v }) => {
    setAccent(v);
    document.querySelectorAll('.swatch-btn[data-v]').forEach((b) => b.classList.toggle('on', b.dataset.v === v));
  },
  lookReset: async () => {
    await resetLook();
    afterChange('zoom');
    render();
    toast('Görünüm sıfırlandı');
  },
  wallpaperPick: async () => {
    if (!await call('wallpaper_pick')) return;
    setLook('wallpaper', Date.now(), false);
    setLook('bg', 'image');
    if (S.view === 'customize') render();
    renderBackdrop();
  },
});

// Dragging applies every step, but only saves when the mouse is released.
document.addEventListener('input', (e) => {
  const t = e.target;
  if (t.dataset.look) {
    setLook(t.dataset.look, Number(t.value), false);
    $(`v-${t.dataset.look}`).textContent = `${t.value}${t.dataset.unit}`;
  }
  if (t.id === 'look-accent') setAccent(t.value, false);
  if (t.id === 'look-css') setLook('css', t.value, false);
});

document.addEventListener('change', (e) => {
  const t = e.target;
  if (t.dataset.look) setLook(t.dataset.look, Number(t.value));
  if (t.id === 'look-accent') setAccent(t.value);
  if (t.id === 'look-css') setLook('css', t.value);
  if (t.id === 'look-start') setLook('start', t.value);
});
