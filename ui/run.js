// Launching: the pre-launch check, the play flow and the crash explanation.
import {
  S, $, esc, icon, gb, toast, call, invoke, actions, ask, reload, render, renderRail, renderStatus,
  renderPlaySlots, selectedAccount, profileById, logsFor, LOADERS, go, listen, loadGameFont,
} from './core.js';
import { renderConsole, scheduleLogFlush, appendLog } from './console.js';

// ---- Pre-launch check ------------------------------------------------------

/** One row per problem: seventeen mods missing the same library is a single problem. */
function groupIssues(check, profile) {
  const titleOf = new Map(check.installable.map((d) => [d.dep, d.title]));
  const rows = [];
  const missing = new Map();
  for (const issue of check.issues) {
    if (issue.kind === 'wrongLoader') {
      rows.push({
        title: issue.name,
        text: `${issue.madeFor} için yapılmış, bu profil ${LOADERS[profile.loader]}.`,
        label: 'Kapat',
        fix: { type: 'disableMod', file: issue.file, name: issue.name },
      });
    } else if (issue.kind === 'duplicate') {
      rows.push({
        title: issue.name,
        text: `Aynı moddan iki dosya var: ${issue.keep} ve ${issue.extra}.`,
        label: 'Fazlasını kapat',
        fix: { type: 'disableMod', file: issue.extra, name: issue.name },
      });
    } else if (titleOf.has(issue.dep)) {
      const title = titleOf.get(issue.dep);
      if (!missing.has(title)) missing.set(title, { dep: issue.dep, names: new Set() });
      missing.get(title).names.add(issue.name);
    } else {
      rows.push({
        title: issue.name,
        text: `${issue.dep} olmadan çalışmaz ve bulunamadı.`,
        label: 'Modu kapat',
        fix: { type: 'disableMod', file: issue.file, name: issue.name },
      });
    }
  }
  for (const [title, { dep, names }] of missing) {
    const list = [...names];
    const shown = list.slice(0, 3).join(', ');
    const more = list.length > 3 ? ` ve ${list.length - 3} mod daha` : '';
    rows.unshift({ title: `${title} eksik`, text: `${shown}${more} bunu istiyor.`, label: `${title} kur`, fix: { type: 'installMod', dep } });
  }
  return rows;
}

function renderPrecheck() {
  const c = S.precheck;
  if (!c) {
    $('dialog').innerHTML = '';
    return;
  }
  c.rows = groupIssues(c.check, c.profile);
  const rows = c.rows.map((row, i) => `<div class="finding">
      <div class="body"><div class="title">${esc(row.title)}</div><div class="sub wrap">${esc(row.text)}</div></div>
      <button class="btn" data-a="pcFix" data-i="${i}" ${c.busy ? 'disabled' : ''}>${esc(row.label)}</button>
    </div>`).join('');
  $('dialog').innerHTML = `<div class="scrim top"><div class="sheet dialog wide-dialog" role="alertdialog" aria-label="Başlatmadan önce">
    <div class="dialog-icon warn">${icon('stethoscope', 26)}</div>
    <h2>Başlatmadan önce</h2>
    <p>Bu modlar sorun çıkarabilir, başlatmadan düzeltebilirsin.</p>
    <div class="findings">${rows}</div>
    <div class="sheet-foot">
      <button class="btn" data-a="pcResolve" data-v="go" ${c.busy ? 'disabled' : ''}>Yine de başlat</button>
      <div class="grow"></div>
      <button class="btn" data-a="pcResolve" data-v="cancel">Vazgeç</button>
      <button class="btn primary" data-a="pcFixAll" ${c.busy ? 'disabled' : ''}>${c.busy ? 'Düzeltiliyor' : 'Hepsini düzelt'}</button>
    </div>
  </div></div>`;
}

function askPrecheck(profile, check) {
  return new Promise((resolve) => {
    S.precheck = { profile, check, resolve, busy: false };
    renderPrecheck();
  });
}

function finishPrecheck(value) {
  const c = S.precheck;
  S.precheck = null;
  renderPrecheck();
  c?.resolve(value);
}

async function refreshPrecheck() {
  const c = S.precheck;
  c.check = await invoke('precheck', { profileId: c.profile.id });
  c.busy = false;
  if (c.check.issues.length) renderPrecheck();
  else finishPrecheck('go');
}

async function applyIssueFixes(rows) {
  const c = S.precheck;
  c.busy = true;
  renderPrecheck();
  for (const row of rows) {
    try {
      await call('apply_fix', { profileId: c.profile.id, fix: row.fix });
    } catch { /* already shown; the recheck will list what's left */ }
  }
  await refreshPrecheck();
}

actions.pcFix = ({ i }) => applyIssueFixes([S.precheck.rows[Number(i)]]);
actions.pcFixAll = () => applyIssueFixes(S.precheck.rows);
actions.pcResolve = ({ v }) => finishPrecheck(v);

export const precheckOpen = () => Boolean(S.precheck);
export const cancelPrecheck = () => finishPrecheck('cancel');

// ---- Launch ----------------------------------------------------------------

export async function launch(profile, { quick = null, repair = false } = {}) {
  if (!profile || S.run[profile.id]) return;
  if (!profile.version) return;
  if (!selectedAccount()) {
    toast('Önce bir hesap ekle', true);
    go('account');
    return;
  }
  if (S.data.selectedProfile !== profile.id) {
    await call('select_profile', { id: profile.id });
    S.data.selectedProfile = profile.id;
  }

  S.run[profile.id] = { state: 'preparing', stage: 'Modlar kontrol ediliyor', done: 0, total: 0, speed: 0 };
  renderPlaySlots();
  renderStatus();

  let check = { issues: [] };
  try {
    check = await invoke('precheck', { profileId: profile.id });
  } catch { /* the game's own error will be explained if this really matters */ }
  if (check.issues.length) {
    delete S.run[profile.id];
    renderPlaySlots();
    renderStatus();
    if (await askPrecheck(profile, check) === 'cancel') return;
    S.run[profile.id] = { state: 'preparing', stage: 'Hazırlanıyor', done: 0, total: 0, speed: 0 };
    renderPlaySlots();
    renderStatus();
  }

  S.logs[profile.id] = [];
  try {
    await call('play', { profileId: profile.id, quick, repair });
  } catch {
    delete S.run[profile.id];
    renderPlaySlots();
    renderStatus();
  }
}

actions.play = ({ id }) => launch(profileById(id) ?? null);
actions.stop = ({ id }) => invoke('stop', { profileId: id });

// ---- Crash explanation -----------------------------------------------------

const fixLabel = (fix) => ({
  setMemory: () => `Belleği ${gb(fix.mb)} yap`,
  autoJava: () => 'Otomatik Java kullan',
  clearJvmArgs: () => 'JVM ayarlarını temizle',
  disableMod: () => `${fix.name} modunu kapat`,
  installMod: () => `${fix.dep} kur`,
  repair: () => 'Dosyaları onar',
}[fix.type]());

export function showCrash(info) {
  S.crash = { ...info, fixed: new Set(), shareArmed: false, sharing: false };
  renderCrash();
}

function renderCrash() {
  const c = S.crash;
  const root = $('crash');
  if (!c) {
    root.innerHTML = '';
    return;
  }
  const rows = c.findings.map((f, i) => `<div class="finding">
    <div class="body"><div class="title">${esc(f.title)}</div><div class="sub wrap">${esc(f.detail)}</div></div>
    ${!f.fix ? '' : c.fixed.has(i)
      ? `<span class="btn ghost">${icon('check', 15)} Tamam</span>`
      : `<button class="btn primary" data-a="crashFix" data-i="${i}">${esc(fixLabel(f.fix))}</button>`}
  </div>`).join('');
  root.innerHTML = `<div class="scrim" data-a="crashScrim"><div class="sheet dialog wide-dialog" role="dialog" aria-label="Oyun kapandı">
    <div class="dialog-icon danger">${icon('stethoscope', 26)}</div>
    <h2>Oyun kapandı</h2>
    <p>${c.findings.length ? 'Kayıtlara baktım, büyük ihtimalle sebebi bu:' : 'Bilinen bir sebep bulamadım.'}</p>
    <div class="findings">${rows}</div>
    <div class="sheet-foot">
      <button class="btn ${c.shareArmed ? 'armed' : ''}" data-a="crashShare" ${c.sharing ? 'disabled' : ''}>${icon('share-2', 15)} ${c.sharing ? 'Paylaşılıyor' : c.shareArmed ? 'Herkese açık olacak, emin misin?' : 'Logu paylaş'}</button>
      <button class="btn" data-a="crashConsole">${icon('terminal', 15)} Konsol</button>
      <div class="grow"></div>
      <button class="btn" data-a="crashClose">Kapat</button>
      <button class="btn primary" data-a="crashRetry">${icon('play', 15)} Tekrar oyna</button>
    </div>
  </div></div>`;
}

const closeCrash = () => { S.crash = null; renderCrash(); };
export const crashOpen = () => Boolean(S.crash);
export { closeCrash };

actions.crashScrim = (_, el, e) => { if (e.target === el) closeCrash(); };
actions.crashClose = closeCrash;
actions.crashConsole = () => {
  closeCrash();
  S.consoleOpen = true;
  renderRail();
  renderConsole();
};
actions.crashRetry = () => {
  const c = S.crash;
  const repair = c.findings.some((f, i) => f.fix?.type === 'repair' && c.fixed.has(i));
  closeCrash();
  launch(profileById(c.profileId), { repair });
};
actions.crashFix = async ({ i }) => {
  const c = S.crash;
  const index = Number(i);
  await call('apply_fix', { profileId: c.profileId, fix: c.findings[index].fix });
  c.fixed.add(index);
  await reload();
  renderCrash();
};
actions.crashShare = async () => {
  const c = S.crash;
  if (!c.shareArmed) {
    c.shareArmed = true;
    renderCrash();
    return;
  }
  c.sharing = true;
  renderCrash();
  try {
    const text = c.text ?? logsFor(c.profileId).join('\n');
    const url = await call('log_share', { text });
    await navigator.clipboard.writeText(url).catch(() => {});
    toast('Bağlantı kopyalandı, yardım istediğin yere yapıştır');
  } finally {
    c.sharing = false;
    c.shareArmed = false;
    if (S.crash) renderCrash();
  }
};

// ---- Backend events --------------------------------------------------------

listen('progress', ({ payload: [id, p] }) => {
  const run = S.run[id];
  if (!run) return;
  Object.assign(run, p);
  renderStatus();
});

listen('game-state', async ({ payload: { profileId, state, message, findings, report } }) => {
  if (state === 'running') loadGameFont(); // the first download has just provided it
  if (state === 'preparing' || state === 'running') {
    S.run[profileId] = { ...(S.run[profileId] ?? {}), state };
  } else {
    delete S.run[profileId];
    await reload(); // play time, history, or a profile that went away
  }
  if (message) {
    toast(message, true);
    logsFor(profileId).push(message);
  }
  if (state === 'error') {
    S.consoleOpen = true;
    renderRail();
    renderConsole();
  }
  if (state === 'crashed') showCrash({ profileId, findings, report });
  renderPlaySlots();
  renderStatus();
  if (state !== 'preparing' && state !== 'running' && ['home', 'profiles', 'profile', 'packs'].includes(S.view)) {
    if (S.view === 'profile' && !profileById(S.page.id)) S.view = 'profiles';
    render();
  }
});

listen('game-log', ({ payload: [id, line] }) => {
  appendLog(id, line);
  if (S.consoleOpen) scheduleLogFlush();
});

listen('setup-done', async ({ payload: { name, blocked, warnings } }) => {
  await reload();
  render();
  toast(`${name} hazır`);
  warnings.forEach((w) => toast(w, true));
  if (!blocked.length) return;
  const list = blocked.map((b) => `<li><a href="${esc(b.url)}">${esc(b.title || b.file)}</a></li>`).join('');
  await ask({
    title: `${blocked.length} modu elle indirmen gerekiyor`,
    body: `Yazarları launcher'dan indirmeye izin vermiyor. Bağlantılardan indirip Modlar sayfasına sürükle.<ul class="blocked">${list}</ul>`,
    buttons: [{ label: 'Tamam', value: 'ok', primary: true }],
  });
});

listen('cli-play', ({ payload: id }) => launch(profileById(id)));
