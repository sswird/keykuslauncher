// Servers hosted on this PC: the list, each server's page and the create sheet.
import {
  S, $, esc, icon, spinner, skeleton, toast, call, invoke, actions, views, afterViews, render, reload, go, listen, scene,
  animateIn, renderStatus, renderSide, openMenu, ask, askForm, timeAgo, sizeText, playTime, gb, memoryMax, selectedAccount, profileById, menuIcon, head, hydrateHeads,
} from './core.js';
import { setRow, setStack } from './prefs.js';
import { launch } from './run.js';
import { syncSliders } from './motion.js';

const KINDS = [
  ['vanilla', 'Vanilla', "Mojang'ın resmî sunucusu"],
  ['paper', 'Paper', 'Eklentiler, daha iyi performans'],
  ['purpur', 'Purpur', 'Paper, daha çok ayarla'],
  ['fabric', 'Fabric', 'Fabric modları'],
  ['quilt', 'Quilt', 'Quilt ve Fabric modları'],
  ['forge', 'Forge', 'Forge modları'],
  ['neoforge', 'NeoForge', 'NeoForge modları'],
];
const KIND_NAME = Object.fromEntries(KINDS.map(([k, n]) => [k, n]));
const PLUGINS = new Set(['paper', 'purpur']);
const MODDED = new Set(['fabric', 'quilt', 'forge', 'neoforge']);
/** States in which a server is busy and owns its files. */
const UP = new Set(['installing', 'starting', 'running', 'stopping']);
const LOG_MAX = 2000;
const QUICK = [
  ['time set day', 'Gündüz yap', 'sun'],
  ['weather clear', 'Havayı aç', 'sparkles'],
  ['save-all', 'Kaydet', 'save'],
  ['list', 'Kim var?', 'users'],
];
const MC_COLORS = {
  0: '#000000', 1: '#0000AA', 2: '#00AA00', 3: '#00AAAA', 4: '#AA0000', 5: '#AA00AA', 6: '#FFAA00', 7: '#AAAAAA',
  8: '#555555', 9: '#5555FF', a: '#55FF55', b: '#55FFFF', c: '#FF5555', d: '#FF55FF', e: '#FFFF55', f: '#FFFFFF',
};

S.hostLogs = {};
S.hostLoaders = {};
S.hostVersions = {};
S.hostHistory = {};
S.hostDraft = null;

const hostById = (id) => (S.data.hosted ?? []).find((h) => h.id === id) ?? null;
const statusOf = (id) => S.hosts[id] ?? { state: 'stopped', players: [] };
const isUp = (id) => UP.has(statusOf(id).state);
const pageHost = () => hostById(S.srv.id);
const kindLine = (h) => `${esc(h.version)} · ${KIND_NAME[h.kind] ?? esc(h.kind)}`;
const addressOf = (ip, port) => (port === 25565 ? ip : `${ip}:${port}`);

/** A Paper/Purpur server counts its players by plugin-free vanilla rules too, so one helper serves all. */
function stateText(h) {
  const s = statusOf(h.id);
  switch (s.state) {
    case 'installing': return s.total > 0 ? `Kuruluyor · %${Math.floor((100 * s.done) / s.total)}` : (s.stage || 'Kuruluyor');
    case 'starting': return s.stage && s.stage !== 'Sunucu açılıyor' ? s.stage : 'Açılıyor';
    case 'running': return s.players.length ? `Açık · ${s.players.length} oyuncu` : 'Açık';
    case 'stopping': return 'Kapanıyor';
    case 'crashed': return 'Çöktü';
    case 'failed': return h.installed ? 'Başlatılamadı' : 'Kurulamadı';
    default: return h.installed ? 'Kapalı' : 'Kurulmadı';
  }
}
const TONES = { running: 'on', starting: 'busy', installing: 'busy', stopping: 'busy', crashed: 'bad', failed: 'bad' };
const pill = (h) => `<span class="h-pill ${TONES[statusOf(h.id).state] ?? 'off'}"><i></i>${esc(stateText(h))}</span>`;

function controls(h) {
  const s = statusOf(h.id);
  switch (s.state) {
    case 'installing':
      return `<button class="icon-btn h-side" data-a="hostStop" data-id="${h.id}" title="Kurulumu iptal et" aria-label="Kurulumu iptal et">${icon('x', 17)}</button>
        <button class="play busy" disabled>${icon('loader-circle', 18, 'spin')} ${esc(stateText(h))}</button>`;
    case 'starting':
      return `<button class="icon-btn h-side" data-a="hostStop" data-id="${h.id}" title="Durdur" aria-label="Durdur">${icon('square', 16)}</button>
        <button class="play busy" disabled>${icon('loader-circle', 18, 'spin')} Açılıyor</button>`;
    case 'running':
      return `<button class="icon-btn h-side" data-a="hostRestart" data-id="${h.id}" title="Yeniden başlat" aria-label="Yeniden başlat">${icon('rotate-cw', 17)}</button>
        <button class="play live" data-a="hostStop" data-id="${h.id}"><i class="dot"></i> Durdur</button>`;
    case 'stopping':
      return `<button class="icon-btn h-side" data-a="hostKill" data-id="${h.id}" title="Zorla kapat" aria-label="Zorla kapat">${icon('zap', 17)}</button>
        <button class="play busy" disabled>${icon('loader-circle', 18, 'spin')} Kapanıyor</button>`;
    default:
      return h.installed
        ? `<button class="play" data-a="hostStart" data-id="${h.id}">${icon('power', 18)} Başlat</button>`
        : `<button class="play" data-a="hostInstall" data-id="${h.id}">${icon('download', 18)} Kur</button>`;
  }
}

function cardButton(h) {
  const s = statusOf(h.id).state;
  if (s === 'running') return `<button class="hc-btn live" data-a="hostStop" data-id="${h.id}" title="Durdur" aria-label="Durdur">${icon('square', 13)}</button>`;
  if (UP.has(s)) return `<span class="hc-btn busy">${icon('loader-circle', 15, 'spin')}</span>`;
  return h.installed
    ? `<button class="hc-btn" data-a="hostStart" data-id="${h.id}" title="Başlat" aria-label="Başlat">${icon('power', 15)}</button>`
    : `<button class="hc-btn" data-a="hostInstall" data-id="${h.id}" title="Kur" aria-label="Kur">${icon('download', 15)}</button>`;
}

function progressBar(h) {
  const s = statusOf(h.id);
  if (s.state !== 'installing' && !(s.state === 'starting' && s.total > 0)) return '';
  const known = s.total > 0;
  return `<div class="track hc-track"><div class="fill ${known ? '' : 'loose'}" style="${known ? `transform:scaleX(${Math.min(1, s.done / s.total)})` : ''}"></div></div>`;
}

// ---- List ------------------------------------------------------------------

function card(h) {
  return `<article class="hcard" data-a="hostOpen" data-id="${h.id}">
    ${scene({ id: h.id, version: h.version }, 320, 110)}
    <span class="kind-chip" data-kind="${h.kind}">${KIND_NAME[h.kind] ?? esc(h.kind)}</span>
    <button class="icon-btn hc-more" data-a="hostMenuAt" data-id="${h.id}" aria-label="Diğer" title="Diğer">${icon('ellipsis', 15)}</button>
    <div class="hc-body">
      <h3>${esc(h.name)}</h3>
      <p>Minecraft ${esc(h.version)}${h.runSeconds >= 60 ? ` · ${playTime(h.runSeconds)} açık kaldı` : ''}</p>
      <div class="hc-foot"><span id="hs-${h.id}">${pill(h)}</span><span class="grow"></span><span id="hb-${h.id}">${cardButton(h)}</span></div>
      <div id="hp-${h.id}">${progressBar(h)}</div>
    </div>
  </article>`;
}

const subline = () => {
  const list = S.data.hosted ?? [];
  const open = list.filter((h) => statusOf(h.id).state === 'running').length;
  return `${list.length} sunucu${open ? ` · ${open} açık` : ''}`;
};

views.servers = () => {
  const list = S.data.hosted ?? [];
  if (!list.length) {
    return `<div class="page wide">
      <div class="head"><h1>Sunucular</h1></div>
      <div class="p-empty h-empty">
        <h2>Kendi sunucunu aç</h2>
        <p>Sunucu bu bilgisayarda çalışır. Arkadaşların aynı ağdan ya da Radmin VPN, Hamachi gibi bir programla bağlanır.</p>
        <div class="p-start">
          <button class="p-choice" data-a="hostNew">${icon('server', 22)}<b>Yeni sunucu</b><small>Vanilla, Paper, Fabric, Forge, NeoForge</small></button>
          <button class="p-choice" data-a="hostFromProfile">${icon('layers', 22)}<b>Profilden sunucu</b><small>Modları ve dünyasıyla birlikte</small></button>
        </div>
      </div>
    </div>`;
  }
  return `<div class="page wide">
    <div class="head"><div class="grow"><h1>Sunucular</h1><p class="head-sub" id="hosts-sub">${subline()}</p></div>
      <button class="btn primary" data-a="hostNewMenu">${icon('plus', 16)} Yeni sunucu ${icon('chevron-down', 14)}</button></div>
    <div class="hcards">${list.map(card).join('')}<button class="hcard ghost" data-a="hostNewMenu"><span class="ghost-ic">${icon('plus', 22)}</span><b>Yeni sunucu</b><small>Boş ya da bir profilden</small></button></div>
  </div>`;
};

function hostItems(id) {
  const h = hostById(id);
  const up = isUp(id);
  return [
    { label: 'Aç', icon: 'server', on: () => actions.hostOpen({ id }) },
    ...(up ? [] : [{ label: h.installed ? 'Başlat' : 'Kur', icon: h.installed ? 'power' : 'download', on: () => (h.installed ? startHost(id) : actions.hostInstall({ id })) }]),
    { label: 'Klasörü aç', icon: 'folder-open', on: () => call('host_open', { id, what: 'root' }) },
    ...(up ? [] : [{ label: 'Sil', icon: 'trash-2', on: () => deleteHost(id) }]),
  ];
}

Object.assign(actions, {
  hostNew: () => openHostSheet(),
  hostFromProfile: (_, el) => pickProfile(el, (p) => openHostSheet(p)),
  hostNewMenu: (_, el) => openMenu(el, [
    { label: 'Yeni sunucu', icon: 'server', on: () => openHostSheet() },
    { label: 'Profilden sunucu', icon: 'layers', on: () => pickProfile(el, (p) => openHostSheet(p)) },
  ]),
  hostMenuAt: ({ id }, el) => openMenu(el, hostItems(id)),
  hostOpen: ({ id }) => {
    S.srv = { id, tab: S.srv.id === id ? S.srv.tab : 'console' };
    go('server');
  },
});

function pickProfile(el, then) {
  const list = S.data.profiles.filter((p) => p.version);
  if (!list.length) {
    toast('Önce bir profil oluştur', true);
    return;
  }
  openMenu(el, list.map((p) => ({ label: `${p.name} · ${p.version}`, ...menuIcon(p), on: () => then(p) })));
}

// ---- Server page ------------------------------------------------------------

const tabsFor = (h) => [
  ['console', 'Konsol'], ['players', 'Oyuncular'], ['settings', 'Ayarlar'], ['world', 'Dünya'],
  ...(h.kind !== 'vanilla' ? [['content', PLUGINS.has(h.kind) ? 'Eklentiler' : 'Modlar']] : []),
];

views.server = () => {
  const h = pageHost();
  if (!h) {
    S.view = 'servers';
    return views.servers();
  }
  if (!tabsFor(h).some(([k]) => k === S.srv.tab)) S.srv.tab = 'console';
  return `<section class="p-banner">
      <div class="p-art">${scene({ id: h.id, version: h.version }, 320, 100)}</div>
      <button class="back" data-a="nav" data-view="servers">${icon('arrow-left', 12)} Sunucular</button>
      <header class="p-head">
        <div class="tile xl h-glyph" data-kind="${h.kind}">${icon('server', 28)}</div>
        <div class="body">
          <h1>${esc(h.name)}</h1>
          <p class="h-line">${kindLine(h)} <span id="h-state">${pill(h)}</span></p>
        </div>
        <div class="h-ctl" id="h-ctl">${controls(h)}</div>
      </header>
    </section>
    <div class="page wide after-banner">
      <nav class="d-tabs page-tabs">${tabsFor(h).map(([k, v]) => `<button class="${S.srv.tab === k ? 'on' : ''}" data-a="hostTab" data-tab="${k}">${v}</button>`).join('')}</nav>
      <div id="h-body">${spinner()}</div>
    </div>`;
};

let tabSeq = 0;
async function loadHostTab(animate = true) {
  const seq = ++tabSeq;
  const h = pageHost();
  if (!h) return;
  const tab = S.srv.tab;
  const html = await TABS[tab](h).catch((e) => `<div class="empty">${icon('triangle-alert', 28)}${esc(e)}</div>`);
  const body = $('h-body');
  if (seq !== tabSeq || !body || S.view !== 'server') return;
  body.innerHTML = html;
  AFTER[tab]?.(h);
  hydrateHeads(body);
  syncSliders();
  if (animate) animateIn(body);
}
afterViews.server = () => loadHostTab();

actions.hostTab = ({ tab }) => {
  S.srv.tab = tab;
  render();
};

// ---- Console tab -------------------------------------------------------------

const levelOf = (line) => {
  if (line.startsWith('[Keykus]')) return 'k';
  if (line.startsWith('> ')) return 'cmd';
  if (/\/(ERROR|FATAL)\]|\b(ERROR|FATAL)\]|Exception|^\s+at |Caused by:/.test(line)) return 'err';
  if (/\/WARN\]|\bWARN\]/.test(line)) return 'warn';
  return '';
};

function fillLog() {
  const pre = $('h-log');
  if (!pre) return;
  const stick = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 48;
  const lines = S.hostLogs[S.srv.id] ?? [];
  pre.innerHTML = lines.length
    ? lines.map((l) => { const c = levelOf(l); return c ? `<span class="l-${c}">${esc(l)}</span>` : esc(l); }).join('\n')
    : '<span class="l-dim">Sunucu açılınca çıktısı burada görünür.</span>';
  if (stick) pre.scrollTop = pre.scrollHeight;
}

let flushTimer = null;
function scheduleLog() {
  if (flushTimer) return;
  flushTimer = setTimeout(() => {
    flushTimer = null;
    fillLog();
  }, 150);
}

const duration = (secs) => {
  if (secs < 60) return `${secs} sn`;
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return h ? `${h} sa ${m} dk` : `${m} dk`;
};
const memText = (mb) => (mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb} MB`);

function statsHtml(h) {
  const s = statusOf(h.id);
  const up = s.state === 'running';
  const usage = up ? S.srv.usage : null;
  return `<div><b>${esc(stateText(h))}</b><span>Durum</span></div>
    <div><b>${up ? `${s.players.length} / ${S.srv.maxPlayers ?? 20}` : '—'}</b><span>Oyuncu</span></div>
    <div><b id="h-uptime">${up && s.since ? duration(Math.max(0, Math.floor(Date.now() / 1000) - s.since)) : '—'}</b><span>Açık kalma</span></div>
    <div><b id="h-mem">${usage ? memText(usage.memoryMb) : '—'}</b><span>Bellek · en fazla ${gb(h.memoryMb)}</span></div>
    <div><b id="h-cpu">${usage ? `%${Math.round(usage.cpu)}` : '—'}</b><span>İşlemci</span></div>`;
}

function syncInput(h) {
  const input = $('h-cmd');
  if (!input) return;
  const live = ['running', 'starting'].includes(statusOf(h.id).state);
  input.disabled = !live;
  input.placeholder = live ? 'Komut yaz: say Merhaba, time set day, op OyuncuAdı' : 'Komut göndermek için sunucuyu başlat';
  document.querySelectorAll('[data-a="hostQuick"], #h-send').forEach((b) => { b.disabled = statusOf(h.id).state !== 'running'; });
}

let usageTimer = null;
function pollUsage() {
  if (usageTimer) return;
  const tick = async () => {
    const h = pageHost();
    if (!h || S.view !== 'server' || S.srv.tab !== 'console' || statusOf(h.id).state !== 'running') {
      clearInterval(usageTimer);
      usageTimer = null;
      S.srv.usage = null;
      return;
    }
    S.srv.usage = await invoke('host_usage', { id: h.id }).catch(() => null);
    const s = statusOf(h.id);
    if ($('h-mem')) $('h-mem').textContent = S.srv.usage ? memText(S.srv.usage.memoryMb) : '—';
    if ($('h-cpu')) $('h-cpu').textContent = S.srv.usage ? `%${Math.round(S.srv.usage.cpu)}` : '—';
    if ($('h-uptime') && s.since) $('h-uptime').textContent = duration(Math.max(0, Math.floor(Date.now() / 1000) - s.since));
  };
  usageTimer = setInterval(tick, 2000);
  tick();
}

const TABS = {};
const AFTER = {};

TABS.console = async (h) => {
  const [addr, lines, props] = await Promise.all([
    invoke('host_addresses', { id: h.id }),
    invoke('host_log', { id: h.id }),
    invoke('host_properties', { id: h.id }),
  ]);
  if (lines.length || !S.hostLogs[h.id]?.length) S.hostLogs[h.id] = lines;
  S.srv.addr = addr;
  S.srv.maxPlayers = Number(props.values['max-players'] ?? 20);
  const rows = [
    { label: 'Bu bilgisayardan', ip: 'localhost', kind: 'self' },
    ...addr.list.map((a) => ({ label: a.kind === 'vpn' ? a.label : `${a.label} · aynı ağ`, ip: a.ip, kind: a.kind })),
  ];
  const offline = props.values['online-mode'] === 'false';
  return `<div class="h-connect">
      <div class="h-addrs">${rows.map((r) => `<div class="h-addr ${r.kind}">
        <span class="h-addr-label">${icon(r.kind === 'vpn' ? 'shield-check' : r.kind === 'self' ? 'monitor' : 'wifi', 14)} ${esc(r.label)}</span>
        <code>${esc(addressOf(r.ip, addr.port))}</code>
        <button class="icon-btn" data-a="hostCopy" data-v="${esc(addressOf(r.ip, addr.port))}" title="Kopyala" aria-label="Adresi kopyala">${icon('copy', 14)}</button>
      </div>`).join('')}</div>
      <div class="h-connect-acts">
        <button class="btn" data-a="hostJoin">${icon('play', 15)} Oyna ve katıl</button>
        <button class="btn" data-a="hostAddToProfile">${icon('plus', 15)} Profilin sunucularına ekle</button>
      </div>
      <p class="h-hint">${icon('info', 14)} Aynı ağdakiler ya da Radmin VPN, Hamachi ile bağlananlar bu adreslerle girer. İnternetten açmak için modeminde ${addr.port} portunu yönlendir.${h.lastStarted ? '' : ' İlk açılışta Windows, Java için güvenlik duvarı izni sorabilir; izin ver.'}${offline && !h.lastStarted ? ' Offline hesaplar da girebilir.' : ''}</p>
    </div>
    <div class="stats h-stats" id="h-stats">${statsHtml(h)}</div>
    <div class="h-console">
      <pre id="h-log"></pre>
      <form class="h-cmd" data-form="hostCmd">
        ${icon('chevron-right', 15, 'h-prompt')}
        <input class="field" id="h-cmd" autocomplete="off" spellcheck="false" maxlength="1000" />
        <button class="btn primary" id="h-send" aria-label="Gönder" title="Gönder">${icon('send-horizontal', 15)}</button>
      </form>
      <div class="h-quick">${QUICK.map(([cmd, label, ic]) => `<button class="chip-btn" data-a="hostQuick" data-cmd="${esc(cmd)}">${icon(ic, 13)} ${label}</button>`).join('')}
        <button class="chip-btn" data-a="hostSayFill">${icon('flag', 13)} Duyuru yap</button>
        <button class="chip-btn push" data-a="hostOpenDir" data-what="logs">${icon('file-text', 13)} Kayıt dosyaları</button>
      </div>
    </div>`;
};

AFTER.console = (h) => {
  fillLog();
  const pre = $('h-log');
  if (pre) pre.scrollTop = pre.scrollHeight;
  syncInput(h);
  pollUsage();
};

async function sendCommand(line) {
  const h = pageHost();
  if (!h || !line.trim()) return;
  const history = (S.hostHistory[h.id] ??= []);
  if (history[history.length - 1] !== line) history.push(line);
  if (history.length > 50) history.shift();
  S.srv.historyAt = history.length;
  await call('host_command', { id: h.id, line });
}

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'hostCmd') return;
  e.preventDefault();
  const input = $('h-cmd');
  const line = input.value;
  input.value = '';
  await sendCommand(line);
});

document.addEventListener('keydown', (e) => {
  if (e.target.id !== 'h-cmd' || !['ArrowUp', 'ArrowDown'].includes(e.key)) return;
  const history = S.hostHistory[S.srv.id] ?? [];
  if (!history.length) return;
  e.preventDefault();
  const at = Math.max(0, Math.min(history.length, (S.srv.historyAt ?? history.length) + (e.key === 'ArrowUp' ? -1 : 1)));
  S.srv.historyAt = at;
  e.target.value = history[at] ?? '';
});

Object.assign(actions, {
  hostQuick: ({ cmd }) => sendCommand(cmd),
  hostSayFill: () => {
    const input = $('h-cmd');
    if (!input || input.disabled) return;
    input.value = 'say ';
    input.focus();
  },
  hostCopy: async ({ v }) => {
    await navigator.clipboard.writeText(v);
    toast('Kopyalandı');
  },
  hostJoin: (_, el) => {
    const h = pageHost();
    const port = S.srv.addr?.port ?? 25565;
    const fits = (p) => p.version === h.version && (MODDED.has(h.kind) ? p.loader === h.kind : true);
    const preferred = profileById(h.profileId);
    const choices = [...new Set([preferred, ...S.data.profiles.filter(fits)].filter((p) => p && fits(p)))];
    if (!choices.length) {
      toast(`Bu sunucuya girmek için ${h.version}${MODDED.has(h.kind) ? ` ${KIND_NAME[h.kind]}` : ''} bir profil gerekiyor`, true);
      return;
    }
    const join = (p) => launch(p, { quick: { server: addressOf('localhost', port) } });
    if (choices.length === 1) {
      join(choices[0]);
      return;
    }
    openMenu(el, choices.map((p) => ({ label: p.name, ...menuIcon(p), on: () => join(p) })));
  },
  hostAddToProfile: (_, el) => pickProfile(el, async (p) => {
    await call('host_add_to_profile', { id: S.srv.id, profileId: p.id });
    toast(`${p.name} profilinin sunucu listesine eklendi`);
  }),
  hostOpenDir: ({ what }) => call('host_open', { id: S.srv.id, what }),
});

// ---- Lifecycle ----------------------------------------------------------------

async function startHost(id) {
  try {
    await invoke('host_start', { id });
  } catch (e) {
    if (String(e) !== 'eula') {
      toast(String(e), true);
      return;
    }
    const answer = await ask({
      iconName: 'file-text', tone: 'info', title: "Minecraft EULA'sı",
      body: 'Sunucu açmak için Mojang\'ın <a href="https://aka.ms/MinecraftEULA">son kullanıcı sözleşmesini</a> kabul etmen gerekiyor.',
      buttons: [{ label: 'Vazgeç', value: 'cancel' }, { label: 'Kabul ediyorum', value: 'ok', primary: true }],
    });
    if (answer !== 'ok') return;
    await call('host_eula', { id });
    await call('host_start', { id });
  }
}

async function deleteHost(id) {
  const h = hostById(id);
  const answer = await ask({
    iconName: 'trash-2', tone: 'danger', title: `${h.name} silinsin mi?`,
    body: 'Sunucunun dünyası, yedekleri, modları ve bütün dosyaları silinir. Bu geri alınamaz.',
    buttons: [{ label: 'Vazgeç', value: 'cancel' }, { label: 'Sunucuyu sil', value: 'delete', primary: true }],
  });
  if (answer !== 'delete') return;
  await call('host_delete', { id });
  delete S.hosts[id];
  await reload();
  toast(`${h.name} silindi`);
  go('servers');
}

Object.assign(actions, {
  hostStart: ({ id }) => startHost(id),
  hostStop: ({ id }) => invoke('host_stop', { id }),
  hostRestart: ({ id }) => call('host_restart', { id }),
  hostInstall: ({ id }) => call('host_install', { id }),
  hostKill: async ({ id }) => {
    const answer = await ask({
      iconName: 'zap', title: 'Zorla kapatılsın mı?',
      body: 'Sunucu kaydetmeden kapanır; son birkaç dakikadaki değişiklikler kaybolabilir.',
      buttons: [{ label: 'Bekle', value: 'cancel' }, { label: 'Zorla kapat', value: 'kill', primary: true }],
    });
    if (answer === 'kill') invoke('host_kill', { id });
  },
});

// ---- Players tab ---------------------------------------------------------------

const LIST_LABELS = { ops: 'Yöneticilikten çıkar', whitelist: 'Listeden çıkar', banned: 'Yasağı kaldır' };

TABS.players = async (h) => {
  const p = await invoke('host_people', { id: h.id });
  S.srv.people = p;
  const s = statusOf(h.id);
  const running = s.state === 'running';
  const isOp = (name) => p.ops.some((o) => o.name.toLowerCase() === name.toLowerCase());
  const person = (x, list) => `<div class="row">
      ${head(null, 30)}
      <div class="body"><div class="title">${esc(x.name)}</div><div class="sub">${esc(x.uuid)}${x.reason ? ` · ${esc(x.reason)}` : ''}</div></div>
      <div class="acts"><button class="icon-btn" data-a="hostPerson" data-list="${list}" data-add="0" data-name="${esc(x.name)}" title="${LIST_LABELS[list]}" aria-label="${LIST_LABELS[list]}">${icon('x', 15)}</button></div>
    </div>`;
  const online = s.players.map((n) => `<div class="row">
      ${head(null, 30)}
      <div class="body"><div class="title">${esc(n)}</div><div class="sub">${isOp(n) ? 'Yönetici' : 'Oyuncu'}</div></div>
      <div class="acts h-person-acts">
        <button class="btn small" data-a="hostPerson" data-list="ops" data-add="${isOp(n) ? 0 : 1}" data-name="${esc(n)}">${icon('crown', 14)} ${isOp(n) ? 'Yöneticilikten çıkar' : 'Yönetici yap'}</button>
        <button class="btn small" data-a="hostKick" data-name="${esc(n)}">${icon('user-x', 14)} At</button>
        <button class="btn small" data-a="hostPerson" data-list="banned" data-add="1" data-name="${esc(n)}">${icon('ban', 14)} Yasakla</button>
      </div>
    </div>`).join('');
  const add = (list) => `<form class="inline h-add" data-form="hostPerson" data-list="${list}">
      <input class="field" name="name" placeholder="Oyuncu adı" maxlength="17" autocomplete="off" spellcheck="false" />
      <button class="btn">${icon('user-plus', 15)} Ekle</button>
    </form>`;
  const rows = (list, key, empty) => (list.length ? `<div class="list">${list.map((x) => person(x, key)).join('')}</div>` : `<p class="h-none">${empty}</p>`);
  return `${p.onlineMode ? '' : `<div class="notice">${icon('shield', 16)}<span class="grow">Lisans kontrolü kapalı: offline hesaplar da girebilir ama herkes istediği adı kullanabilir. Beyaz listeyi açman iyi olur.</span></div>`}
    ${!running && p.onlineMode ? `<p class="h-hint">${icon('info', 14)} Sunucu kapalıyken eklediğin lisanslı oyuncular Mojang'dan bulunur.</p>` : ''}
    <h3 class="section first">Şu an oyunda${running ? ` <small>${s.players.length}</small>` : ''}</h3>
    ${running ? (online ? `<div class="list">${online}</div>` : `<p class="h-none">Şu an kimse yok.</p>`) : `<p class="h-none">Sunucu kapalı.</p>`}
    <h3 class="section">Yöneticiler <small>${p.ops.length || ''}</small></h3>
    <p class="h-hint">Yöneticiler oyunda komut kullanabilir.</p>
    ${add('ops')}${rows(p.ops, 'ops', 'Henüz yönetici yok.')}
    <h3 class="section h-section-switch">Beyaz liste <button class="switch ${p.whitelistOn ? 'on' : ''}" data-a="hostWhitelist" role="switch" aria-checked="${p.whitelistOn}" aria-label="Beyaz liste"></button></h3>
    <p class="h-hint">${p.whitelistOn ? 'Açık: sadece listedekiler girebilir.' : 'Kapalı: herkes girebilir. Açınca sadece listedekiler girer.'}</p>
    ${add('whitelist')}${rows(p.whitelist, 'whitelist', 'Liste boş.')}
    <h3 class="section">Yasaklılar <small>${p.banned.length || ''}</small></h3>
    ${add('banned')}${rows(p.banned, 'banned', 'Yasaklı kimse yok.')}`;
};

const refreshSoon = () => setTimeout(() => { if (S.view === 'server' && S.srv.tab === 'players') loadHostTab(false); }, 700);

async function personChange(list, add, name) {
  await call('host_person', { id: S.srv.id, list, add, name });
  refreshSoon();
}

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'hostPerson') return;
  e.preventDefault();
  const input = e.target.elements.name;
  const name = input.value.trim();
  if (!name) return;
  const button = e.target.querySelector('button');
  button.disabled = true;
  try {
    await personChange(e.target.dataset.list, true, name);
    input.value = '';
  } finally {
    button.disabled = false;
  }
});

Object.assign(actions, {
  hostPerson: ({ list, add, name }) => personChange(list, add === '1', name),
  hostKick: async ({ name }) => {
    await call('host_kick', { id: S.srv.id, name });
    refreshSoon();
  },
  hostWhitelist: async (_, el) => {
    const on = !el.classList.contains('on');
    await call('host_properties_write', { id: S.srv.id, changes: { 'white-list': String(on) } });
    if (statusOf(S.srv.id).state === 'running') await call('host_command', { id: S.srv.id, line: `whitelist ${on ? 'on' : 'off'}` });
    loadHostTab(false);
  },
});

// ---- Settings tab ----------------------------------------------------------------

/** The server list's MOTD look: § colour and style codes, two lines at most. */
function motdHtml(text) {
  let out = '';
  let color = MC_COLORS[7];
  let styles = [];
  const open = () => `<span style="color:${color}" class="${styles.join(' ')}">`;
  out += open();
  for (let i = 0; i < text.length; i += 1) {
    const c = text[i];
    if (c === '§' && i + 1 < text.length) {
      const code = text[i + 1].toLowerCase();
      i += 1;
      if (MC_COLORS[code]) { color = MC_COLORS[code]; styles = []; }
      else if (code === 'r') { color = MC_COLORS[7]; styles = []; }
      else if (code === 'l') styles.push('mb');
      else if (code === 'o') styles.push('mi');
      else if (code === 'n') styles.push('mu');
      else if (code === 'm') styles.push('ms');
      else continue;
      out += `</span>${open()}`;
      continue;
    }
    out += c === '\n' ? '<br />' : esc(c);
  }
  return `${out}</span>`;
}

TABS.settings = async (h) => {
  const props = await invoke('host_properties', { id: h.id });
  S.srv.props = props.values;
  const v = (k, d) => props.values[k] ?? d;
  const up = isUp(h.id);
  const toggle = (key, label, def, hint = '') => {
    const on = v(key, String(def)) === 'true';
    return setRow(label, hint, `<button class="switch ${on ? 'on' : ''}" data-a="hostPropToggle" data-k="${key}" role="switch" aria-checked="${on}" aria-label="${label}"></button>`);
  };
  const seg = (key, label, options, def) => setRow(label, '', `<div class="seg small">${options.map(([val, l]) => `<button class="${v(key, def) === val ? 'on' : ''}" data-a="hostPropSeg" data-k="${key}" data-v="${val}">${l}</button>`).join('')}</div>`);
  const number = (key, label, min, max, def, hint = '') => setRow(label, hint, `<input class="field slim h-num" type="number" data-hnum="${key}" min="${min}" max="${max}" value="${esc(v(key, def))}" aria-label="${label}" />`);
  const range = (key, label, min, max, def, hint = '') => setRow(label, hint, `<div class="range-ctl">
      <input type="range" data-hrange="${key}" min="${min}" max="${max}" step="1" value="${Number(v(key, def)) || def}" aria-label="${label}" />
      <span class="value wide" id="hv-${key}">${Number(v(key, def)) || def} chunk</span></div>`);
  const simulation = !/^1\.([0-9]|1[0-7])(\.|$)/.test(h.version);
  return `${up ? `<div class="notice">${icon('info', 16)}<span class="grow">Sunucu açık: değişiklikler yeniden başlatınca geçerli olur.</span><button class="btn push" data-a="hostRestart" data-id="${h.id}">${icon('rotate-cw', 15)} Yeniden başlat</button></div>` : ''}
    <div class="toolbar"><span class="sub" id="h-saved"></span></div>
    <div class="opt h-opt">
      <h3 class="section first">Genel</h3>
      ${setRow('Sunucu adı', "Launcher'da görünen ad", `<input class="field slim h-wide" id="hs-name" value="${esc(h.name)}" maxlength="40" spellcheck="false" />`)}
      ${setRow('Minecraft sürümü', `${esc(h.version)} · ${KIND_NAME[h.kind] ?? esc(h.kind)}${h.loaderVersion ? ` ${esc(h.loaderVersion)}` : ''}`, `<button class="btn" data-a="hostUpgrade" ${up ? 'disabled' : ''}>${icon('circle-arrow-up', 15)} Sürümü yükselt</button>`)}
      ${setStack('Açıklama (MOTD)', 'Sunucu listesinde adın altında görünür. Renk için kutulara tıkla.', `<textarea class="field h-motd" id="hs-motd" rows="2" maxlength="160" spellcheck="false">${esc(v('motd', ''))}</textarea>
        <div class="h-swatches">${Object.entries(MC_COLORS).map(([k, c]) => `<button type="button" style="background:${c}" data-a="hostMotdCode" data-code="${k}" title="§${k}" aria-label="Renk ${k}"></button>`).join('')}<button type="button" class="h-sw-b" data-a="hostMotdCode" data-code="l" title="Kalın">B</button><button type="button" class="h-sw-i" data-a="hostMotdCode" data-code="o" title="Eğik">I</button></div>
        <div class="h-motd-prev" id="hs-motd-prev">${motdHtml(v('motd', ''))}</div>`)}
      ${number('server-port', 'Port', 1, 65535, 25565, 'Varsayılan 25565. Değiştirirsen adresin sonuna :port yazılır.')}
      ${number('max-players', 'Oyuncu sınırı', 1, 1000, 20)}
      <h3 class="section">Oyun</h3>
      ${seg('gamemode', 'Oyun modu', [['survival', 'Hayatta kalma'], ['creative', 'Yaratıcı'], ['adventure', 'Macera'], ['spectator', 'İzleyici']], 'survival')}
      ${seg('difficulty', 'Zorluk', [['peaceful', 'Barışçıl'], ['easy', 'Kolay'], ['normal', 'Normal'], ['hard', 'Zor']], 'easy')}
      ${toggle('hardcore', 'Hardcore', false, 'Ölen oyuncu izleyici olur.')}
      ${toggle('pvp', 'PvP', true, 'Oyuncular birbirine vurabilir.')}
      ${toggle('allow-flight', 'Uçmaya izin ver', false, 'Bazı modlar için gerekir; kapalıyken uçan oyuncu atılır.')}
      ${toggle('allow-nether', 'Nether', true)}
      ${toggle('enable-command-block', 'Komut blokları', false)}
      ${range('view-distance', 'Görüş mesafesi', 2, 32, 10, 'Yüksek değerler sunucuyu yorar.')}
      ${simulation ? range('simulation-distance', 'Simülasyon mesafesi', 2, 32, 10, 'Mob ve bitkilerin uzakta da yaşamaya devam ettiği mesafe.') : ''}
      ${number('spawn-protection', 'Doğum noktası koruması', 0, 1000, 16, 'Yönetici olmayanların blok kıramadığı yarıçap. 0 kapatır.')}
      <h3 class="section">Güvenlik</h3>
      ${toggle('online-mode', 'Lisans kontrolü', true, 'Açıkken sadece Microsoft hesaplı (lisanslı) oyuncular girer. Kapalıyken offline hesaplar da girer.')}
      ${toggle('white-list', 'Beyaz liste', false, 'Sadece Oyuncular sekmesindeki listedekiler girebilir.')}
      <h3 class="section">Çalıştırma</h3>
      ${setStack('Bellek', 'Sunucunun kullanabileceği en fazla bellek. Modlu sunucular için 4 GB ve üstü iyi olur.', `<input type="range" id="hs-mem" min="1024" max="${memoryMax()}" step="512" value="${h.memoryMb}" aria-label="Bellek" />`, `<span class="value" id="hs-mem-val">${gb(h.memoryMb)}</span>`)}
      ${setRow('Çökünce yeniden başlat', '10 dakikada en fazla üç kez dener.', `<button class="switch ${h.autoRestart ? 'on' : ''}" data-a="hostAutoRestart" role="switch" aria-checked="${h.autoRestart}" aria-label="Çökünce yeniden başlat"></button>`)}
      ${setRow('Java', 'Boş bırakırsan bu sürüm için gereken Java kendiliğinden iner.', `<input class="field slim h-wide" id="hs-java" value="${esc(h.javaPath)}" placeholder="Otomatik" spellcheck="false" />`)}
      ${setRow('JVM argümanları', 'Boş bırakırsan önerilen ayarlar kullanılır.', `<input class="field slim h-wide" id="hs-jvm" value="${esc(h.jvmArgs)}" placeholder="Önerilen" spellcheck="false" />`)}
      <h3 class="section">Bakım</h3>
      <div class="toolbar h-maint">
        <button class="btn" data-a="hostOpenDir" data-what="root">${icon('folder-open', 15)} Sunucu klasörü</button>
        <button class="btn" data-a="hostOpenDir" data-what="logs">${icon('file-text', 15)} Kayıtlar</button>
        <button class="btn" data-a="hostReinstall" ${up ? 'disabled' : ''}>${icon('wrench', 15)} Dosyaları onar</button>
        <button class="btn danger push" data-a="hostDelete" ${up ? 'disabled' : ''}>${icon('trash-2', 15)} Sunucuyu sil</button>
      </div>
    </div>`;
};

let savedTimer = 0;
function saved() {
  const el = $('h-saved');
  if (!el) return;
  el.textContent = 'Kaydedildi';
  clearTimeout(savedTimer);
  savedTimer = setTimeout(() => { if ($('h-saved')) $('h-saved').textContent = ''; }, 1600);
}

async function writeProp(key, value) {
  await call('host_properties_write', { id: S.srv.id, changes: { [key]: value } });
  S.srv.props = { ...S.srv.props, [key]: value };
  saved();
}

async function saveHost(patch) {
  const h = pageHost();
  const settings = { name: h.name, memoryMb: h.memoryMb, javaPath: h.javaPath, jvmArgs: h.jvmArgs, autoRestart: h.autoRestart, ...patch };
  const updated = await call('host_save', { id: h.id, settings });
  Object.assign(h, updated);
  saved();
  return updated;
}

Object.assign(actions, {
  hostPropToggle: async ({ k }, el) => {
    const on = !el.classList.contains('on');
    el.classList.toggle('on', on);
    el.setAttribute('aria-checked', String(on));
    try {
      await writeProp(k, String(on));
    } catch {
      el.classList.toggle('on', !on);
    }
  },
  hostPropSeg: async ({ k, v }, el) => {
    el.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === el));
    await writeProp(k, v);
  },
  hostAutoRestart: async (_, el) => {
    const on = !el.classList.contains('on');
    el.classList.toggle('on', on);
    await saveHost({ autoRestart: on });
  },
  hostMotdCode: ({ code }) => {
    const area = $('hs-motd');
    if (!area) return;
    const at = area.selectionStart ?? area.value.length;
    area.value = `${area.value.slice(0, at)}§${code}${area.value.slice(area.selectionEnd ?? at)}`.slice(0, 160);
    area.focus();
    area.setSelectionRange(at + 2, at + 2);
    $('hs-motd-prev').innerHTML = motdHtml(area.value);
    writeProp('motd', area.value);
  },
  hostUpgrade: async (_, el) => {
    const h = pageHost();
    if (PLUGINS.has(h.kind) && S.hostVersions[h.kind] === undefined) S.hostVersions[h.kind] = await invoke('host_versions', { kind: h.kind }).catch(() => []);
    const supported = S.hostVersions[h.kind];
    const newer = releases().filter((v) => isNewer(v, h.version) && (!PLUGINS.has(h.kind) || supported?.includes(v))).slice(0, 10);
    if (!newer.length) {
      toast('Bu sunucu zaten en yeni sürümde');
      return;
    }
    openMenu(el, newer.map((v) => ({
      label: `Minecraft ${v}`, icon: 'circle-arrow-up',
      on: async () => {
        const answer = await ask({
          iconName: 'circle-arrow-up', tone: 'info', title: `${v} sürümüne yükseltilsin mi?`,
          body: `Önce dünya yedeklenir. Dünya yeni sürümde açılınca eski sürüme dönülemez.${MODDED.has(h.kind) || PLUGINS.has(h.kind) ? ` ${PLUGINS.has(h.kind) ? 'Eklentilerin' : 'Modların'} ${esc(v)} ile uyumlu olduğundan emin ol.` : ''}`,
          buttons: [{ label: 'Vazgeç', value: 'cancel' }, { label: 'Yükselt', value: 'ok', primary: true }],
        });
        if (answer !== 'ok') return;
        await call('host_upgrade', { id: h.id, version: v });
        await reload();
        S.srv.tab = 'console';
        render();
      },
    })));
  },
  hostReinstall: async () => {
    await call('host_install', { id: S.srv.id });
    S.srv.tab = 'console';
    render();
  },
  hostDelete: () => deleteHost(S.srv.id),
});

document.addEventListener('input', (e) => {
  const t = e.target;
  if (t.id === 'hs-motd') $('hs-motd-prev').innerHTML = motdHtml(t.value);
  else if (t.id === 'hs-mem') $('hs-mem-val').textContent = gb(Number(t.value));
  else if (t.dataset?.hrange) $(`hv-${t.dataset.hrange}`).textContent = `${t.value} chunk`;
});

document.addEventListener('change', async (e) => {
  const t = e.target;
  if (S.view !== 'server') return;
  try {
    if (t.id === 'hs-motd') await writeProp('motd', t.value);
    else if (t.dataset?.hnum) await writeProp(t.dataset.hnum, t.value);
    else if (t.dataset?.hrange) await writeProp(t.dataset.hrange, t.value);
    else if (t.id === 'hs-name' && t.value.trim()) {
      await saveHost({ name: t.value.trim() });
      render();
    } else if (t.id === 'hs-mem') await saveHost({ memoryMb: Number(t.value) });
    else if (t.id === 'hs-java') await saveHost({ javaPath: t.value.trim() });
    else if (t.id === 'hs-jvm') await saveHost({ jvmArgs: t.value.trim() });
  } catch {
    // call() already explained it; put the field back to what's saved.
    if (t.dataset?.hnum) t.value = S.srv.props?.[t.dataset.hnum] ?? '';
  }
});

// ---- World tab ------------------------------------------------------------------

const dateTime = (secs) => new Date(secs * 1000).toLocaleString('tr-TR', { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });

TABS.world = async (h) => {
  const w = await invoke('host_world', { id: h.id });
  S.srv.world = w;
  const up = isUp(h.id);
  const busy = up && statusOf(h.id).state !== 'running';
  const world = w.world;
  const facts = world ? [world.mode, world.hardcore ? 'Hardcore' : null, world.version, timeAgo(world.lastPlayed), sizeText(w.size)].filter(Boolean).join(' · ') : '';
  const backups = w.backups.map((b) => `<div class="row">
      <div class="tile">${icon('archive', 18)}</div>
      <div class="body"><div class="title">${dateTime(b.created)}</div><div class="sub">${timeAgo(b.created)} · ${sizeText(b.size)}</div></div>
      <div class="acts">
        <button class="icon-btn" data-a="hostRestore" data-file="${esc(b.file)}" title="Geri yükle" aria-label="Geri yükle" ${up ? 'disabled' : ''}>${icon('archive-restore', 16)}</button>
        <button class="icon-btn" data-a="hostBackupDelete" data-file="${esc(b.file)}" data-arm title="Sil" aria-label="Yedeği sil">${icon('trash-2', 16)}</button>
      </div>
    </div>`).join('');
  return `<div class="h-world">
      ${world?.icon ? `<img class="tile xl" src="${world.icon}" alt="" />` : `<div class="tile xl">${icon('earth', 26)}</div>`}
      <div class="body">
        <h3>${world ? esc(world.name) : 'Henüz dünya yok'}</h3>
        <p>${world ? esc(facts) : 'Sunucu ilk açıldığında dünyayı oluşturur. İstersen bir profilindeki dünyayı getirebilirsin.'}</p>
        ${world?.seed ? `<p class="h-seed">Seed <code>${esc(world.seed)}</code><button class="icon-btn" data-a="hostCopy" data-v="${esc(world.seed)}" title="Kopyala" aria-label="Seed'i kopyala">${icon('copy', 13)}</button></p>` : ''}
      </div>
    </div>
    <div class="toolbar">
      ${world ? `<button class="btn primary" data-a="hostBackup" ${busy ? 'disabled' : ''}>${icon('archive', 15)} Yedekle</button>` : ''}
      <button class="btn" data-a="hostWorldImport" ${up ? 'disabled' : ''}>${icon('file-up', 15)} Profilden dünya getir</button>
      ${world ? `<button class="btn" data-a="hostWorldToProfile" ${busy ? 'disabled' : ''}>${icon('copy', 15)} Profile kopyala</button>` : ''}
      ${world ? `<button class="btn" data-a="hostOpenDir" data-what="world">${icon('folder-open', 15)} Klasör</button>` : ''}
      ${world ? `<button class="btn danger push" data-a="hostWorldReset" ${up ? 'disabled' : ''}>${icon('rotate-ccw', 15)} Yeni dünya</button>` : ''}
    </div>
    ${up ? `<p class="h-hint">${icon('info', 14)} Sunucu açıkken de yedek alabilirsin; dünyayı değiştirmek için önce durdur.</p>` : ''}
    <h3 class="section">Yedekler <small>${w.backups.length || ''}</small></h3>
    ${backups ? `<div class="list">${backups}</div>` : `<p class="h-none">Henüz yedek yok. Dünyayı değiştirmeden önce launcher kendiliğinden de yedek alır.</p>`}`;
};

const reloadWorld = () => { if (S.view === 'server' && S.srv.tab === 'world') loadHostTab(false); };

Object.assign(actions, {
  hostBackup: async (_, el) => {
    el.disabled = true;
    el.innerHTML = `${icon('loader-circle', 15, 'spin')} Yedekleniyor`;
    try {
      const b = await call('host_world_backup', { id: S.srv.id });
      toast(`Yedek alındı · ${sizeText(b.size)}`);
    } finally {
      reloadWorld();
    }
  },
  hostRestore: async ({ file }) => {
    const answer = await ask({
      iconName: 'archive-restore', tone: 'info', title: 'Yedek geri yüklensin mi?',
      body: 'Şu anki dünya önce yedeklenir, sonra yerine bu yedek konur.',
      buttons: [{ label: 'Vazgeç', value: 'cancel' }, { label: 'Geri yükle', value: 'ok', primary: true }],
    });
    if (answer !== 'ok') return;
    await call('host_world_restore', { id: S.srv.id, file });
    toast('Yedek geri yüklendi');
    reloadWorld();
  },
  hostBackupDelete: async ({ file }) => {
    await call('host_backup_delete', { id: S.srv.id, file });
    reloadWorld();
  },
  hostWorldReset: async () => {
    const values = await askForm({
      iconName: 'rotate-ccw', title: 'Yeni dünya', okLabel: 'Yeni dünya oluştur',
      fields: [{ name: 'seed', label: 'Seed (boş bırakırsan rastgele)', value: '', max: 64, placeholder: 'Rastgele' }],
    });
    if (!values) return;
    await call('host_world_reset', { id: S.srv.id, seed: values.seed.trim() });
    toast('Şu anki dünya yedeklendi. Yeni dünya sunucu açılınca oluşacak.');
    reloadWorld();
  },
  hostWorldImport: (_, el) => pickProfile(el, async (p) => {
    const list = await call('worlds_list', { profileId: p.id });
    if (!list.length) {
      toast(`${p.name} profilinde dünya yok`, true);
      return;
    }
    openMenu(el, list.map((w) => ({
      label: w.name, icon: 'earth',
      on: async () => {
        await call('host_world_import', { id: S.srv.id, profileId: p.id, folder: w.folder });
        toast(`${w.name} artık sunucunun dünyası`);
        reloadWorld();
      },
    })));
  }),
  hostWorldToProfile: (_, el) => pickProfile(el, async (p) => {
    const folder = await call('host_world_to_profile', { id: S.srv.id, profileId: p.id });
    toast(`${p.name} profiline kopyalandı: ${folder}`);
  }),
});

// ---- Mods and plugins tab -------------------------------------------------------

const nounOf = (h) => (PLUGINS.has(h.kind) ? 'eklenti' : 'mod');

function installedRows(list, h) {
  const up = isUp(h.id);
  if (!list.length) {
    return `<div class="empty">${icon(PLUGINS.has(h.kind) ? 'plug' : 'puzzle', 28)}Henüz ${nounOf(h)} yok.<br />Keşfet'ten kurabilir ya da .jar dosyasını buraya sürükleyebilirsin.</div>`;
  }
  return `${up ? `<p class="h-hint">${icon('info', 14)} Açmak, kapatmak ya da silmek için önce sunucuyu durdur.</p>` : ''}
    <div class="list">${list.map((m) => `<div class="row ${m.enabled ? '' : 'off'}">
      ${m.icon ? `<img class="tile" src="${esc(m.icon)}" alt="" loading="lazy" />` : `<div class="tile">${icon(PLUGINS.has(h.kind) ? 'plug' : 'puzzle', 18)}</div>`}
      <div class="body"><div class="title">${esc(m.name)}</div><div class="sub">${[m.version, m.file].filter(Boolean).map(esc).join(' · ')}</div></div>
      <div class="acts">
        <button class="switch ${m.enabled ? 'on' : ''}" data-a="hostContentToggle" data-file="${esc(m.file)}" role="switch" aria-checked="${m.enabled}" aria-label="${esc(m.name)}" ${up ? 'disabled' : ''}></button>
        <button class="icon-btn" data-a="hostContentRemove" data-file="${esc(m.file)}" data-arm title="Sil" aria-label="Sil" ${up ? 'disabled' : ''}>${icon('trash-2', 15)}</button>
      </div>
    </div>`).join('')}</div>`;
}

TABS.content = async (h) => {
  const list = await invoke('host_content', { id: h.id });
  S.srv.content = list;
  const view = S.srv.contentView ?? 'installed';
  return `<div class="toolbar">
      <div class="seg">
        <button class="${view === 'installed' ? 'on' : ''}" data-a="hostContentView" data-v="installed">Kurulu ${list.length ? `<small>${list.length}</small>` : ''}</button>
        <button class="${view === 'browse' ? 'on' : ''}" data-a="hostContentView" data-v="browse">Keşfet</button>
      </div>
      <button class="btn push" data-a="hostContentAdd">${icon('file-plus-2', 15)} Dosya ekle</button>
      <button class="btn" data-a="hostOpenDir" data-what="content">${icon('folder-open', 15)} Klasör</button>
    </div>
    ${view === 'installed' ? installedRows(list, h) : `<div class="search">${icon('search', 16)}<input class="field" id="hc-q" placeholder="Modrinth'te ${nounOf(h)} ara" value="${esc(S.srv.q ?? '')}" spellcheck="false" autocomplete="off" /></div>
      <p class="h-hint">${icon('info', 14)} ${PLUGINS.has(h.kind) ? `${KIND_NAME[h.kind]} ve Bukkit eklentileri` : 'Sunucuda çalışan modlar'} gösteriliyor, ${esc(h.version)} sürümüne göre.</p>
      <div id="hc-results">${skeleton(5)}</div>`}`;
};

AFTER.content = () => {
  if ((S.srv.contentView ?? 'installed') === 'browse') searchContent(false);
};

let searchTimer = 0;
async function searchContent(more) {
  const id = S.srv.id;
  const query = S.srv.q ?? '';
  const offset = more ? (S.srv.hits?.length ?? 0) : 0;
  const res = await invoke('host_content_search', { id, query, offset }).catch((e) => ({ hits: [], hasMore: false, notices: [String(e)] }));
  if (S.srv.id !== id || (S.srv.q ?? '') !== query || !$('hc-results')) return;
  S.srv.hits = more ? [...(S.srv.hits ?? []), ...res.hits] : res.hits;
  const rows = S.srv.hits.map((hit) => `<div class="row">
      ${hit.icon ? `<img class="tile" src="${esc(hit.icon)}" alt="" loading="lazy" />` : `<div class="tile">${icon('puzzle', 18)}</div>`}
      <div class="body"><div class="title">${esc(hit.title)} <span class="sub dim">${esc(hit.author)}</span></div><div class="sub">${esc(hit.description)}</div></div>
      <span class="sub dim h-dl">${icon('download', 13)} ${new Intl.NumberFormat('tr-TR', { notation: 'compact' }).format(hit.downloads)}</span>
      ${hit.installed ? `<span class="tag">${icon('check', 13)} Kurulu</span>` : `<button class="btn small" data-a="hostContentInstall" data-project="${esc(hit.id)}" data-title="${esc(hit.title)}">${icon('download', 14)} Kur</button>`}
    </div>`).join('');
  $('hc-results').innerHTML = (res.notices?.length ? `<div class="notice">${icon('triangle-alert', 16)}<span class="grow">${esc(res.notices.join(' '))}</span></div>` : '')
    + (rows ? `<div class="list">${rows}</div>` : `<div class="empty">${icon('search', 26)}Sonuç yok.</div>`)
    + (res.hasMore ? '<div class="h-more"><button class="btn" data-a="hostContentMore">Daha fazla</button></div>' : '');
}

document.addEventListener('input', (e) => {
  if (e.target.id !== 'hc-q') return;
  S.srv.q = e.target.value;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => searchContent(false), 300);
});

const reloadContent = () => { if (S.view === 'server' && S.srv.tab === 'content') loadHostTab(false); };

Object.assign(actions, {
  hostContentView: ({ v }) => {
    S.srv.contentView = v;
    loadHostTab(false);
  },
  hostContentMore: (_, el) => {
    el.disabled = true;
    searchContent(true);
  },
  hostContentInstall: async ({ project, title }, el) => {
    el.disabled = true;
    el.innerHTML = `${icon('loader-circle', 14, 'spin')} Kuruluyor`;
    try {
      const res = await call('host_content_install', { id: S.srv.id, project });
      toast(`${title} kuruldu${res.files.length > 1 ? ` (${res.files.length - 1} gerekli dosyayla)` : ''}`);
      res.warnings.forEach((w) => toast(w, true));
      el.outerHTML = `<span class="tag">${icon('check', 13)} Kurulu</span>`;
      S.srv.content = await invoke('host_content', { id: S.srv.id });
      const count = document.querySelector('[data-a="hostContentView"][data-v="installed"]');
      if (count) count.innerHTML = `Kurulu <small>${S.srv.content.length}</small>`;
    } catch {
      el.disabled = false;
      el.innerHTML = `${icon('download', 14)} Kur`;
    }
  },
  hostContentToggle: async ({ file }) => {
    await call('host_content_toggle', { id: S.srv.id, file });
    reloadContent();
  },
  hostContentRemove: async ({ file }) => {
    await call('host_content_remove', { id: S.srv.id, file });
    reloadContent();
  },
  hostContentAdd: async () => {
    const n = await call('host_content_add', { id: S.srv.id, paths: null });
    if (n) toast(`${n} dosya eklendi`);
    S.srv.contentView = 'installed';
    reloadContent();
  },
});

/** Jars dropped on the window while this tab is open. */
export const hostDropTarget = () => {
  const h = S.view === 'server' && S.srv.tab === 'content' ? pageHost() : null;
  return h && h.kind !== 'vanilla' ? h : null;
};
export async function dropOnHost(files) {
  const h = hostDropTarget();
  const jars = files.filter((f) => /\.jar$/i.test(f));
  if (!h || !jars.length) return false;
  const n = await call('host_content_add', { id: h.id, paths: jars });
  toast(n ? `${n} dosya ${h.name} sunucusuna eklendi` : 'Sadece .jar dosyaları eklenir', !n);
  S.srv.contentView = 'installed';
  reloadContent();
  return true;
}

// ---- Create sheet ------------------------------------------------------------------

const releases = () => S.versions.filter((v) => v.kind === 'release').map((v) => v.id);
const versionKey = (v) => String(v).split('-')[0].split('.').map((n) => Number(n) || 0);
/** Whether game version `a` comes after `b`. */
function isNewer(a, b) {
  const [x, y] = [versionKey(a), versionKey(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i += 1) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d > 0;
  }
  return false;
}

function versionList(d) {
  const supported = S.hostVersions[d.kind];
  const all = releases();
  return supported?.length ? all.filter((v) => supported.includes(v)) : all;
}

function loaderList(d) {
  return MODDED.has(d.kind) ? S.hostLoaders[`${d.kind}:${d.version}`] : [];
}

function canCreate(d) {
  if (!d.eula || !d.version || d.busy) return false;
  if (PLUGINS.has(d.kind) && S.hostVersions[d.kind] === undefined) return false;
  const loaders = loaderList(d);
  return !MODDED.has(d.kind) || (loaders !== undefined && loaders.length > 0);
}

function sheetNote(d) {
  if (PLUGINS.has(d.kind) && S.hostVersions[d.kind] === undefined) return `<p class="sheet-hint">${icon('loader-circle', 13, 'spin')} ${KIND_NAME[d.kind]} sürümleri alınıyor</p>`;
  if (!MODDED.has(d.kind)) return '';
  const loaders = loaderList(d);
  if (loaders === undefined) return `<p class="sheet-hint">${icon('loader-circle', 13, 'spin')} ${KIND_NAME[d.kind]} sürümleri alınıyor</p>`;
  if (!loaders.length) return `<p class="sheet-hint warn">${icon('triangle-alert', 13)} ${KIND_NAME[d.kind]}, Minecraft ${esc(d.version)} için yok. Başka bir sürüm seç.</p>`;
  return '';
}

function renderHostSheet() {
  const root = $('overlay');
  const d = S.hostDraft;
  if (!d) {
    root.innerHTML = '';
    return;
  }
  const versions = versionList(d);
  if (versions.length && !versions.includes(d.version)) d.version = versions[0];
  const loaders = loaderList(d) ?? [];
  const profiles = S.data.profiles.filter((p) => p.version);
  const from = profileById(d.fromProfile);
  const segRow = (label, key, options) => `<div class="form-row"><label>${label}</label><div class="seg">${options.map(([v, l]) => `<button type="button" class="${d[key] === v ? 'on' : ''}" data-a="hostDraftSet" data-k="${key}" data-v="${v}">${l}</button>`).join('')}</div></div>`;
  root.innerHTML = `<div class="scrim" data-a="hostScrim">
    <form class="sheet h-sheet" data-form="hostNew">
      <h2>${from ? `${esc(from.name)} profilinden sunucu` : 'Yeni sunucu'}</h2>
      ${profiles.length ? `<div class="form-row"><label>Profilden</label><select class="field" id="hd-profile">
        <option value="">Profil kullanma</option>
        ${profiles.map((p) => `<option value="${p.id}" ${p.id === d.fromProfile ? 'selected' : ''}>${esc(p.name)} · ${esc(p.version)}</option>`).join('')}
      </select></div>` : ''}
      ${from ? `<div class="form-row"><label>Dünya</label><select class="field" id="hd-world">
          <option value="">Yeni dünya</option>
          ${(d.worlds ?? []).map((w) => `<option value="${esc(w.folder)}" ${w.folder === d.world ? 'selected' : ''}>${esc(w.name)}</option>`).join('')}
        </select></div>
        ${from.loader !== 'vanilla' && MODDED.has(d.kind) ? `<div class="set compact"><span>Modları kopyala <small>(sadece istemci modları atlanır)</small></span><button type="button" class="switch ${d.copyMods ? 'on' : ''}" data-a="hostDraftCopy" role="switch" aria-checked="${d.copyMods}" aria-label="Modları kopyala"></button></div>` : ''}` : ''}
      <div class="form-row"><label>Ad</label><input class="field" id="hd-name" value="${esc(d.name)}" placeholder="Arkadaşlarla" maxlength="40" autocomplete="off" spellcheck="false" /></div>
      <div class="form-row"><label>Tür</label><div class="kind-grid">${KINDS.map(([k, n, desc]) => `<button type="button" class="kind-opt ${d.kind === k ? 'on' : ''}" data-a="hostDraftKind" data-v="${k}"><b><i class="kind-dot" data-kind="${k}"></i>${n}</b><small>${desc}</small></button>`).join('')}</div></div>
      <div class="form-row"><label>Sürüm</label><select class="field" id="hd-version">${versions.map((v) => `<option value="${esc(v)}" ${v === d.version ? 'selected' : ''}>${esc(v)}</option>`).join('')}</select></div>
      ${MODDED.has(d.kind) && loaders.length ? `<div class="form-row"><label>${KIND_NAME[d.kind]} sürümü</label><select class="field" id="hd-loader">
        <option value="">En güncel</option>${loaders.slice(0, 60).map((v) => `<option value="${esc(v)}" ${v === d.loaderVersion ? 'selected' : ''}>${esc(v)}</option>`).join('')}
      </select></div>` : ''}
      ${sheetNote(d)}
      <div class="form-row"><label>Bellek <span id="hd-mem-val">${gb(d.memoryMb)}</span></label><input type="range" id="hd-mem" min="1024" max="${memoryMax()}" step="512" value="${d.memoryMb}" aria-label="Bellek" /></div>
      ${segRow('Oyun modu', 'gamemode', [['survival', 'Hayatta kalma'], ['creative', 'Yaratıcı'], ['adventure', 'Macera']])}
      ${segRow('Zorluk', 'difficulty', [['peaceful', 'Barışçıl'], ['easy', 'Kolay'], ['normal', 'Normal'], ['hard', 'Zor']])}
      <div class="set compact"><span>Lisans kontrolü <small>(online-mode)</small></span><button type="button" class="switch ${d.onlineMode ? 'on' : ''}" data-a="hostDraftOnline" role="switch" aria-checked="${d.onlineMode}" aria-label="Lisans kontrolü"></button></div>
      <p class="sheet-hint">${d.onlineMode ? 'Sadece lisanslı (Microsoft) hesaplar girebilir.' : 'Offline hesaplar da girebilir. Herkes istediği adı kullanabildiği için sonra beyaz listeyi açmanı öneririz.'}</p>
      <details class="adv" ${d.adv ? 'open' : ''}>
        <summary>${icon('chevron-right', 14)} Gelişmiş</summary>
        ${d.world ? '' : `<div class="form-row"><label>Seed</label><input class="field" id="hd-seed" value="${esc(d.seed)}" placeholder="Boş: rastgele" maxlength="64" spellcheck="false" /></div>
        ${segRow('Dünya tipi', 'levelType', [['normal', 'Normal'], ['flat', 'Düz'], ['large_biomes', 'Geniş biyomlar'], ['amplified', 'Amplified']])}`}
        <div class="form-row"><label>Oyuncu sınırı</label><input class="field" id="hd-max" type="number" min="1" max="1000" value="${d.maxPlayers}" /></div>
      </details>
      <label class="eula-row"><input type="checkbox" id="hd-eula" ${d.eula ? 'checked' : ''} /><span>Minecraft <a href="https://aka.ms/MinecraftEULA">son kullanıcı sözleşmesini (EULA)</a> okudum ve kabul ediyorum.</span></label>
      <div class="sheet-foot">
        <div class="grow"></div>
        <button type="button" class="btn" data-a="hostSheetClose">Vazgeç</button>
        <button class="btn primary" id="hd-save" ${canCreate(d) ? '' : 'disabled'}>${d.busy ? `${icon('loader-circle', 15, 'spin')} Oluşturuluyor` : 'Oluştur'}</button>
      </div>
    </form>
  </div>`;
}

function syncDraft() {
  const d = S.hostDraft;
  if (!d || !$('hd-name')) return;
  d.name = $('hd-name').value;
  d.version = $('hd-version')?.value || d.version;
  d.memoryMb = Number($('hd-mem').value);
  d.loaderVersion = $('hd-loader')?.value ?? d.loaderVersion;
  d.seed = $('hd-seed')?.value ?? d.seed;
  d.maxPlayers = Number($('hd-max')?.value) || d.maxPlayers;
  d.eula = $('hd-eula').checked;
  d.world = $('hd-world')?.value ?? d.world;
  d.adv = document.querySelector('.h-sheet details.adv')?.open ?? false;
}

async function loadSheetData() {
  const d = S.hostDraft;
  if (!d) return;
  const kind = d.kind;
  if (PLUGINS.has(kind) && S.hostVersions[kind] === undefined) {
    S.hostVersions[kind] = await invoke('host_versions', { kind }).catch(() => []);
  }
  const version = S.hostDraft?.version;
  if (MODDED.has(kind) && version && S.hostLoaders[`${kind}:${version}`] === undefined) {
    // Fills in once; a version check that failed for lack of internet tries again next time.
    const list = await invoke('host_loader_versions', { kind, game: version }).catch(() => null);
    if (list) S.hostLoaders[`${kind}:${version}`] = list;
    else toast(`${KIND_NAME[kind]} sürümleri alınamadı`, true);
  }
  if (S.hostDraft) {
    syncDraft();
    renderHostSheet();
    // A version list that just arrived may have moved the version to one whose loaders aren't known yet.
    const d2 = S.hostDraft;
    if (MODDED.has(d2.kind) && S.hostLoaders[`${d2.kind}:${d2.version}`] === undefined && d2.version !== version) loadSheetData();
  }
}

const recommendedMemory = (kind) => Math.min(memoryMax(), MODDED.has(kind) ? 4096 : 2048);

async function applyProfile(p) {
  const d = S.hostDraft;
  d.fromProfile = p?.id ?? '';
  d.world = '';
  d.worlds = [];
  if (!p) return;
  d.version = p.version;
  d.kind = p.loader === 'vanilla' ? 'vanilla' : p.loader;
  d.loaderVersion = p.loaderVersion ?? '';
  d.memoryMb = recommendedMemory(d.kind);
  if (!d.name.trim()) d.name = `${p.name} sunucusu`.slice(0, 40);
  d.worlds = await invoke('worlds_list', { profileId: p.id }).catch(() => []);
}

export async function openHostSheet(profile = null) {
  const latest = releases()[0] ?? '';
  S.hostDraft = {
    name: '', version: latest, kind: 'paper', loaderVersion: '', memoryMb: recommendedMemory('paper'),
    gamemode: 'survival', difficulty: 'easy', onlineMode: selectedAccount()?.kind === 'microsoft', seed: '', levelType: 'normal',
    maxPlayers: 10, eula: false, fromProfile: '', copyMods: true, world: '', worlds: [], adv: false, busy: false,
  };
  if (profile) await applyProfile(profile);
  renderHostSheet();
  $('hd-name')?.focus();
  loadSheetData();
}

export const hostSheetOpen = () => Boolean(S.hostDraft);
export function closeHostSheet() {
  S.hostDraft = null;
  renderHostSheet();
}

Object.assign(actions, {
  hostScrim: (_, el, e) => { if (e.target === el) closeHostSheet(); },
  hostSheetClose: closeHostSheet,
  hostDraftKind: ({ v }) => {
    syncDraft();
    const d = S.hostDraft;
    if (d.memoryMb === recommendedMemory(d.kind)) d.memoryMb = recommendedMemory(v);
    d.kind = v;
    d.loaderVersion = '';
    renderHostSheet();
    loadSheetData();
  },
  hostDraftSet: ({ k, v }) => {
    syncDraft();
    S.hostDraft[k] = v;
    renderHostSheet();
  },
  hostDraftOnline: () => {
    syncDraft();
    S.hostDraft.onlineMode = !S.hostDraft.onlineMode;
    renderHostSheet();
  },
  hostDraftCopy: () => {
    syncDraft();
    S.hostDraft.copyMods = !S.hostDraft.copyMods;
    renderHostSheet();
  },
});

document.addEventListener('change', async (e) => {
  const d = S.hostDraft;
  if (!d) return;
  const t = e.target;
  if (t.id === 'hd-eula') {
    d.eula = t.checked;
    $('hd-save').disabled = !canCreate(d);
  } else if (t.id === 'hd-version') {
    syncDraft();
    d.loaderVersion = '';
    renderHostSheet();
    loadSheetData();
  } else if (t.id === 'hd-profile') {
    syncDraft();
    await applyProfile(profileById(t.value));
    renderHostSheet();
    loadSheetData();
  } else if (t.id === 'hd-world') {
    syncDraft();
    renderHostSheet();
  }
});

document.addEventListener('input', (e) => {
  if (e.target.id === 'hd-mem') $('hd-mem-val').textContent = gb(Number(e.target.value));
});

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'hostNew') return;
  e.preventDefault();
  syncDraft();
  const d = S.hostDraft;
  if (!canCreate(d)) return;
  const properties = {
    gamemode: d.gamemode, difficulty: d.difficulty, 'online-mode': String(d.onlineMode), 'max-players': String(d.maxPlayers || 10),
  };
  if (!d.world) {
    properties['level-type'] = d.levelType;
    if (d.seed.trim()) properties['level-seed'] = d.seed.trim();
  }
  d.busy = true;
  renderHostSheet();
  try {
    const created = await call('host_create', {
      draft: {
        name: d.name, version: d.version, kind: d.kind, loaderVersion: d.loaderVersion || null, memoryMb: d.memoryMb, eula: true,
        properties, fromProfile: d.fromProfile || null, copyMods: d.copyMods, world: d.world || null,
      },
    });
    closeHostSheet();
    await reload();
    if (created.copied || created.skipped.length) {
      toast(`${created.copied} mod kopyalandı${created.skipped.length ? `; ${created.skipped.length} sadece istemci modu atlandı` : ''}`);
    }
    S.srv = { id: created.server.id, tab: 'console' };
    go('server');
  } catch {
    if (S.hostDraft) {
      S.hostDraft.busy = false;
      renderHostSheet();
    }
  }
});

// ---- Live updates -----------------------------------------------------------------

function refreshHost(id, before) {
  renderStatus();
  const h = hostById(id);
  document.body.classList.toggle('hosting', Object.values(S.hosts).some((s) => s.state === 'running'));
  if (!h) return;
  if (S.view === 'servers') {
    if ($(`hs-${id}`)) $(`hs-${id}`).innerHTML = pill(h);
    if ($(`hb-${id}`)) $(`hb-${id}`).innerHTML = cardButton(h);
    if ($(`hp-${id}`)) $(`hp-${id}`).innerHTML = progressBar(h);
    if ($('hosts-sub')) $('hosts-sub').textContent = subline();
  }
  if (S.view !== 'server' || S.srv.id !== id) return;
  const now = statusOf(id);
  if ($('h-ctl')) $('h-ctl').innerHTML = controls(h);
  if ($('h-state')) $('h-state').innerHTML = pill(h);
  const flipped = (before?.state ?? 'stopped') !== now.state;
  if (S.srv.tab === 'console') {
    if ($('h-stats')) $('h-stats').innerHTML = statsHtml(h);
    syncInput(h);
    if (now.state === 'running') pollUsage();
  } else if (S.srv.tab === 'players') {
    if (flipped || (before?.players ?? []).join() !== (now.players ?? []).join()) loadHostTab(false);
  } else if (flipped && UP.has(before?.state ?? '') !== UP.has(now.state)) {
    loadHostTab(false);
  }
}

listen('host-state', async ({ payload: s }) => {
  const before = S.hosts[s.id];
  S.hosts[s.id] = s;
  // A new run starts a new console, as the backend's own copy does.
  if (!UP.has(before?.state) && (s.state === 'starting' || s.state === 'installing')) S.hostLogs[s.id] = [];
  const settled = before && UP.has(before.state) && !UP.has(s.state);
  if (settled) await reload();
  refreshHost(s.id, before);
  if (before?.state !== s.state || (before?.players ?? []).length !== (s.players ?? []).length) renderSide();
  if (!settled) return;
  const h = hostById(s.id);
  if (!h) return;
  if (s.state === 'crashed') toast(`${h.name}: ${s.message ?? 'çöktü'}`, true);
  else if (s.state === 'failed') toast(`${h.name}: ${s.message ?? 'başlatılamadı'}`, true);
  else if (before.state === 'installing' && h.installed) toast(`${h.name} kuruldu, başlatabilirsin`);
});

listen('host-log', ({ payload: [id, line] }) => {
  const lines = (S.hostLogs[id] ??= []);
  lines.push(line);
  if (lines.length > LOG_MAX) lines.splice(0, lines.length - LOG_MAX);
  if (S.view === 'server' && S.srv.id === id && S.srv.tab === 'console') scheduleLog();
});

/** Closing the launcher with a server up: save it first, then leave. */
listen('close-asked', async () => {
  if (S.dialogResolve) return;
  const names = (S.data.hosted ?? []).filter((h) => isUp(h.id)).map((h) => h.name);
  const answer = await ask({
    iconName: 'server', title: names.length > 1 ? 'Sunucuların hâlâ açık' : 'Sunucun hâlâ açık',
    body: `<b>${esc(names.join(', '))}</b> çalışıyor. Kapatırsan önce dünya kaydedilir, sonra launcher kapanır.`,
    buttons: [{ label: 'Vazgeç', value: 'cancel' }, { label: names.length > 1 ? 'Sunucuları kapat ve çık' : 'Sunucuyu kapat ve çık', value: 'quit', primary: true }],
  });
  if (answer === 'quit') invoke('host_quit_all');
});

document.body.classList.toggle('hosting', Object.values(S.hosts ?? {}).some((s) => s.state === 'running'));
