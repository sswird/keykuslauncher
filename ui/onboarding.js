// First-run setup and the guided tour.
import {
  S, $, esc, icon, logo, actions, invoke, saveSettings, render, reload, call, toast, themeCards, selectedAccount, skinUrl, steveTexture, hydrateBanners, animateIn, go,
} from './core.js';
import { closeSheet } from './profiles.js';
import { mountSkin } from './skin3d.js';
import { accentRow, lookSeg, miniLauncher } from './customize.js';
import { motionOn, speed, syncSliders } from './motion.js';

const TOUR = [
  { view: 'home', sel: '[data-play-slot], .play', title: 'Oyna', text: 'Seçili profili buradan başlatırsın. Oyun ve Java kendiliğinden iner, sorunlu mod varsa açılmadan önce uyarırım.' },
  { view: 'home', sel: '.hm-switch', title: 'Profil', text: 'Başka bir profile geçmek için buraya tıkla.' },
  { view: 'profiles', sel: '[data-view=profiles]', title: 'Profiller', text: 'Her profilin kendi sürümü, modları ve dünyaları var. Bir profile tıkla: dünyalar, sunucular, ekran görüntüleri ve geçmiş orada.' },
  { view: 'packs', sel: '[data-view=packs]', title: 'Modpack', text: 'Hazır paketleri tek tıkla kur, dosyadan içe aktar ya da başka launcher\'dan taşı.' },
  { view: 'mods', sel: '[data-view=mods]', title: 'Modlar', text: 'Modrinth ve CurseForge aynı listede, ikonlar nereden geldiğini gösterir. Hızlandır düğmesi performans modlarını kurar.' },
  { view: 'account', sel: '[data-view=account]', title: 'Hesap ve skin', text: 'Şifre yok, sadece kullanıcı adı. Dosyadan ya da oyuncu adından skin alabilirsin.' },
  { view: 'settings', sel: '[data-view=settings]', title: 'Ayarlar', text: 'Bellek, Java, otomatik dünya yedeği ve CurseForge anahtarı burada.' },
  { view: 'home', sel: '[data-a=toggleConsole]', title: 'Konsol', text: 'Oyun çökerse sebebini kendim anlatırım, ayrıntısı burada.' },
  { view: 'home', sel: '#palette-btn', title: 'Komutlar', text: 'Ctrl+K ile her şeye klavyeden ulaş.' },
  { view: 'customize', sel: '[data-view=customize]', title: 'Görünüm', text: 'Renk, arka plan, yazı tipi, düzen, animasyon: hepsi burada. İyi oyunlar!' },
];

// ---- First run -------------------------------------------------------------

const VALID_NAME = /^[A-Za-z0-9_]{3,16}$/;
const NAME_IDEAS = ['Madenci', 'Gezgin', 'Demirci', 'Kasif', 'Yapici', 'Golge', 'Cevherci', 'Ciftci'];
const NAME_HINT = '3 ile 16 karakter: harf, rakam, alt çizgi.';

export function openOnboarding() {
  S.onboard = { steps: selectedAccount() ? ['welcome', 'look', 'start'] : ['welcome', 'name', 'look', 'start'], step: 0, dir: 1, name: '', tour: true };
  renderOnboard();
}
actions.openOnboarding = openOnboarding;

/** A step's heading, as in ShowMyTemps' setup: a small accent tag, the title, one line under it. */
const head = (tag, title, sub) => `<div class="ob-head"><span class="ob-tag-line">${tag}</span><h1>${title}</h1><p>${sub}</p></div>`;

const STEPS = {
  welcome: () => `<div class="ob-step ob-welcome">
    <div class="ob-mark">${logo(92)}</div>
    <h1>Hoş geldin</h1>
    <p>Birkaç kısa adımla Keykus'u sana göre ayarlayalım.</p>
    <small>Hepsini sonra Görünüm ve Ayarlar'dan değiştirebilirsin.</small>
    <div class="ob-summary">
      ${[['user-round', 'Adın'], ['palette', 'Görünüm'], ['layers', 'Profil'], ['play', 'Oyna']].map(([ic, label]) => `<span><i>${icon(ic, 22)}</i>${label}</span>`).join('')}
    </div>
  </div>`,

  name: (o) => `<form class="ob-step" data-form="obLogin" id="ob-form" autocomplete="off">
    ${head('Oyuncu', 'Oyuncu adın', 'Oyunda ve sunucularda bu adla görünürsün. Şifre yok, e-posta yok.')}
    <div class="ob-card">
      <label class="ob-row-label" for="ob-name">Kullanıcı adı</label>
      <div class="ob-name" id="ob-name-box">
        <input id="ob-name" name="name" value="${esc(o.name)}" placeholder="Steve" maxlength="16" spellcheck="false" autocomplete="off" />
        <button type="button" class="icon-btn" data-a="obRandom" aria-label="Rastgele ad" title="Rastgele ad">${icon('dices', 17)}</button>
      </div>
      <div class="ob-hint" id="ob-hint">${NAME_HINT}</div>
    </div>
  </form>`,

  look: () => `<div class="ob-step">
    ${head('Görünüm', 'Tema ve renk', 'Seçtiğin an uygulanır; sağdaki önizleme de değişir.')}
    <div class="ob-label">Tema</div>
    ${themeCards()}
    <div class="ob-label">Vurgu rengi</div>
    ${accentRow()}
    <div class="ob-label">Animasyon</div>
    ${lookSeg('motion', [['off', 'Kapalı'], ['fast', 'Hızlı'], ['normal', 'Normal'], ['slow', 'Yavaş']])}
  </div>`,

  start: (o) => {
    const choice = (v, ic, title, text) => `<button class="ob-choice" data-a="obStart" data-v="${v}">
      <span class="tile">${icon(ic, 18)}</span>
      <span class="body"><b>${title}</b><small>${text}</small></span>
      ${icon('chevron-right', 16)}
    </button>`;
    return `<div class="ob-step">
      ${head('Başlangıç', 'Nereden başlayalım?', 'Bir profil açalım; oyun ilk açılışta kendiliğinden iner.')}
      <div class="ob-choices">
        ${choice('fast', 'rocket', 'Hızlı Minecraft', 'En yeni sürüm, Fabric ve performans modları')}
        ${choice('vanilla', 'pickaxe', 'Sade Minecraft', 'En yeni sürüm, hiç mod yok')}
        ${choice('pack', 'package', 'Hazır modpack', 'Modrinth ve CurseForge paketlerine göz at')}
        ${choice('import', 'history', "Başka launcher'dan taşı", 'Resmî launcher, Prism, CurseForge')}
      </div>
      <div class="ob-tour"><div><b>Kısa tur</b><small>Bitince launcher'ı birkaç adımda gezdiririm.</small></div><button class="switch ${o.tour ? 'on' : ''}" data-a="obTour" role="switch" aria-checked="${o.tour}" aria-label="Kısa tur göster"></button></div>
    </div>`;
  },
};

let stopModel = null;
let stagedKind = null;

/** The preview column: the character for the name and start steps, a miniature launcher for the look step. */
function renderStage(kind) {
  const stage = $('ob-stage');
  const wanted = kind === 'welcome' ? 'none' : kind === 'look' ? 'look' : 'model';
  document.querySelector('.ob').classList.toggle('solo', wanted === 'none');
  if (stagedKind === wanted) return;
  stagedKind = wanted;
  stopModel?.();
  stopModel = null;
  const frame = $('ob-frame');
  if (wanted === 'none') {
    frame.innerHTML = '';
    return;
  }
  if (wanted === 'look') {
    frame.innerHTML = `<div class="ob-preview">${miniLauncher()}</div>`;
    $('ob-status').textContent = 'Seçimlerin anında uygulanır';
    hydrateBanners(frame);
    return;
  }
  const account = selectedAccount();
  frame.innerHTML = `<div class="ob-hero"><div class="ob-tag" id="ob-tag">${esc(account?.name || S.onboard.name || 'Oyuncu')}</div><div class="ob-model" id="ob-model" aria-label="Karakter, sürükleyerek döndür"></div><i class="ob-floor"></i></div>`;
  $('ob-status').textContent = 'Sürükleyerek döndür';
  stopModel = mountSkin($('ob-model'), { skinUrl: account?.skin ? skinUrl(account.skin) : steveTexture(), capeUrl: null, slim: account?.slim ?? false });
}

/** The bottom bar: step dots at the left, Back and Next at the right. */
function renderFoot() {
  const o = S.onboard;
  const kind = o.steps[o.step];
  const dots = o.steps.map((_, i) => `<i class="${i === o.step ? 'on' : i < o.step ? 'done' : ''}"></i>`).join('');
  const back = o.step ? `<button class="btn big ghosty" data-a="obBack">Geri</button>` : '';
  const next = kind === 'start'
    ? '<button class="btn big" data-a="obStart" data-v="later">Şimdilik geç</button>'
    : `<button class="btn primary big" data-a="obNext" id="ob-next">${kind === 'welcome' ? 'Başlayalım' : 'Devam'}</button>`;
  $('ob-dots').innerHTML = dots;
  $('ob-acts').innerHTML = back + next;
}

function showStep() {
  const o = S.onboard;
  const main = $('ob-main');
  const old = main.querySelector('.ob-step:not(.out)');
  if (old && motionOn()) {
    old.querySelectorAll('[id]').forEach((el) => el.removeAttribute('id'));
    old.inert = true;
    old.style.setProperty('--dx', `${-o.dir * 44}px`);
    old.classList.add('out');
    setTimeout(() => old.remove(), 220 * speed());
  } else {
    old?.remove();
  }
  const kind = o.steps[o.step];
  main.insertAdjacentHTML('beforeend', STEPS[kind](o));
  const fresh = main.lastElementChild;
  fresh.style.setProperty('--dx', `${o.dir * 28}px`);
  [...fresh.children].forEach((el, i) => el.style.setProperty('--i', i));
  renderStage(kind);
  renderFoot();
  requestAnimationFrame(syncSliders);
  ($('ob-name') ?? $('ob-next'))?.focus({ preventScroll: true });
}

export function renderOnboard() {
  const root = $('onboard');
  const o = S.onboard;
  if (!o) {
    stopModel?.();
    stopModel = null;
    stagedKind = null;
    root.innerHTML = '';
    return;
  }
  if (!root.firstElementChild) {
    root.innerHTML = `<div class="ob">
      <header class="ob-top">
        <span class="ob-brand">${logo(18)}<b>Keykus</b></span>
        <button class="link-btn ob-skip" data-a="obStart" data-v="later">Kurulumu atla</button>
      </header>
      <div class="ob-body">
        <section class="ob-main" id="ob-main"></section>
        <aside class="ob-stage" id="ob-stage">
          <div class="ob-stage-label">Önizleme</div>
          <div class="ob-frame" id="ob-frame"></div>
          <div class="ob-status" id="ob-status"></div>
        </aside>
      </div>
      <footer class="ob-foot"><div class="ob-dots" id="ob-dots"></div><span class="ob-version" id="ob-version"></span><div class="ob-acts" id="ob-acts"></div></footer>
    </div>`;
    invoke('app_version').then((v) => { if ($('ob-version')) $('ob-version').textContent = `Keykus Launcher ${v}`; }).catch(() => {});
  }
  showStep();
}

function move(by) {
  const o = S.onboard;
  o.dir = by;
  o.step += by;
  renderOnboard();
}

async function finishOnboarding({ to = 'home', tour = false } = {}) {
  S.onboard = null;
  S.data.settings.onboarded = true;
  await saveSettings();
  renderOnboard();
  S.view = to;
  render();
  animateIn($('view'));
  if (tour) startTour();
}

async function createProfile(kind) {
  const list = S.versions.length ? S.versions : (await call('list_versions')).map((v) => ({ id: v.id, kind: v.type }));
  const version = list.find((v) => v.kind === 'release')?.id;
  if (!version) {
    toast('Sürüm listesi alınamadı, internetini kontrol et', true);
    return false;
  }
  const fast = kind === 'fast';
  const saved = await call('save_profile', {
    profile: { id: '', name: fast ? 'Hızlı Minecraft' : 'Sade Minecraft', version, loader: fast ? 'fabric' : 'vanilla', icon: fast ? 'rocket' : 'pickaxe' },
  });
  await call('select_profile', { id: saved.id });
  await reload();
  // The profile is usable without these, so a failed download shouldn't hold the player back.
  if (fast) call('mods_boost', { profileId: saved.id }).catch(() => {});
  return true;
}

Object.assign(actions, {
  // On the name step, Next sends the name form (it checks the name first).
  obNext: () => (S.onboard.steps[S.onboard.step] === 'name' ? $('ob-form').requestSubmit() : move(1)),
  obBack: () => move(-1),
  obTour: (_, el) => {
    S.onboard.tour = !S.onboard.tour;
    el.classList.toggle('on', S.onboard.tour);
  },
  obRandom: () => {
    const name = `${NAME_IDEAS[Math.floor(Math.random() * NAME_IDEAS.length)]}${Math.floor(Math.random() * 90) + 10}`;
    $('ob-name').value = name;
    $('ob-name').dispatchEvent(new Event('input', { bubbles: true }));
  },
  obStart: async ({ v }, el) => {
    const { tour } = S.onboard;
    if (v === 'fast' || v === 'vanilla') {
      el.classList.add('busy');
      el.querySelector('.tile').innerHTML = icon('loader-circle', 18, 'spin');
      document.querySelectorAll('.ob-choice').forEach((b) => { b.disabled = true; });
      const made = await createProfile(v).catch(() => false);
      if (!made) {
        el.classList.remove('busy');
        S.onboard.dir = 0;
        document.querySelectorAll('.ob-choice').forEach((b) => { b.disabled = false; });
        el.querySelector('.tile').innerHTML = icon(v === 'fast' ? 'rocket' : 'pickaxe', 18);
        return;
      }
      await finishOnboarding({ tour });
    } else if (v === 'pack') {
      await finishOnboarding({ to: 'packs' });
    } else if (v === 'import') {
      await finishOnboarding();
      actions.openImport();
    } else {
      await finishOnboarding({ tour });
    }
  },
});

document.addEventListener('input', (e) => {
  if (e.target.id !== 'ob-name') return;
  S.onboard.name = e.target.value;
  if ($('ob-tag')) $('ob-tag').textContent = e.target.value.trim() || 'Oyuncu';
  $('ob-hint').classList.remove('bad');
  $('ob-hint').textContent = NAME_HINT;
});

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'obLogin') return;
  e.preventDefault();
  const name = $('ob-name').value.trim();
  if (!VALID_NAME.test(name)) {
    $('ob-name-box').classList.add('shake');
    $('ob-hint').classList.add('bad');
    $('ob-hint').textContent = 'Bu ad olmaz: 3 ile 16 karakter, sadece harf, rakam ve alt çizgi.';
    return;
  }
  await call('add_account', { name });
  await reload();
  render();
  move(1);
});

// ---- Tour ------------------------------------------------------------------

export function startTour() {
  closeSheet();
  S.tour = 0;
  showTourStep();
}

export function endTour() {
  S.tour = null;
  $('tour').innerHTML = '';
}

export const tourOpen = () => S.tour !== null;

function showTourStep() {
  const step = TOUR[S.tour];
  if (S.view !== step.view) {
    S.view = step.view;
    render();
  }
  // Views render asynchronously; the anchors exist after the next frame.
  requestAnimationFrame(() => requestAnimationFrame(placeTour));
}

function placeTour() {
  if (S.tour === null) return;
  const step = TOUR[S.tour];
  const target = document.querySelector(step.sel);
  const r = target?.getBoundingClientRect();
  const visible = r && r.width > 0;
  const pad = 6;
  const layer = $('tour');
  if (!layer.firstElementChild) layer.innerHTML = '<div class="tour-layer"><div class="spot" id="spot"></div><div class="tip" id="tip" role="dialog"></div></div>';
  const spot = $('spot');
  spot.classList.toggle('none', !visible);
  // Kept between steps, so the highlight glides to its next target.
  Object.assign(spot.style, visible
    ? { left: `${r.left - pad}px`, top: `${r.top - pad}px`, width: `${r.width + pad * 2}px`, height: `${r.height + pad * 2}px` }
    : { left: '', top: '', width: '', height: '' });

  const last = S.tour === TOUR.length - 1;
  const tip = $('tip');
  tip.setAttribute('aria-label', step.title);
  tip.innerHTML = `
    <h3>${esc(step.title)}</h3><p>${esc(step.text)}</p>
    <div class="tip-foot">
      <span class="count">${S.tour + 1} / ${TOUR.length}</span>
      ${last ? '' : '<button class="link-btn" data-a="tourEnd">Atla</button>'}
      ${S.tour ? `<button class="btn" data-a="tourPrev" aria-label="Geri">${icon('arrow-left', 15)}</button>` : ''}
      <button class="btn primary" data-a="${last ? 'tourEnd' : 'tourNext'}">${last ? 'Bitir' : 'İleri'}</button>
    </div>`;

  const t = tip.getBoundingClientRect();
  const margin = 14;
  let left = (innerWidth - t.width) / 2;
  let top = (innerHeight - t.height) / 2;
  if (visible) {
    if (r.right + margin + t.width < innerWidth && r.left < innerWidth / 3) {
      left = r.right + margin + pad;
      top = r.top + r.height / 2 - t.height / 2;
    } else if (r.bottom + margin + t.height < innerHeight) {
      left = r.left + r.width / 2 - t.width / 2;
      top = r.bottom + margin + pad;
    } else {
      left = r.left + r.width / 2 - t.width / 2;
      top = r.top - t.height - margin - pad;
    }
  }
  tip.style.left = `${Math.max(10, Math.min(left, innerWidth - t.width - 10))}px`;
  tip.style.top = `${Math.max(46, Math.min(top, innerHeight - t.height - 10))}px`;
}

window.addEventListener('resize', () => { if (S.tour !== null) placeTour(); });

Object.assign(actions, {
  startTour,
  tourNext: () => { S.tour++; showTourStep(); },
  tourPrev: () => { S.tour--; showTourStep(); },
  tourEnd: endTour,
});
