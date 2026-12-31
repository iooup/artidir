// The pictures behind Home, as the Mac app draws them: a dot to a cell, as
// large as the light there. Each is computed from where the cell stands and
// nothing else, so it is the same picture at any size of the window, and the
// same one the app shows.
"use strict";

const GROUNDS = (() => {
  const { sin, exp, abs, min, max, floor, pow, sqrt, hypot, trunc } = Math;
  const PITCH = 6, FILL = 0.92, LEAST = 0.1;

  /* 64-bit words as two halves: what a cell's own chance is made of */
  let H = 0, L = 0;
  const set = n => { H = floor(n / 4294967296) >>> 0; L = n >>> 0; };
  function times(h, l) {
    const a = L & 65535, b = L >>> 16, c = l & 65535, d = l >>> 16;
    const low = a * c, mid = b * c + (low >>> 16), mid2 = a * d + (mid & 65535);
    const high = b * d + floor(mid / 65536) + (mid2 >>> 16);
    H = (high + Math.imul(H, l) + Math.imul(L, h)) >>> 0;
    L = ((mid2 & 65535) << 16 | low & 65535) >>> 0;
  }
  const fold = n => { if (n === 32) { L = (L ^ H) >>> 0; return; } const l = (L >>> n | H << 32 - n) >>> 0; L = (L ^ l) >>> 0; H = (H ^ H >>> n) >>> 0; };
  function chance(x, y, salt = 0) {
    set(x); times(0x9E3779B9, 0x7F4A7C15);
    const h = H, l = L;
    set(salt); times(0x165667B1, 0x9E3779F9);
    const low = L + (y >>> 0);
    H = (H + (floor(y / 4294967296) >>> 0) + (low > 4294967295 ? 1 : 0)) >>> 0; L = low >>> 0;
    times(0xC2B2AE3D, 0x27D4EB4F);
    H = (H ^ h) >>> 0; L = (L ^ l) >>> 0;
    fold(29); times(0xBF58476D, 0x1CE4E5B9);
    fold(32); times(0x94D049BB, 0x133111EB);
    fold(29);
    return (H * 2097152 + (L >>> 11)) / 9007199254740992;
  }
  const ease = f => f * f * (3 - 2 * f);
  function line(x, salt = 0) { const i = floor(x), t = ease(x - i); return chance(i, 0, salt) * (1 - t) + chance(i + 1, 0, salt) * t; }
  function plane(x, y, salt = 0) {
    const i = floor(x), j = floor(y), tx = ease(x - i), ty = ease(y - j);
    return (chance(i, j, salt) * (1 - tx) + chance(i + 1, j, salt) * tx) * (1 - ty) + (chance(i, j + 1, salt) * (1 - tx) + chance(i + 1, j + 1, salt) * tx) * ty;
  }
  function layers(at, salt, octaves) { let sum = 0, weight = 0, scale = 1, part = 1; for (let o = 0; o < octaves; o++) { sum += at(scale, salt + o) * part; weight += part; scale *= 2; part /= 2; } return sum / weight; }
  const layered1 = (x, salt = 0, octaves = 4) => layers((s, n) => line(x * s, n), salt, octaves);
  const layered = (x, y, salt = 0, octaves = 4) => layers((s, n) => plane(x * s, y * s, n), salt, octaves);
  function peaks(x, spacing, salt) {
    const lot = floor(x / spacing);
    let best = 0;
    for (let l = lot - 2; l <= lot + 2; l++) best = max(best, 0.35 + 0.65 * chance(l, 1, salt) - abs(x - (l + 0.2 + 0.6 * chance(l, 0, salt)) * spacing) * (1 + 0.7 * chance(l, 2, salt)) / spacing);
    return max(0, best) + 0.05 * (layered1(x / 12, salt + 9) - 0.5);
  }
  const step = (from, to, x) => ease(max(0, min(1, (x - from) / (to - from))));
  const blend = (from, toward, t, x, y) => chance(trunc(x * 7.3), trunc(y * 5.1), 91) < t ? toward : from;

  /* each picture: its colors, and the light and color at a point, `y` up from the foot */
  const tide = (() => {
    const horizon = 150, sx = 560, sy = horizon + 30, sr = 46;
    const land = (x, y) => {
      const top = horizon + 46 - 70 * step(40, 300, x) + 10 * (layered1(x / 40, 5) - 0.5), foot = horizon + 40, lx = x - 128, ly = y - (foot + 126);
      const far = sqrt(lx * lx / 4 + ly * ly), rise = (y - foot) / 118;
      if (far < 6) return [1, 5];
      if (rise >= 0 && rise <= 1.02 && abs(lx) < 11 - 4 * rise) return [0, 4];
      if (y < top && x < 330) return [0, 4];
      if (lx > 6 && abs(ly + lx * 0.04) < 1 + lx * 0.035 && lx < 360) return [0.3 + 0.6 * (1 - lx / 360), 5];
      return far < 18 ? [0.5 + 0.45 * (1 - far / 18), 0] : null;
    };
    const boat = (x, y) => {
      const u = x - 330, v = y - (horizon - 10);
      return v >= 0 && v < 9 && abs(u) < 34 - (9 - v) * 1.4 || v >= 9 && v < 78 && abs(u) < 1.5 || v >= 13 && v < 74 && u > 3 && u < 4 + (74 - v) * 0.5 || v >= 16 && v < 66 && u < -3 && u > -4 - (66 - v) * 0.36;
    };
    return { title: "Tide", palette: ["#ffb25e", "#f0767a", "#a45e9c", "#5c4c94", "#2e3370", "#ffe7b0", "#2d5f86", "#183a5c"], cell(x, y) {
      const dx = x - sx, far = hypot(dx, y - sy), shore = land(x, y);
      if (shore) return shore;
      if (boat(x, y)) return [0, 4];
      if (y >= horizon) {
        if (far < sr) return [1, 5];
        const up = y - horizon, t = up / 460, glow = exp(-max(0, far - sr) / 70);
        let light = 0.82 - 0.7 * step(0, 1, t) + 0.35 * glow;
        let color = t < 0.12 ? blend(0, 1, t / 0.12, x, y) : t < 0.3 ? blend(1, 2, (t - 0.12) / 0.18, x, y) : t < 0.55 ? blend(2, 3, (t - 0.3) / 0.25, x, y) : blend(3, 4, min(1, (t - 0.55) / 0.35), x, y);
        if (glow > 0.45) color = blend(color, 0, (glow - 0.45) * 2, x, y);
        const band = step(50, 90, up) * (1 - step(230, 300, up)), cloud = band ? layered(x / 210, y / 16, 7) * band : 0;
        if (cloud > 0.5) {
          light = 0.22 + 0.5 * glow; color = cloud > 0.56 ? 3 : 2;
          if (layered(x / 210, (y - 7) / 16, 7) * band < 0.5) { color = 1; light = 0.62 + 0.3 * glow; }
        }
        return t > 0.6 && chance(trunc(x / 4.8), trunc(y / 7), 3) > 0.985 ? [0.9, 5] : [light, color];
      }
      const depth = (horizon - y) / horizon, swell = sin(y * 0.55 + layered(x / 60, y / 9, 11) * 7), path = sr * (0.7 + depth * 2.2), on = 1 - step(path * 0.4, path, abs(dx));
      if (on > 0 && swell > 0.1 - on * 0.5) return [(0.95 - depth * 0.35) * (0.55 + 0.45 * on), on > 0.6 ? 5 : 0];
      if (depth < 0.18 && swell > 0.55) return [0.55 - depth, blend(1, 2, depth * 5, x, y)];
      return [0.3 - depth * 0.16 + (swell > 0.86 ? 0.2 : 0), swell > 0.86 ? 6 : blend(6, 7, depth, x, y)];
    } };
  })();

  const ridges = (() => {
    const ranges = [[230, 140, 240, 5, 0.6], [165, 115, 180, 6, 0.36], [100, 85, 130, 7, 0.19], [36, 44, 100, 8, 0.07]];
    const pine = (x, y) => {
      const lot = floor(x / 24);
      for (let l = lot - 1; l <= lot + 1; l++) {
        if (chance(l, 0, 41) >= 0.6) continue;
        const middle = (l + 0.5) * 24 + (chance(l, 1, 41) - 0.5) * 12, up = y - (36 + 44 * peaks(middle, 100, 23) - 4), tall = 24 + 34 * chance(l, 2, 41);
        if (up >= 0 && up <= tall && abs(x - middle) < (tall - up) * 0.3 + 1.2) return true;
      }
      return false;
    };
    return { title: "Ridges", palette: ["#ffc58a", "#f29aa6", "#9e8cd0", "#4f63b0", "#fff1c8", "#c2aedd", "#8576be", "#4c4c94", "#232860"], cell(x, y) {
      for (let i = 3; i >= 0; i--) {
        const [base, height, spacing, color, light] = ranges[i];
        if (i === 3 && y < 150 && pine(x, y)) return [0.03, 8];
        if (y > base + height * 1.1) continue;
        const peak = peaks(x, spacing, 20 + i), top = base + height * peak;
        if (y >= top) continue;
        if (i === 0 && peak > 0.8 && top - y < (peak - 0.8) * height * 0.8) return [0.85, 4];
        const mist = i < 3 ? step(base + 30, base - 4, y) * (0.08 + 0.12 * layered(x / 80, y / 12, 31)) : 0;
        return [light + exp(-(top - y) / 8) * 0.1 + mist, mist > 0.16 ? blend(color, 2, 0.5, x, y) : color];
      }
      const far = hypot(x - 470, y - 300);
      if (far < 30) return [1, 4];
      const glow = exp(-max(0, far - 30) / 90), t = max(0, (y - 240) / 400);
      const color = t < 0.18 ? blend(0, 1, t / 0.18, x, y) : t < 0.45 ? blend(1, 2, (t - 0.18) / 0.27, x, y) : blend(2, 3, min(1, (t - 0.45) / 0.45), x, y);
      return [0.84 - 0.66 * step(0, 1, t) + 0.3 * glow, glow > 0.5 ? blend(color, 0, (glow - 0.5) * 2, x, y) : color];
    } };
  })();

  const aurora = (() => {
    const water = 110;
    const above = (x, y) => {
      const up = y - water, lot = floor(x / 13);
      if (up < 50) for (let l = lot - 1; l <= lot + 1; l++) {
        if (chance(l, 0, 71) >= 0.8) continue;
        const middle = (l + 0.5) * 13 + (chance(l, 1, 71) - 0.5) * 6, tall = 14 + 34 * pow(chance(l, 2, 71), 2);
        if (up >= 0 && up <= tall && abs(x - middle) < (tall - up) * 0.27 + 0.8) return [0, 6];
      }
      const peak = up < 165 ? peaks(x, 200, 72) : 0, ridge = water + 30 + 120 * peak;
      if (y < ridge) return peak > 0.7 && ridge - y < (peak - 0.7) * 96 ? [0.5, 7] : [0.03 + 0.1 * step(40, 4, up), 6];
      const rise = y - (300 + 56 * sin(x / 260 + 0.6) + 24 * sin(x / 97 + 2));
      const strength = rise < -14 ? 0 : step(-14, 0, rise) * exp(-max(0, rise) / (45 + 55 * layered1(x / 140, 74))) * (0.25 + 0.75 * min(1, pow(layered1(x / 13, 73, 3), 2) * 2.6));
      if (strength > 0.1) return [0.16 + 0.8 * strength, rise < 26 ? 2 : rise < 70 ? blend(2, 3, (rise - 26) / 44, x, y) : blend(3, 4, (rise - 70) / 50, x, y)];
      if (chance(trunc(x / PITCH), trunc(y / PITCH), 75) > 0.988) return [0.3 + 0.5 * chance(trunc(x), trunc(y), 76), 5];
      const t = min(1, up / 420), glow = 0.14 * exp(-abs(rise) / 110);
      return [0.34 - 0.24 * step(0, 1, t) + glow, glow > 0.07 ? blend(1, 3, glow * 3, x, y) : blend(1, 0, t, x, y)];
    };
    return { title: "Aurora", palette: ["#0f1c40", "#2e5288", "#5cf2a6", "#3cc8c8", "#b06ce6", "#e8f0ff", "#24345c", "#a8c0e4"], cell(x, y) {
      if (y >= water) return above(x, y);
      const ripple = sin(y * 1.2 + layered(x / 50, y / 5, 61) * 6);
      if (ripple > 0.86) return [0.12, 1];
      const [light, color] = above(x + ripple * 2, 2 * water - y);
      return [min(1, light) * 0.68, color];
    } };
  })();

  const stars = (() => {
    const dunes = [[150, 50, 300, 81], [95, 46, 230, 82], [40, 42, 170, 83]];
    const crest = (i, x) => { const [base, height, wide, salt] = dunes[i]; return base + height * (sin(x / wide * 2 + salt) * 0.5 + 0.5) + 22 * (layered1(x / (wide * 0.7), salt, 2) - 0.5); };
    const foot = crest(2, 250) - 3;
    return { title: "Stars", palette: ["#0e1536", "#2a3a7c", "#8a7fc6", "#fff4d6", "#b4a2d0", "#3a3668", "#15142e"], cell(x, y) {
      const u = x - 250, v = y - foot;
      if (v >= 0 && v < 44 && abs(u + v * 0.14) < 2.4 || pow(u + 3, 2) / 2304 + pow(v - 50, 2) / 81 < 1) return [0.02, 6];
      if (y < 215) for (let i = 2; i >= 0; i--) {
        const top = crest(i, x);
        if (y >= top) continue;
        const lit = max(0, min(1, 0.45 - (crest(i, x + 3) - crest(i, x - 3)) / 6 * 4));
        const light = 0.1 + 0.4 * lit - i / 2 * 0.05 + (lit > 0.5 ? 0.14 : -0.06) * exp(-(top - y) / 7) + (sin(x * 0.35 + y * 1.5 + plane(x / 30, i) * 4) > 0.8 ? 0.05 : 0) - step(dunes[i][0] + 10, dunes[i][0] - 30, y) * 0.08;
        return [light, blend(5, 4, lit, x, y)];
      }
      const far = hypot(x - 820, y - 430);
      if (far < 30 && hypot(x - 834, y - 438) > 27) return [1, 3];
      const glow = exp(-max(0, far - 30) / 70) * 0.22, along = x * 0.42 + y * 0.9, across = (y - (520 - x * 0.45)) / 74;
      const band = exp(-across * across) * (0.55 + 0.45 * layered(along / 60, across * 2, 84)), column = trunc(x / PITCH), row = trunc(y / PITCH);
      if (chance(column, row, 86) > 0.99 - band * 0.05) return [0.3 + 0.6 * pow(chance(column, row, 87), 2), 3];
      if (band > 0.3 && layered(along / 40, across * 3, 85) >= 0.4) return [0.16 + 0.3 * band + glow, 2];
      const t = min(1, (y - 150) / 460);
      return [0.24 - 0.13 * t + glow, blend(1, 0, t, x, y)];
    } };
  })();

  const skyline = (() => {
    const water = 110;
    const tower = (row, lot) => {
      const width = row ? 42 : 30, mast = chance(lot, row, 94) > 0.86;
      return [lot * width + chance(lot, row, 92) * 6, width - 4 - chance(lot, row, 93) * 8, (row ? 26 + 140 * pow(chance(lot, row, 96), 1.6) : 60 + 120 * chance(lot, row, 95)) + (mast ? 80 : 0), mast];
    };
    const above = (x, y) => {
      const up = y - water, column = trunc(x / PITCH), row = trunc(y / PITCH);
      if (up < 300) for (const depth of [1, 0]) {
        const lot = floor(x / (depth ? 42 : 30)), [left, wide, tall, mast] = tower(depth, lot);
        if (x < left || x >= left + wide) continue;
        if (mast && abs(x - (left + wide / 2)) < 2 && up >= tall && up < tall + 36) return up > tall + 30 ? [0.95, 7] : [depth ? 0.03 : 0.24, depth ? 5 : 4];
        if (up >= tall) continue;
        if (!depth) return [chance(column, row, 97) > 0.92 ? 0.46 : 0.24, 4];
        const edge = x - left < 4 || left + wide - x < 4 || tall - up < 6;
        return !edge && column % 2 === 1 && row % 2 === 0 && chance(column, row, 98 + (lot & 7)) > 0.5 ? [0.8, 6] : [0.03, 5];
      }
      const glow = exp(-abs(x - 700) / 260) * exp(-up / 90) * 0.3, t = min(1, up / 460);
      if (t > 0.6 && chance(column, row, 99) > 0.992) return [0.6, 6];
      return [0.78 - 0.62 * step(0, 1, t) + glow, t < 0.15 ? blend(0, 1, t / 0.15, x, y) : t < 0.45 ? blend(1, 2, (t - 0.15) / 0.3, x, y) : blend(2, 3, min(1, (t - 0.45) / 0.4), x, y)];
    };
    return { title: "Skyline", palette: ["#ff9e6b", "#d66c8a", "#6a4c9c", "#24285e", "#5a4880", "#14172e", "#ffd38a", "#ff5a5a"], cell(x, y) {
      if (y >= water) return above(x, y);
      const ripple = sin(y * 1.1 + layered(x / 30, y / 4, 91) * 5);
      if (ripple > 0.86) return [0.1, 3];
      const [light, color] = above(x + ripple * 2, 2 * water - y);
      return [min(1, light) * 0.55, color];
    } };
  })();

  /* a picture on a canvas `wide` by `tall`, its foot `lift` above the canvas's */
  function draw(canvas, name, wide, tall, lift = 0) {
    const ground = all[name], scale = min(2, devicePixelRatio || 1), foot = tall - lift, columns = Math.ceil(wide / PITCH), rows = Math.ceil(foot / PITCH);
    canvas.width = wide * scale; canvas.height = tall * scale;
    const pen = canvas.getContext("2d"), paths = ground.palette.map(() => new Path2D());
    pen.scale(scale, scale);
    for (let row = 0; row < rows; row++) {
      const strength = max(0.4, min(1, 1 - (row - rows * 0.6) / 10));
      for (let column = 0; column < columns; column++) {
        const x = (column + 0.5) * PITCH, y = (row + 0.5) * PITCH, [light, color] = ground.cell(x, y);
        const size = sqrt(max(0, min(1, light)) * strength) * FILL;
        if (size < LEAST) continue;
        paths[color].moveTo(x + size * PITCH / 2, foot - y);
        paths[color].arc(x, foot - y, size * PITCH / 2, 0, 7);
      }
    }
    paths.forEach((path, i) => { pen.fillStyle = ground.palette[i]; pen.fill(path); });
  }
  const all = { tide, ridges, aurora, stars, skyline };
  return { all, draw, chance };
})();
