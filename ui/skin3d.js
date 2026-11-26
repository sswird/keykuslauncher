// The player model, drawn with WebGL so edges meet exactly and pixels stay crisp.
import { loadImage } from './core.js';

const VERTEX = `
attribute vec3 position;
attribute vec2 uv;
attribute vec3 normal;
uniform mat4 model;
uniform mat4 camera;
varying vec2 texel;
varying float light;
void main() {
  texel = uv;
  vec3 facing = normalize(mat3(model) * normal);
  light = 0.66 + 0.34 * max(dot(facing, normalize(vec3(0.3, 0.75, 0.85))), 0.0);
  gl_Position = camera * model * vec4(position, 1.0);
}`;

const FRAGMENT = `
precision mediump float;
uniform sampler2D skin;
varying vec2 texel;
varying float light;
void main() {
  vec4 color = texture2D(skin, texel);
  if (color.a < 0.5) discard;
  gl_FragColor = vec4(color.rgb * light, 1.0);
}`;

const FIELD_OF_VIEW = (22 * Math.PI) / 180;
const MODEL_HEIGHT = 32;
const MODEL_WIDTH = 24;
const START_ANGLE = -0.42;

// ---- Matrices (column-major) -------------------------------------------------

const multiply = (a, b) => {
  const out = new Float32Array(16);
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      out[c * 4 + r] = a[r] * b[c * 4] + a[r + 4] * b[c * 4 + 1] + a[r + 8] * b[c * 4 + 2] + a[r + 12] * b[c * 4 + 3];
    }
  }
  return out;
};
const translate = (x, y, z) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
const rotateX = (t) => [1, 0, 0, 0, 0, Math.cos(t), Math.sin(t), 0, 0, -Math.sin(t), Math.cos(t), 0, 0, 0, 0, 1];
const rotateY = (t) => [Math.cos(t), 0, -Math.sin(t), 0, 0, 1, 0, 0, Math.sin(t), 0, Math.cos(t), 0, 0, 0, 0, 1];
const rotateZ = (t) => [Math.cos(t), Math.sin(t), 0, 0, -Math.sin(t), Math.cos(t), 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const perspective = (fov, aspect, near, far) => {
  const f = 1 / Math.tan(fov / 2);
  return [f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) / (near - far), -1, 0, 0, (2 * far * near) / (near - far), 0];
};

// ---- Geometry ---------------------------------------------------------------

/** Where each face of a box lives on the texture, in Minecraft's layout. */
const uvOf = (u, v, w, h, d) => ({
  top: [u + d, v, w, d],
  bottom: [u + d + w, v, w, d],
  right: [u, v + d, d, h],
  front: [u + d, v + d, w, h],
  left: [u + d + w, v + d, d, h],
  back: [u + d + w + d, v + d, w, h],
});

/** Appends one box. Corners run top-left, top-right, bottom-right, bottom-left as seen from outside. */
function addBox(out, rects, { size: [w, h, d], center: [cx, cy, cz], inflate = 0, flip = false, texture: [texW, texH] }) {
  const [x0, x1] = [cx - w / 2 - inflate, cx + w / 2 + inflate];
  const [y0, y1] = [cy - h / 2 - inflate, cy + h / 2 + inflate];
  const [z0, z1] = [cz - d / 2 - inflate, cz + d / 2 + inflate];
  const faces = [
    [rects.front, [0, 0, 1], [[x0, y1, z1], [x1, y1, z1], [x1, y0, z1], [x0, y0, z1]]],
    [rects.back, [0, 0, -1], [[x1, y1, z0], [x0, y1, z0], [x0, y0, z0], [x1, y0, z0]]],
    [flip ? rects.left : rects.right, [-1, 0, 0], [[x0, y1, z0], [x0, y1, z1], [x0, y0, z1], [x0, y0, z0]]],
    [flip ? rects.right : rects.left, [1, 0, 0], [[x1, y1, z1], [x1, y1, z0], [x1, y0, z0], [x1, y0, z1]]],
    [rects.top, [0, 1, 0], [[x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1]]],
    [rects.bottom, [0, -1, 0], [[x0, y0, z1], [x1, y0, z1], [x1, y0, z0], [x0, y0, z0]]],
  ];
  for (const [[u, v, uw, vh], normal, corners] of faces) {
    const [left, right] = flip ? [u + uw, u] : [u, u + uw];
    const uvs = [[left, v], [right, v], [right, v + vh], [left, v + vh]];
    // Two triangles per face; a hair inside the texel edges so neighbours never bleed in.
    for (const i of [0, 3, 2, 0, 2, 1]) {
      out.push(...corners[i], (uvs[i][0] + (i === 0 || i === 3 ? 0.002 : -0.002) * (flip ? -1 : 1)) / texW, (uvs[i][1] + (i < 2 ? 0.002 : -0.002)) / texH, ...normal);
    }
  }
}

function buildParts(skin, cape, slim) {
  const legacy = skin && skin.height === skin.width / 2;
  const texture = [64, legacy ? 32 : 64];
  const armW = slim ? 3 : 4;
  const vertices = [];
  const parts = [];

  const part = (name, pivot, boxes, usesCape = false) => {
    const first = vertices.length / 8;
    boxes.forEach(([rects, options]) => addBox(vertices, rects, { texture: usesCape ? [64, 32] : texture, ...options }));
    parts.push({ name, pivot, first, count: vertices.length / 8 - first, usesCape });
  };
  // Second-layer boxes exist only on modern skins, and a mannequin has none at all.
  const overlay = (u, v, size, center, inflate = 0.25) => (skin && !legacy ? [[uvOf(u, v, ...size), { size, center, inflate }]] : []);

  const headSize = [8, 8, 8];
  const hat = skin ? [[uvOf(32, 0, 8, 8, 8), { size: headSize, center: [0, 4, 0], inflate: 0.5 }]] : [];
  part('head', [0, 24, 0], [[uvOf(0, 0, 8, 8, 8), { size: headSize, center: [0, 4, 0] }], ...hat]);

  const bodySize = [8, 12, 4];
  part('body', [0, 18, 0], [[uvOf(16, 16, 8, 12, 4), { size: bodySize, center: [0, 0, 0] }], ...overlay(16, 32, bodySize, [0, 0, 0])]);

  const armSize = [armW, 12, 4];
  const armCenter = [0, -4, 0];
  const rightArm = uvOf(40, 16, armW, 12, 4);
  part('rightArm', [-(4 + armW / 2), 22, 0], [[rightArm, { size: armSize, center: armCenter }], ...overlay(40, 32, armSize, armCenter)]);
  part('leftArm', [4 + armW / 2, 22, 0], legacy
    ? [[rightArm, { size: armSize, center: armCenter, flip: true }]]
    : [[uvOf(32, 48, armW, 12, 4), { size: armSize, center: armCenter }], ...overlay(48, 48, armSize, armCenter)]);

  const legSize = [4, 12, 4];
  const legCenter = [0, -6, 0];
  const rightLeg = uvOf(0, 16, 4, 12, 4);
  part('rightLeg', [-2, 12, 0], [[rightLeg, { size: legSize, center: legCenter }], ...overlay(0, 32, legSize, legCenter)]);
  part('leftLeg', [2, 12, 0], legacy
    ? [[rightLeg, { size: legSize, center: legCenter, flip: true }]]
    : [[uvOf(16, 48, 4, 12, 4), { size: legSize, center: legCenter }], ...overlay(0, 48, legSize, legCenter)]);

  if (cape) part('cape', [0, 24, -2.1], [[uvOf(0, 0, 10, 16, 1), { size: [10, 16, 1], center: [0, -8, 0] }]], true);
  return { vertices: new Float32Array(vertices), parts };
}

/** How each limb sits at time `t` (seconds): a resting sway, not a walk. */
function pose(name, t) {
  const sway = Math.sin(t * 1.3);
  switch (name) {
    case 'head': return multiply(rotateY(Math.sin(t * 0.55) * 0.14), rotateX(Math.sin(t * 0.8) * 0.03));
    case 'rightArm': return multiply(rotateZ(-0.05 - sway * 0.015), rotateX(sway * 0.05));
    case 'leftArm': return multiply(rotateZ(0.05 + sway * 0.015), rotateX(-sway * 0.05));
    case 'cape': return multiply(rotateY(Math.PI), rotateX(-0.16 - sway * 0.03));
    default: return translate(0, 0, 0);
  }
}

// ---- Drawing ----------------------------------------------------------------

function shader(gl, type, source) {
  const s = gl.createShader(type);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  return s;
}

function texture(gl, source) {
  const t = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, t);
  if (source) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
  else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([141, 141, 151, 255]));
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  return t;
}

/**
 * Mounts a model into `stage`; returns a function that stops it.
 * `skinUrl` may be a promise, for textures that first have to be fetched.
 */
export function mountSkin(stage, { skinUrl, capeUrl, slim }) {
  stage.innerHTML = '';
  const canvas = document.createElement('canvas');
  stage.append(canvas);
  const gl = canvas.getContext('webgl', { alpha: true, antialias: true });
  if (!gl) return () => {};

  const program = gl.createProgram();
  gl.attachShader(program, shader(gl, gl.VERTEX_SHADER, VERTEX));
  gl.attachShader(program, shader(gl, gl.FRAGMENT_SHADER, FRAGMENT));
  gl.linkProgram(program);
  gl.useProgram(program);
  gl.enable(gl.DEPTH_TEST);
  gl.enable(gl.CULL_FACE);
  gl.clearColor(0, 0, 0, 0);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
  const modelAt = gl.getUniformLocation(program, 'model');
  const cameraAt = gl.getUniformLocation(program, 'camera');

  let alive = true;
  let scene = null;
  let angle = START_ANGLE;
  let spin = 0;
  let dragging = false;
  let lastX = 0;

  Promise.all([
    Promise.resolve(skinUrl).then((url) => (url ? loadImage(url).catch(() => null) : null)),
    capeUrl ? loadImage(capeUrl).catch(() => null) : null,
  ]).then(([skin, cape]) => {
    if (!alive) return;
    const { vertices, parts } = buildParts(skin, cape, slim);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, vertices, gl.STATIC_DRAW);
    [['position', 3, 0], ['uv', 2, 12], ['normal', 3, 20]].forEach(([name, size, offset]) => {
      const at = gl.getAttribLocation(program, name);
      gl.enableVertexAttribArray(at);
      gl.vertexAttribPointer(at, size, gl.FLOAT, false, 32, offset);
    });
    scene = { parts, skin: texture(gl, skin), cape: cape ? texture(gl, cape) : null };
  });

  const resize = () => {
    const ratio = devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.round(stage.clientWidth * ratio));
    canvas.height = Math.max(1, Math.round(stage.clientHeight * ratio));
    gl.viewport(0, 0, canvas.width, canvas.height);
    // Resizing wipes the canvas; draw again now, as the loop skips frames while the window is in the background.
    if (scene) draw(clock);
  };
  const observer = new ResizeObserver(resize);
  observer.observe(stage);
  resize();

  const draw = (t) => {
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!scene) return;
    const aspect = canvas.width / canvas.height;
    // Far enough that the whole body fits whichever way the stage is shaped.
    const fit = Math.max((MODEL_HEIGHT * 0.56), (MODEL_WIDTH * 0.56) / aspect);
    const distance = fit / Math.tan(FIELD_OF_VIEW / 2);
    const projection = perspective(FIELD_OF_VIEW, aspect, 1, distance * 4);
    const view = multiply(translate(0, -MODEL_HEIGHT / 2, -distance), rotateX(0.1));
    gl.uniformMatrix4fv(cameraAt, false, multiply(projection, view));

    const body = rotateY(angle + (dragging ? 0 : Math.sin(t * 0.4) * 0.12));
    let bound = null;
    for (const p of scene.parts) {
      const tex = p.usesCape ? scene.cape : scene.skin;
      if (tex !== bound) {
        gl.bindTexture(gl.TEXTURE_2D, tex);
        bound = tex;
      }
      gl.uniformMatrix4fv(modelAt, false, multiply(multiply(body, translate(...p.pivot)), pose(p.name, t)));
      gl.drawArrays(gl.TRIANGLES, p.first, p.count);
    }
  };

  const down = (e) => {
    dragging = true;
    lastX = e.clientX;
    spin = 0;
    stage.setPointerCapture(e.pointerId);
  };
  const move = (e) => {
    if (!dragging) return;
    spin = (e.clientX - lastX) * 0.012;
    angle += spin;
    lastX = e.clientX;
  };
  const up = () => { dragging = false; };
  stage.addEventListener('pointerdown', down);
  stage.addEventListener('pointermove', move);
  stage.addEventListener('pointerup', up);

  let clock = 0;
  let last = performance.now();
  let lastDraw = 0;
  const stop = () => {
    alive = false;
    clearInterval(firstPaint);
    observer.disconnect();
    gl.getExtension('WEBGL_lose_context')?.loseContext();
  };
  const frame = (now) => {
    if (!alive) return;
    // The page was replaced: nothing will call stop, so the loop ends itself.
    if (!stage.isConnected) {
      stop();
      return;
    }
    const dt = Math.min((now - last) / 1000, 0.1);
    last = now;
    // No loop work while the window is in the background.
    if (!document.body.classList.contains('still')) {
      if (document.documentElement.dataset.motion !== 'off') clock += dt;
      if (!dragging) {
        angle += spin;
        spin *= 0.92;
      }
      // The idle sway is slow, so 30 frames a second is plenty unless the model is being turned.
      const busy = dragging || Math.abs(spin) > 0.0005;
      if (busy || now - lastDraw >= 32) {
        draw(clock);
        lastDraw = now;
      }
    }
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
  // The background check above would otherwise leave an unfocused window blank.
  const firstPaint = setInterval(() => { if (scene) { clearInterval(firstPaint); draw(clock); } }, 50);

  return stop;
}
