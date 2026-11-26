// Bedrock Edition: the Store-installed game, opened and timed from here, with its worlds.
import { S, $, esc, icon, spinner, toast, call, invoke, actions, views, afterViews, timeAgo, sizeText, listen, reload, animateIn, playTime } from './core.js';

S.bedrock = S.bedrock ?? { info: null, worlds: null, starting: false };

function playArea(info) {
  if (!info) return `<button class="play" disabled>${icon('loader-circle', 20, 'spin')} Bakılıyor</button>`;
  if (!info.installed) {
    return `<button class="play" data-a="bedrockStore">${icon('download', 20)} Microsoft Store'da aç</button>`;
  }
  if (info.running) return `<button class="play live" disabled>${icon('gamepad', 20)} Oyunda</button>`;
  if (S.bedrock.starting) return `<button class="play" disabled>${icon('loader-circle', 20, 'spin')} Açılıyor</button>`;
  return `<button class="play" data-a="bedrockPlay">${icon('play', 20)} Oyna</button>`;
}

function hero() {
  const { info, worlds } = S.bedrock;
  const stats = S.data.bedrock || {};
  const cover = worlds?.find((w) => w.icon)?.icon;
  const meta = [
    info?.installed ? `Sürüm ${esc(info.version)}` : (info ? 'Kurulu değil' : ''),
    worlds ? `${worlds.length} dünya` : '',
    stats.seconds >= 60 ? `${playTime(stats.seconds)} oynandı` : '',
    stats.lastPlayed ? `Son oynama ${timeAgo(stats.lastPlayed)}` : '',
  ].filter(Boolean).map((m) => `<span>${m}</span>`).join('');
  return `<section class="br-hero hm-a">
    ${cover ? `<img class="br-cover" src="${cover}" alt="" />` : '<div class="br-cover br-blank"></div>'}
    <div class="br-body">
      <span class="br-kicker">${icon('gamepad', 13)} Bedrock Edition</span>
      <h2>Minecraft for Windows</h2>
      <div class="hm-meta br-meta">${meta}</div>
      <div class="br-cta" id="br-cta">${playArea(info)}
        ${info?.installed ? `<button class="btn" data-a="bedrockImport">${icon('file-up', 15)} Dünya ya da paket yükle</button>` : ''}
      </div>
    </div>
  </section>`;
}

function worldCards() {
  const { worlds, info } = S.bedrock;
  if (!worlds) return spinner();
  if (!worlds.length) {
    return `<div class="empty">${icon('earth', 28)}${info?.installed ? 'Henüz Bedrock dünyası yok. Oyunda bir dünya oluşturunca burada görünür.' : 'Bedrock kurulunca dünyaların burada görünür.'}</div>`;
  }
  return `<div class="br-worlds">${worlds.map((w, i) => `<button class="br-world" data-a="bedrockWorld" data-i="${i}" title="Klasörünü aç">
      ${w.icon ? `<img src="${w.icon}" alt="" loading="lazy" />` : `<span class="br-noimg">${icon('earth', 26)}</span>`}
      <span class="br-wt"><b>${esc(w.name)}</b><small>${timeAgo(w.lastPlayed)} · ${sizeText(w.size)}${w.shared ? ' · Ortak' : ''}</small></span>
      <span class="br-open">${icon('folder-open', 14)}</span>
    </button>`).join('')}</div>`;
}

views.bedrock = () => `<div class="page wide br">
  <div class="head">
    <h1>Bedrock</h1>
    <button class="btn" data-a="bedrockFolder" data-what="screenshots">${icon('images', 15)} Görüntüler</button>
    <button class="btn" data-a="bedrockFolder" data-what="worlds">${icon('folder-open', 15)} Dünya klasörü</button>
  </div>
  <div id="br-hero">${hero()}</div>
  <h3 class="st-h">Dünyalar ${S.bedrock.worlds?.length ? `<small>${S.bedrock.worlds.length}</small>` : ''}</h3>
  <div id="br-worlds">${worldCards()}</div>
  <p class="br-note">${icon('info', 14)} Bedrock, Microsoft Store'dan kurulan sürümdür. Keykus oyunu açar, oynama süreni sayar ve dünyalarını gösterir; sürüm indirmez ya da değiştirmez.</p>
</div>`;

function paint() {
  const h = $('br-hero');
  if (h) h.innerHTML = hero();
  const w = $('br-worlds');
  if (w) w.innerHTML = worldCards();
  const count = document.querySelector('.br .st-h small');
  if (!count && S.bedrock.worlds?.length) document.querySelector('.br .st-h')?.insertAdjacentHTML('beforeend', `<small>${S.bedrock.worlds.length}</small>`);
}

async function refresh() {
  const [info, worlds] = await Promise.all([
    invoke('bedrock_info').catch(() => ({ installed: false, version: '', running: false })),
    invoke('bedrock_worlds').catch(() => []),
  ]);
  const fresh = !S.bedrock.worlds;
  S.bedrock.info = info;
  S.bedrock.worlds = worlds;
  if (S.view !== 'bedrock') return;
  paint();
  if (fresh) animateIn($('br-worlds'));
}

afterViews.bedrock = () => refresh();

actions.bedrockPlay = async () => {
  S.bedrock.starting = true;
  paint();
  try {
    await call('bedrock_play');
  } catch {
    S.bedrock.starting = false;
    paint();
  }
  // If the game never shows up, the button comes back.
  setTimeout(() => {
    if (S.bedrock.starting) {
      S.bedrock.starting = false;
      refresh();
    }
  }, 15000);
};

listen('bedrock-state', async ({ payload }) => {
  S.bedrock.starting = false;
  if (S.bedrock.info) S.bedrock.info.running = payload === 'running';
  if (payload === 'stopped') await reload();
  if (S.view === 'bedrock') refresh();
});

actions.bedrockStore = () => call('bedrock_open', { what: 'store', folder: null });
actions.bedrockFolder = ({ what }) => call('bedrock_open', { what, folder: null });
actions.bedrockWorld = ({ i }) => call('bedrock_open', { what: 'world', folder: S.bedrock.worlds[Number(i)].folder });
actions.bedrockImport = async () => {
  const n = await call('bedrock_import');
  if (n) toast(`${n} dosya Minecraft'a gönderildi, oyun içe aktaracak`);
};
