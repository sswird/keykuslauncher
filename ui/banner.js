// Every profile gets its own small pixel landscape, generated from its id.

const BIOMES = [
  { name: 'plains', sky: ['#3f8fdc', '#62a9e8', '#8cc4f0', '#b7dcf5'], far: '#7f9dc4', mid: '#5b8f73', top: '#71c044', topDark: '#4f9a31', dirt: '#8b5e3a', dirtDark: '#6f4a2d', stone: '#6e7078', leaf: '#2f8a3a', leafDark: '#226b2d', trunk: '#6a4628', sun: '#ffe680', clouds: '#ffffff', trees: 0.16 },
  { name: 'forest', sky: ['#2f7a9c', '#4b98ad', '#79b9b9', '#b1d6c0'], far: '#5c8c86', mid: '#336b4f', top: '#4f9e3a', topDark: '#3a7d2c', dirt: '#6f4c30', dirtDark: '#583b25', stone: '#5e6168', leaf: '#1f6b34', leafDark: '#154f26', trunk: '#4f3620', sun: '#fff0a8', clouds: '#e8f6ee', trees: 0.42 },
  { name: 'desert', sky: ['#e8894a', '#f2a65c', '#f8c67a', '#fde3a3'], far: '#cf8f5e', mid: '#d6a765', top: '#ecd18b', topDark: '#d9b871', dirt: '#d4b06a', dirtDark: '#bb9555', stone: '#a98a58', leaf: '#3f8a4a', leafDark: '#2f6c39', trunk: '#3f8a4a', sun: '#fff4c2', clouds: '#fff0d6', trees: 0.07, cactus: true },
  { name: 'snow', sky: ['#6d8fc4', '#8fadd6', '#b6cde6', '#dde9f4'], far: '#a9bbd6', mid: '#8fa7c2', top: '#f4f8fc', topDark: '#d1dfec', dirt: '#7d6a5c', dirtDark: '#655548', stone: '#7a8088', leaf: '#3f6f5e', leafDark: '#2f5849', trunk: '#54402e', sun: '#fdfbe6', clouds: '#ffffff', trees: 0.2, snowCaps: true },
  { name: 'night', sky: ['#0c1233', '#16205a', '#27347e', '#47509c'], far: '#2a3468', mid: '#1f3a4f', top: '#3a7a4a', topDark: '#2a5c38', dirt: '#4a3528', dirtDark: '#3a291f', stone: '#3f4150', leaf: '#1c4f3a', leafDark: '#123a2a', trunk: '#3a2a1c', sun: '#e8ecff', clouds: '#5a6cab', trees: 0.18, night: true },
  { name: 'cherry', sky: ['#7a6fd0', '#a58fe0', '#dcaee2', '#fbd2dc'], far: '#b995d6', mid: '#d68cb8', top: '#86c95a', topDark: '#65a943', dirt: '#8b5e3a', dirtDark: '#6f4a2d', stone: '#7a7482', leaf: '#f2a4c4', leafDark: '#d9799f', trunk: '#5c3a34', sun: '#fff0d0', clouds: '#fff0f6', trees: 0.3 },
  { name: 'nether', sky: ['#1a0509', '#340a10', '#5c1212', '#9a2614'], far: '#451012', mid: '#6a1a18', top: '#8a2a2a', topDark: '#6a1f22', dirt: '#5e1d1f', dirtDark: '#481517', stone: '#35121a', leaf: '#c23c2a', leafDark: '#8e2a20', trunk: '#3f1220', sun: '#ff9a3c', clouds: '#6a2018', trees: 0.14, lava: true, night: true },
  { name: 'coast', sky: ['#2f97d8', '#58b4e6', '#90d2f0', '#d0ecf6'], far: '#88b4cc', mid: '#6ca89a', top: '#e8d89a', topDark: '#cfbd7c', dirt: '#c7ab6c', dirtDark: '#ab9056', stone: '#8d8a84', leaf: '#3a9a4a', leafDark: '#2a7a3a', trunk: '#7a5834', sun: '#fff2a0', clouds: '#ffffff', trees: 0.1, water: '#2878c8', waterDark: '#1f62ab' },
];

function hashOf(text) {
  let h = 2166136261;
  for (const c of String(text)) {
    h ^= c.codePointAt(0);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

function randomFrom(seed) {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** A smooth 1-D curve made of a few sine waves with random phases. */
function curve(rand, amplitude, base) {
  const waves = [0, 1, 2].map((i) => ({ f: (0.012 + rand() * 0.02) * (i + 1) * 1.7, p: rand() * 6.28, a: amplitude / (i + 1) }));
  return (x) => base + waves.reduce((sum, w) => sum + Math.sin(x * w.f + w.p) * w.a, 0);
}

function paintSky(g, b, w, h, rand) {
  const band = Math.ceil(h / b.sky.length);
  b.sky.forEach((color, i) => {
    g.fillStyle = color;
    g.fillRect(0, i * band * 0.72, w, h);
  });
  // A dithered seam between bands, the way old games faked a gradient.
  b.sky.forEach((color, i) => {
    if (!i) return;
    const y = Math.round(i * band * 0.72);
    g.fillStyle = b.sky[i - 1];
    for (let x = 0; x < w; x += 2) g.fillRect(x + (i % 2), y, 1, 1);
    g.fillStyle = color;
    for (let x = 1; x < w; x += 2) g.fillRect(x, y - 1, 1, 1);
  });
  if (b.night) {
    g.fillStyle = '#ffffff';
    for (let i = 0; i < w / 5; i++) g.fillRect(Math.floor(rand() * w), Math.floor(rand() * h * 0.5), 1, 1);
  }
  const size = 12;
  const sx = Math.floor(w * (0.55 + rand() * 0.35));
  const sy = Math.floor(h * (0.06 + rand() * 0.14));
  g.fillStyle = b.sun;
  g.globalAlpha = 0.25;
  g.fillRect(sx - 3, sy - 3, size + 6, size + 6);
  g.globalAlpha = 1;
  g.fillRect(sx, sy, size, size);
}

function paintRidge(g, color, heightAt, w, h) {
  g.fillStyle = color;
  for (let x = 0; x < w; x += 2) {
    const y = Math.round(heightAt(x) / 2) * 2;
    g.fillRect(x, y, 2, h - y);
  }
}

function paintTree(g, b, x, ground, rand) {
  if (b.cactus) {
    const tall = 5 + Math.floor(rand() * 4);
    g.fillStyle = b.leaf;
    g.fillRect(x, ground - tall, 2, tall);
    g.fillRect(x - 2, ground - tall + 2, 2, 1);
    g.fillRect(x - 2, ground - tall, 1, 2);
    g.fillRect(x + 2, ground - tall + 3, 2, 1);
    g.fillRect(x + 3, ground - tall + 1, 1, 2);
    return;
  }
  const tall = 5 + Math.floor(rand() * 5);
  g.fillStyle = b.trunk;
  g.fillRect(x, ground - tall, 2, tall);
  const top = ground - tall - 5;
  g.fillStyle = b.leafDark;
  g.fillRect(x - 4, top + 3, 10, 5);
  g.fillStyle = b.leaf;
  g.fillRect(x - 3, top + 1, 8, 5);
  g.fillRect(x - 1, top, 4, 2);
}

function paintGround(g, b, w, h, rand) {
  const heightAt = curve(rand, h * 0.07, h * 0.72);
  const heights = [];
  for (let x = 0; x < w; x += 2) heights[x / 2] = Math.round(heightAt(x) / 2) * 2;
  const sea = b.water ? Math.round(h * 0.76) : null;

  for (let x = 0; x < w; x += 2) {
    const y = heights[x / 2];
    g.fillStyle = b.dirt;
    g.fillRect(x, y, 2, h - y);
    g.fillStyle = b.stone;
    g.fillRect(x, y + 12 + Math.floor(rand() * 3) * 2, 2, h);
    g.fillStyle = b.topDark;
    g.fillRect(x, y + 2, 2, 2);
    g.fillStyle = b.top;
    g.fillRect(x, y, 2, 2);
    if (rand() < 0.3) {
      g.fillStyle = b.dirtDark;
      g.fillRect(x, y + 5 + Math.floor(rand() * 6), 2, 2);
    }
  }
  if (sea !== null || b.lava) {
    const level = sea ?? Math.round(h * 0.8);
    for (let x = 0; x < w; x += 2) {
      const y = heights[x / 2];
      if (y <= level) continue;
      g.fillStyle = b.lava ? '#f07a1e' : b.water;
      g.fillRect(x, level, 2, y - level + 2);
      g.fillStyle = b.lava ? '#ffc247' : b.waterDark;
      if (x % 8 < 4) g.fillRect(x, level, 2, 1);
    }
  }
  for (let x = 6; x < w - 6; x += 2) {
    const y = heights[x / 2];
    if (rand() < b.trees * 0.32 && (sea === null || y < sea)) {
      paintTree(g, b, x, y, rand);
      x += 10;
    }
  }
}

function makeClouds(b, w, h, rand) {
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  const g = c.getContext('2d');
  g.fillStyle = b.clouds;
  for (let i = 0; i < 7; i++) {
    const x = Math.floor(rand() * (w - 40));
    const y = Math.floor(4 + rand() * h * 0.28);
    const size = 18 + Math.floor(rand() * 24);
    g.globalAlpha = 0.72;
    g.fillRect(x, y + 3, size, 4);
    g.fillRect(x + 4, y, size - 12, 4);
    g.fillRect(x + size * 0.4, y - 2, size * 0.3, 3);
  }
  return c;
}

export function biomeFor(seed) {
  return BIOMES[hashOf(seed) % BIOMES.length];
}

function paint(canvas, seed) {
  const { width: w, height: h } = canvas;
  const g = canvas.getContext('2d');
  g.imageSmoothingEnabled = false;
  const biome = biomeFor(seed);
  const rand = randomFrom(hashOf(`${seed}:scene`));
  paintSky(g, biome, w, h, rand);
  paintRidge(g, biome.far, curve(rand, h * 0.12, h * 0.42), w, h);
  if (biome.snowCaps) {
    const peak = curve(rand, h * 0.06, h * 0.46);
    g.fillStyle = '#eef3fa';
    for (let x = 0; x < w; x += 2) g.fillRect(x, Math.round(peak(x) / 2) * 2, 2, 2);
  }
  paintRidge(g, biome.mid, curve(rand, h * 0.1, h * 0.58), w, h);
  paintGround(g, biome, w, h, rand);
}

/** Paints every banner placed since the last call; hero banners also get drifting clouds. */
export function hydrateBanners(root = document) {
  root.querySelectorAll('canvas[data-banner]:not([data-done])').forEach((canvas) => {
    canvas.dataset.done = '1';
    paint(canvas, canvas.dataset.banner);
  });
  // Real game art goes over the generated scene; if it's not on this PC yet, the scene stays.
  root.querySelectorAll('img[data-art]:not([data-done])').forEach((img) => {
    img.dataset.done = '1';
    img.onerror = () => img.remove();
    img.src = img.dataset.art;
  });
  root.querySelectorAll('[data-clouds]:not([data-done])').forEach((el) => {
    el.dataset.done = '1';
    const seed = el.dataset.clouds;
    const clouds = makeClouds(biomeFor(seed), 320, 120, randomFrom(hashOf(`${seed}:clouds`)));
    el.style.backgroundImage = `url(${clouds.toDataURL()})`;
  });
}
