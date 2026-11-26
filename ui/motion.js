// Everything that moves. One curve everywhere; a page arrives as a short cascade, overlays rise.

const EASE_OUT = 'cubic-bezier(.22, 1, .36, 1)';
const LEAVE_MS = 180;
const ENTER_MS = 320;
const PAGE_MS = 300;
const FADE_MS = 220;
const CASCADE = '.hm-a, .pcard, .prow, .row, .p-choice, .hw-tile, .set, .theme, .stats > div';
const CASCADE_MAX = 16;

const root = document.documentElement;

export const motionOn = () => root.dataset.motion !== 'off';
export const speed = () => Number(getComputedStyle(root).getPropertyValue('--sp')) || 1;

/** Lets the visible cards and rows of `el` arrive one after another. Returns how many it moved. */
function cascade(el) {
  let n = 0;
  for (const item of el.querySelectorAll(CASCADE)) {
    if (n >= CASCADE_MAX) break;
    if (item.parentElement.closest('.hm-a')) continue;
    const box = item.getBoundingClientRect();
    if (box.top > innerHeight) break;
    if (!box.height) continue;
    item.animate(
      [{ opacity: 0, transform: 'translateY(12px)' }, { opacity: 1, transform: 'none' }],
      { duration: 420 * speed(), delay: (30 + n * 28) * speed(), easing: EASE_OUT, fill: 'backwards' },
    );
    n += 1;
  }
  return n;
}

/** Brings in freshly drawn content: its cards and rows cascade, and a page without any lifts as one. */
export function animateIn(el) {
  if (!el || !motionOn()) return;
  const moved = cascade(el);
  const lift = el.id === 'view' && !moved;
  el.animate(
    lift ? [{ opacity: 0, transform: 'translateY(10px)' }, { opacity: 1, transform: 'none' }] : [{ opacity: 0 }, { opacity: 1 }],
    { duration: (lift ? PAGE_MS : FADE_MS) * speed(), easing: EASE_OUT },
  );
}

/** Runs a change that recolors the whole window as a crossfade. */
export function crossfade(change) {
  if (document.startViewTransition && motionOn()) document.startViewTransition(change);
  else change();
}

/** Hides `el` after it has slid away, instead of cutting it off. */
export function setHidden(el, hide) {
  if (hide && el.leaving) return;
  if (!hide) {
    el.leaving?.cancel();
    el.leaving = null;
    el.hidden = false;
    return;
  }
  if (el.hidden) return;
  if (!motionOn()) {
    el.hidden = true;
    return;
  }
  el.leaving = el.animate(
    [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateY(8px)' }],
    { duration: LEAVE_MS * speed(), easing: 'ease' },
  );
  el.leaving.onfinish = () => {
    el.hidden = true;
    el.leaving = null;
  };
}

// ---- Overlays: enter when opened, and leave as a ghost once closed -----------

const ghosts = document.createElement('div');
ghosts.id = 'ghosts';

function leave(node) {
  node.querySelectorAll?.('[id]').forEach((el) => el.removeAttribute('id'));
  node.classList.remove('layer-in');
  node.classList.add('leaving');
  ghosts.append(node);
  setTimeout(() => node.remove(), LEAVE_MS * speed() + 40);
}

/**
 * Overlays are drawn with innerHTML, so this is the one place that can see them open and close.
 * A batch with both removals and additions is a redraw of something already open, and stays still.
 */
export function watchLayers(ids) {
  document.body.append(ghosts);
  ids.forEach((id) => {
    const layer = document.getElementById(id);
    let wasOpen = false;
    let openedAt = 0;
    new MutationObserver((records) => {
      const isOpen = layer.childElementCount > 0;
      const opened = !wasOpen && isOpen;
      const closed = wasOpen && !isOpen;
      wasOpen = isOpen;
      if (!motionOn()) return;
      if (closed) {
        const removed = records.flatMap((r) => [...r.removedNodes]).filter((n) => n.nodeType === 1);
        leave(removed[removed.length - 1]);
      } else if (opened) {
        openedAt = performance.now();
        layer.firstElementChild.classList.add('layer-in');
      } else if (isOpen && performance.now() - openedAt < ENTER_MS * speed()) {
        // Redrawn mid-entrance (a list finished loading): carry on from the same point.
        layer.firstElementChild.style.setProperty('--entered', `${openedAt - performance.now()}ms`);
        layer.firstElementChild.classList.add('layer-in');
      }
    }).observe(layer, { childList: true });
  });
}

// ---- Sliding highlights in menus, tabs and segmented buttons -----------------

const lastSpot = new Map();

function slide(box) {
  const rail = box.matches('.rail');
  // Tab bars get an underline; the top bar's is thicker and set further in, as in ShowMyTemps.
  const tabs = rail || box.matches('.d-tabs');
  const inset = rail ? 12 : 8;
  const thick = rail ? 3 : 2;
  const on = box.querySelector(rail ? ':scope > .nav-item.on:not([data-a=toggleConsole])' : ':scope > button.on');
  let bar = box.querySelector(':scope > .slider');
  if (!on || !on.offsetWidth) {
    bar?.remove();
    return;
  }
  const fresh = !bar;
  if (fresh) {
    bar = document.createElement('i');
    bar.className = 'slider';
    box.prepend(bar);
  }
  const key = rail ? 'rail' : [...box.querySelectorAll(':scope > button')].map((b) => b.textContent).join('|');
  const to = tabs
    ? { x: on.offsetLeft + inset, y: on.offsetTop + on.offsetHeight - (rail ? thick : 1), w: on.offsetWidth - inset * 2, h: thick }
    : { x: on.offsetLeft, y: on.offsetTop, w: on.offsetWidth, h: on.offsetHeight };
  const place = (s) => {
    bar.style.transform = `translate(${s.x}px, ${s.y}px)`;
    bar.style.width = `${s.w}px`;
    bar.style.height = `${s.h}px`;
  };
  // Views redraw these elements, so a new bar starts from where the old one last was.
  const from = lastSpot.get(key);
  if (fresh) {
    bar.style.transition = 'none';
    place(from ?? to);
    void bar.offsetWidth;
    bar.style.transition = '';
  }
  place(to);
  lastSpot.set(key, to);
}

/** Colours a range input's track up to its value. */
export function fillRange(input) {
  const min = Number(input.min || 0);
  const max = Number(input.max || 100);
  input.style.setProperty('--fill', `${((Number(input.value) - min) / (max - min || 1)) * 100}%`);
}

export function syncSliders() {
  document.querySelectorAll('.seg, .d-tabs, .rail, .prefs-nav').forEach(slide);
  document.querySelectorAll('input[type=range]').forEach(fillRange);
}

let sliderFrame = 0;
const queueSliders = () => {
  sliderFrame ||= requestAnimationFrame(() => {
    sliderFrame = 0;
    syncSliders();
  });
};

export function startMotion() {
  document.addEventListener('input', (e) => { if (e.target.type === 'range') fillRange(e.target); });
  new MutationObserver(queueSliders).observe(document.body, { childList: true, subtree: true });
  addEventListener('resize', queueSliders);
  document.fonts.ready.then(queueSliders);

  // Idle loops must cost nothing while the player is somewhere else.
  const still = () => document.body.classList.toggle('still', !document.hasFocus());
  addEventListener('focus', still);
  addEventListener('blur', still);
  still();

  document.addEventListener('load', (e) => {
    if (e.target.tagName === 'IMG') e.target.classList.add('loaded');
  }, true);
  document.addEventListener('animationend', (e) => {
    if (e.animationName === 'shake') e.target.classList.remove('shake');
  });
}
