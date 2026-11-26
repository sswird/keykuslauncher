// Accounts and skins.
import {
  S, $, esc, icon, toast, call, invoke, listen, actions, views, afterViews, render, reload, reloadAndRender, head,
  selectedAccount, skinUrl, steveTexture, openMenu, accountLabel,
} from './core.js';
import { mountSkin } from './skin3d.js';

let stopModel = null;

views.account = () => {
  const account = selectedAccount();
  const rows = S.data.accounts.map((a) => {
    const on = a.id === S.data.selectedAccount;
    return `<div class="row click acc-row ${on ? 'current' : ''}" data-a="pickAccount" data-id="${a.id}">
      ${head(a, 38)}
      <div class="body"><div class="title">${esc(a.name)}</div><div class="sub"><span class="acc-kind" data-kind="${a.kind ?? 'offline'}">${esc(accountLabel(a))}</span></div></div>
      <div class="acts"><button class="icon-btn" data-a="removeAccount" data-id="${a.id}" data-arm aria-label="Hesabı kaldır" title="Hesabı kaldır">${icon('trash-2', 16)}</button></div>
      ${on ? `<span class="acc-on">${icon('check', 13)} Kullanılıyor</span>` : ''}
    </div>`;
  }).join('');

  const libItem = (i, on, action, visual) => `<div class="lib-item ${on ? 'on' : ''}" data-a="${action}" data-hash="${i.hash}" title="${esc(i.name)}">
    ${visual}<span>${esc(i.name)}</span>
    <button class="lib-del" data-a="skinDelete" data-hash="${i.hash}" data-arm aria-label="Sil">${icon('x', 12)}</button>
  </div>`;
  const library = S.library.filter((i) => i.kind === 'skin')
    .map((i) => libItem(i, account?.skin === i.hash, 'skinUse', head({ skin: i.hash }, 36))).join('');
  const capes = S.library.filter((i) => i.kind === 'cape')
    .map((i) => libItem(i, account?.cape === i.hash, 'skinUse', `<i class="cape-thumb" style="background-image:url(${skinUrl(i.hash)})"></i>`)).join('');

  const skinPanel = account && account.kind !== 'offline' ? `<p class="sheet-hint" style="margin-top:12px">Bu hesabın skinini kendi sitesinden değiştirirsin, launcher'da değişen skin oyunda görünmez.</p>` : account ? `
    <section class="acc-card">
    <h3 class="section first">${icon('shirt', 15)} Skin</h3>
    <div class="toolbar">
      <button class="btn" data-a="skinFile">${icon('file-up', 15)} Dosyadan</button>
      <button class="btn" data-a="skinSites">${icon('search', 15)} Skin siteleri ${icon('chevron-down', 13)}</button>
    </div>
    <form class="inline skin-input" data-form="skinInput">
      <input class="field" name="input" placeholder="Oyuncu adı ya da NameMC / PNG linki" autocomplete="off" spellcheck="false" />
      <button class="btn" aria-label="Al">${icon('download', 15)}</button>
    </form>
    ${account.skin ? `<div class="toolbar">
      <div class="seg">
        <button class="${account.slim ? '' : 'on'}" data-a="skinModel" data-slim="">Klasik</button>
        <button class="${account.slim ? 'on' : ''}" data-a="skinModel" data-slim="1">İnce</button>
      </div>
      <button class="btn" data-a="skinClear" data-kind="skin">Skini kaldır</button>
    </div>` : ''}
    <div class="toolbar">
      <button class="btn" data-a="capeFile">${icon('flag', 15)} ${account.cape ? 'Pelerini değiştir' : 'Pelerin ekle'}</button>
      ${account.cape ? `<button class="btn" data-a="skinClear" data-kind="cape">Pelerini kaldır</button>` : ''}
    </div>
    <p class="sheet-hint">Skin sitelerinde bir skin indirince buraya otomatik gelir, NameMC'de "Keykus Launcher'a al" düğmesi de çıkar. Skinini oyunda sen görürsün.</p>
    </section>
    ${library ? `<section class="acc-card"><h3 class="section first">${icon('images', 15)} Skin kütüphanesi <small>${S.library.filter((i) => i.kind === 'skin').length}</small></h3><div class="library">${library}</div></section>` : ''}
    ${capes ? `<section class="acc-card"><h3 class="section first">${icon('flag', 15)} Pelerinler</h3><div class="library">${capes}</div></section>` : ''}` : '';

  return `<div class="page wide">
    <div class="head"><h1>Hesap</h1><button class="btn primary" data-a="addAccount">${icon('plus', 15)} Hesap ekle</button></div>
    <div class="account">
      <div class="acc-stage-card">
        <div class="skin-stage" id="skin-stage" aria-label="Skin önizleme, sürükleyerek döndür"></div>
        ${account ? `<div class="acc-plate"><b>${esc(account.name)}</b><small>${esc(accountLabel(account))} hesap · sürükleyerek döndür</small></div>` : ''}
      </div>
      <div class="account-side">
        <section class="acc-card">
          <h3 class="section first">${icon('users', 15)} Hesaplar <small>${S.data.accounts.length}</small></h3>
          <div class="list">${rows}</div>
        </section>
        ${skinPanel}
      </div>
    </div>
  </div>`;
};

function mountCurrent() {
  stopModel?.();
  stopModel = null;
  const stage = $('skin-stage');
  if (!stage) return;
  const a = selectedAccount();
  stopModel = mountSkin(stage, {
    skinUrl: a?.skin ? skinUrl(a.skin) : steveTexture(),
    capeUrl: a?.cape ? skinUrl(a.cape) : null,
    slim: a?.slim ?? false,
  });
}

afterViews.account = () => {
  mountCurrent();
  invoke('skin_library').then((items) => {
    const changed = items.length !== S.library.length;
    S.library = items;
    if (changed && S.view === 'account') render();
  });
};

async function afterSkinChange() {
  S.library = await invoke('skin_library');
  await reloadAndRender();
}

export async function addSkinPath(path) {
  const a = selectedAccount();
  if (!a) return;
  await call('skin_add_file', { accountId: a.id, path, kind: 'skin' });
  toast('Skin uygulandı');
  await afterSkinChange();
}

const SKIN_SITES = [
  { id: 'namemc', label: 'NameMC' },
  { id: 'skindex', label: 'The Skindex' },
  { id: 'planet', label: 'Planet Minecraft' },
  { id: 'ely', label: 'Ely.by' },
];

listen('skin-added', async () => {
  toast('Skin uygulandı');
  S.library = await invoke('skin_library');
  await reload();
  if (S.view === 'account' || S.view === 'home') render();
});
listen('skin-failed', ({ payload }) => toast(String(payload), true));

Object.assign(actions, {
  removeAccount: async ({ id }) => { await call('remove_account', { id }); await reloadAndRender(); },
  skinFile: async () => {
    const item = await call('skin_pick', { accountId: selectedAccount().id, kind: 'skin' });
    if (item) {
      toast('Skin uygulandı');
      await afterSkinChange();
    }
  },
  capeFile: async () => {
    const item = await call('skin_pick', { accountId: selectedAccount().id, kind: 'cape' });
    if (item) await afterSkinChange();
  },
  skinSites: (_, el) => openMenu(el, SKIN_SITES.map((site) => ({
    label: site.label,
    icon: 'external-link',
    on: () => call('skin_browse', { site: site.id }),
  }))),
  skinUse: async ({ hash }) => {
    await call('skin_apply', { accountId: selectedAccount().id, hash, slim: null });
    await reloadAndRender();
  },
  skinDelete: async ({ hash }) => {
    await call('skin_remove', { hash });
    await afterSkinChange();
  },
  skinModel: async ({ slim }) => {
    const a = selectedAccount();
    await call('skin_apply', { accountId: a.id, hash: a.skin, slim: Boolean(slim) });
    await reloadAndRender();
  },
  skinClear: async ({ kind }) => {
    await call('skin_clear', { accountId: selectedAccount().id, kind });
    await reloadAndRender();
  },
});

document.addEventListener('submit', async (e) => {
  if (e.target.dataset.form !== 'skinInput') return;
  e.preventDefault();
  const field = e.target.elements.input;
  const input = field.value.trim();
  if (!input) return;
  await call('skin_from_input', { accountId: selectedAccount().id, input });
  toast('Skin uygulandı');
  await afterSkinChange();
});

// ---- Adding an account --------------------------------------------------------

const SERVICES = {
  ely: { name: 'Ely.by', api: 'https://authserver.ely.by/api/authlib-injector', site: 'https://account.ely.by/register' },
  littleskin: { name: 'LittleSkin', api: 'https://littleskin.cn/api/yggdrasil', site: 'https://littleskin.cn/auth/register' },
};
const AZURE_APPS = 'https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade';
const MOJANG_REVIEW = 'https://aka.ms/mce-reviewappid';

function serviceForm(tab) {
  const service = SERVICES[tab];
  return `<form class="acc-form" data-form="service" data-tab="${tab}" autocomplete="off">
    ${service ? '' : '<input class="field" name="api" placeholder="Sunucu adresi: https://ornek.com/api/yggdrasil" spellcheck="false" />'}
    <input class="field" name="username" placeholder="E-posta ya da kullanıcı adı" spellcheck="false" autocomplete="off" />
    <input class="field" name="password" type="password" placeholder="Şifre" autocomplete="off" />
    <p class="acc-note">Şifren saklanmaz, sadece giriş için sunucuya gider.</p>
    <div class="acc-links">
      <button class="btn primary" id="acc-submit">Giriş yap</button>
      ${service ? `<button type="button" class="btn" data-a="openLink" data-url="${service.site}">Kayıt ol</button>` : ''}
    </div>
  </form>`;
}

function microsoftForm() {
  const a = S.addAccount;
  if (!S.msReady || a.editClient) {
    return `<form class="acc-form" data-form="msClient" autocomplete="off">
      <p class="acc-note">Microsoft girişi için kendi ücretsiz Azure uygulama kimliğin gerekiyor. Kimliği aldıktan sonra Mojang'dan onay istemen de lazım.</p>
      <input class="field" name="client" value="${esc(S.data.settings.microsoftClientId)}" placeholder="Uygulama (client) kimliği" spellcheck="false" />
      <div class="acc-links">
        <button class="btn primary">Kaydet</button>
        <button type="button" class="btn" data-a="openLink" data-url="${AZURE_APPS}">${icon('external-link', 14)} Azure</button>
        <button type="button" class="btn" data-a="openLink" data-url="${MOJANG_REVIEW}">${icon('external-link', 14)} Mojang onayı</button>
      </div>
    </form>`;
  }
  if (a.code) {
    return `<div class="acc-form">
      <p class="acc-note">Bu kodu Microsoft'un sayfasına gir:</p>
      <div class="ms-code">${esc(a.code.userCode)}</div>
      <button class="btn primary" style="align-self:stretch" data-a="msOpen">${icon('external-link', 14)} Kodu kopyala ve sayfayı aç</button>
      <div class="ms-wait">${icon('loader-circle', 14, 'spin')} Giriş bekleniyor</div>
    </div>`;
  }
  return `<div class="acc-form">
    <p class="acc-note">Minecraft'ı satın aldığın Microsoft hesabıyla giriş yap. Şifren launcher'a hiç gelmez.</p>
    <div class="acc-links">
      <button class="btn primary" data-a="msStart" id="ms-start">Microsoft ile giriş yap</button>
      <button class="btn" data-a="msEditClient">Uygulama kimliği</button>
    </div>
  </div>`;
}

function renderAddAccount() {
  const a = S.addAccount;
  const tabs = [['offline', 'Offline'], ['microsoft', 'Microsoft'], ['ely', 'Ely.by'], ['littleskin', 'LittleSkin'], ['custom', 'Diğer']];
  const body = a.tab === 'offline'
    ? `<form class="acc-form" data-form="offlineAdd" autocomplete="off">
        <input class="field" name="name" id="acc-offline" placeholder="Kullanıcı adı" maxlength="16" spellcheck="false" />
        <p class="acc-note">Şifre yok. Sadece online-mode kapalı sunuculara girer.</p>
        <button class="btn primary">Ekle</button>
      </form>`
    : a.tab === 'microsoft' ? microsoftForm() : serviceForm(a.tab);
  $('overlay').innerHTML = `<div class="scrim" data-a="addScrim"><section class="sheet" role="dialog" aria-label="Hesap ekle">
    <h2>Hesap ekle</h2>
    <div class="seg add-tabs">${tabs.map(([k, v]) => `<button class="${a.tab === k ? 'on' : ''}" data-a="addTab" data-tab="${k}">${v}</button>`).join('')}</div>
    ${body}
  </section></div>`;
  $('overlay').querySelector('input')?.focus();
}

function closeAddAccount() {
  if (S.addAccount?.code) invoke('ms_login_cancel').catch(() => {});
  S.addAccount = null;
  $('overlay').innerHTML = '';
}

async function accountAdded(name) {
  closeAddAccount();
  toast(`${name} eklendi`);
  await reloadAndRender();
}

Object.assign(actions, {
  addAccount: () => {
    S.addAccount = { tab: 'offline' };
    renderAddAccount();
  },
  addAccountClose: closeAddAccount,
  addScrim: (_, el, e) => { if (e.target === el) closeAddAccount(); },
  addTab: ({ tab }) => {
    if (S.addAccount.code) invoke('ms_login_cancel').catch(() => {});
    S.addAccount = { tab };
    renderAddAccount();
  },
  msEditClient: () => {
    S.addAccount.editClient = true;
    renderAddAccount();
  },
  msStart: async (_, el) => {
    el.disabled = true;
    try {
      S.addAccount.code = await call('ms_login_start');
      renderAddAccount();
    } catch {
      el.disabled = false;
    }
  },
  msOpen: async () => {
    const { code } = S.addAccount;
    await navigator.clipboard.writeText(code.userCode).catch(() => {});
    call('open_url', { url: code.verificationUri });
  },
});

listen('ms-login', async ({ payload }) => {
  if (!S.addAccount?.code) return;
  if (payload.error) {
    toast(payload.error, true);
    S.addAccount.code = null;
    renderAddAccount();
    return;
  }
  S.addAccount.code = null;
  await accountAdded(payload.name);
});

document.addEventListener('submit', async (e) => {
  const form = e.target.dataset.form;
  if (form === 'offlineAdd') {
    e.preventDefault();
    const name = e.target.elements.name.value.trim();
    await call('add_account', { name });
    await accountAdded(name);
  }
  if (form === 'msClient') {
    e.preventDefault();
    S.data.settings.microsoftClientId = e.target.elements.client.value.trim();
    await call('save_settings', { settings: S.data.settings });
    await reload();
    S.addAccount.editClient = false;
    renderAddAccount();
  }
  if (form === 'service') {
    e.preventDefault();
    const { api, username, password } = e.target.elements;
    const address = SERVICES[e.target.dataset.tab]?.api ?? api.value;
    const button = $('acc-submit');
    button.disabled = true;
    try {
      await accountAdded(await call('service_add', { api: address, username: username.value, password: password.value }));
    } catch {
      password.value = '';
      button.disabled = false;
    }
  }
});
