// Each painter builds its scenery once. Coordinates are in 64 × 44 tiles.
function brush(ctx) {
  ctx.imageSmoothingEnabled = false;
  return (color, x, y, w = 1, h = 1) => {
    ctx.fillStyle = color;
    ctx.fillRect(x, y, w, h);
  };
}

export function paint(canvas, name) {
  const layer = document.createElement("canvas");
  canvas.width = layer.width = 64;
  canvas.height = layer.height = 44;
  const ctx = canvas.getContext("2d");
  const frame = scenes[name](brush(layer.getContext("2d")), brush(ctx));
  return time => {
    ctx.drawImage(layer, 0, 0);
    frame(time);
  };
}

function fireplace(base, dot) {
  base("#120d0a", 0, 0, 64, 44);
  for (let row = 0; row < 10; row++) {
    for (let x = row % 2 ? -6 : 0; x < 64; x += 12)
      base((x + row) % 3 ? "#211712" : "#291b15", x, row * 4, 11, 3);
  }
  base("#110b09", 9, 12, 46, 26);
  for (let i = 0; i < 5; i++) {
    for (const x of [10, 47]) {
      base(i % 2 ? "#39312c" : "#453832", x, 14 + i * 5, 7, 4);
      base("#59483c", x, 14 + i * 5, 7);
    }
    base("#39312c", 17 + 6 * i, 14, 5, 4);
  }
  for (let row = 0; row < 4; row++) {
    for (let x = 19; x < 45; x += 9)
      base(row < 2 ? "#20110e" : "#351810", x, 19 + row * 4, 8, 3);
  }
  base("#432719", 7, 10, 50, 4);
  base("#814923", 6, 9, 52);
  base("#60371f", 6, 10, 52, 2);
  base("#291711", 11, 12, 42);
  base("#e7ba75", 13, 5, 3, 4);
  base("#fff3ba", 13, 5, 2);
  base("#79271e", 49, 6, 4, 2);
  base("#211712", 51, 6, 1);
  base("#952f24", 46, 5, 5, 4);
  base("#e47743", 46, 5, 5);
  base("#5d1d19", 49, 6, 2, 3);
  base("#17100c", 0, 38, 64, 6);
  base("#49362a", 6, 38, 52, 2);
  base("#30231b", 7, 40, 50, 2);
  for (let x = 20; x < 46; x += 12) base("#211712", x, 39, 1, 3);

  const wave = [0, 1, 2, 1, 0, -1, -2, -1];
  const tongues = [[23, 9], [28, 12], [33, 14], [37, 10], [41, 11]];
  const fire = ["#a82913", "#f35c18", "#ff921e", "#ffc14a", "#fff3ba"];
  return time => {
    const t = Math.floor(time * 8);
    const bright = wave[(t >> 1) & 7] > 0;
    dot("#ff921e", 14 + (t % 9 === 2 ? 1 : 0), 2, 1, 2);
    dot("#fff3ba", 14, 3, 1, 2);
    for (let i = 0; i < 4; i++) {
      const color = i < 2 ? "#452218" : bright ? "#89401e" : "#72351b";
      dot(color, 17, 19 + i * 5, 2, 4);
      dot(color, 45, 19 + i * 5, 2, 4);
    }
    dot(bright ? "#ae5727" : "#994822", 16, 38, 32);
    dot(bright ? "#63361e" : "#55301c", 24, 40, 15);
    dot("#a82913", 20, 33, 24, 4);
    dot("#d63a18", 21, 30, 22, 4);
    // Draw all tongues in one shade before nesting the hotter silhouettes.
    for (let k = 0; k < fire.length; k++) {
      for (let i = 0; i < tongues.length; i++) {
        const [x, height] = tongues[i];
        const phase = Math.floor(time * (5 + i)) + i * 3;
        const h = Math.max(2, height + wave[phase & 7] - k * 2);
        for (let y = 0; y < h; y++) {
          const bend = Math.round(wave[(phase + (y >> 2)) & 7] * y / h);
          const r = Math.floor((5 - k) * (1 - y * y / (h * h)));
          dot(fire[k], x + bend - r, 34 - y, 2 * r + 1);
        }
      }
    }
    for (let i = 0; i < 2; i++) {
      const age = (t + i * 15) % 23;
      if (age < 7) dot(fire[3 - (age >> 2)], 25 + i * 14 + (age >> 2), 25 - age);
      const x = 20 + i * 12;
      dot("#34180e", x, 34, 12, 3);
      dot(bright ? "#ff921e" : "#f35c18", x + 1, 34, 10);
      dot("#814923", x + 9 * i, 35, 3, 2);
      dot("#120d0a", x + 4, 36, 4);
    }
    for (let i = 0; i < 11; i++)
      dot(fire[2 + wave[((t >> 1) + i * 3) & 7]], 21 + i * 2, 37);
  };
}

function woodsCabin(base, dot) {
  base("#090e1a", 0, 0, 64, 44);
  base("#0f172a", 0, 9, 64, 9);
  base("#162238", 0, 18, 64, 26);
  const moon = ["  xxx", " xxx", "xxx", "xxx", "xxx   x", " xxxxx", "  xxx"];
  moon.forEach((row, y) => [...row].forEach((p, x) => {
    if (p === "x") base("#fff1bf", 50 + x, 3 + y);
  }));
  function pine(x, y, size, far) {
    base("#151c24", x - 1, y + size * 3, 3, size);
    for (let tier = 0; tier < 3; tier++) {
      const top = y + tier * size;
      for (let j = 0; j < size + tier + 1; j++) {
        const r = Math.floor(j * 0.8);
        base(far ? "#20334a" : "#102d2a", x - r, top + j, 2 * r + 1, 3);
        if (!far) base("#23473e", x - r, top + j, r + 1, 2);
        if (!far && j >= size + tier - 1) continue;
        base(far ? "#64748b" : "#cbd5e1", x - r, top + j, 2 * r + 1);
        if (r) base(far ? "#485971" : "#94a3b8", x + 1, top + j, r);
      }
    }
  }
  for (let i = 0; i < 9; i++) pine(i * 8, 15 + i % 3 * 2, 4, true);
  base("#94a3b8", 0, 31, 64, 13);
  pine(14, 13, 5, false);
  pine(51, 16, 5, false);
  pine(5, 6, 8, false);
  pine(60, 10, 7, false);
  base("#cbd5e1", 0, 35, 64, 9);
  base("#432b1c", 19, 25, 26, 12);
  for (let y = 26; y < 36; y += 2) base("#83532c", 20, y, 24);
  base("#64748b", 38, 15, 4, 9);
  base("#393747", 40, 15, 2, 9);
  base("#cbd5e1", 37, 14, 6);
  for (let i = 0; i < 10; i++) {
    const r = Math.floor(i * 1.6);
    base("#291b19", 31 - r, 18 + i, 2 + r * 2);
    base("#94a3b8", 30 - r, 17 + i, 4 + r * 2);
    base("#f1f5f9", 30 - r, 16 + i, 4 + r * 2);
  }
  base("#cbd5e1", 17, 26, 2, 2);
  base("#cbd5e1", 44, 26, 1, 2);
  base("#291b19", 23, 28, 7, 9);
  base("#654126", 24, 29, 5, 8);
  base("#ffb52e", 25, 29, 3, 3);
  base("#ffe08a", 28, 34);
  base("#291b19", 33, 28, 9, 7);
  base("#f8fafc", 33, 35, 9);
  base("#e2e8f0", 0, 37, 64, 7);
  base("#f8fafc", 0, 36, 13, 3);
  base("#f8fafc", 49, 36, 15, 4);
  base("#f1f5f9", 0, 40, 64, 4);
  base("#f8fafc", 0, 39, 19, 3);
  base("#f8fafc", 43, 41, 21, 3);
  const stars = [[3,3],[16,8],[21,4],[32,9],[45,3],[61,6],[9,12],[27,13]];
  // Fixed initial positions and velocities keep previews reproducible.
  const flakes = Array.from({length:28}, (_, i) => ({
    x:(i * 37 + i * i * 3) % 65, y:(i * 17 + 5) % 45,
    speed:2 + i % 3 * 2 + i % 7 / 5,
    color:["#64748b","#cbd5e1","#ffffff"][i % 3], width:i % 11 ? 1 : 2,
  }));
  const smoke = ["#697181", "#52596a", "#333c50", "#20293a"];
  return time => {
    const warm = Math.floor(time * 0.8) % 5 === 1;
    for (let i = 0; i < 4; i++) {
      const x = 34 + i % 2 * 4, y = 29 + (i >> 1) * 3;
      dot(warm ? "#ffd16a" : "#ffe08a", x, y, 3, 2);
      dot("#ffb52e", x, y, 3);
    }
    dot(warm ? "#ffda99" : "#ffe2ac", 34, 37, 8);
    dot("#ffe2ac", 24, 37, 5);
    dot("#ffebc9", 23, 38, 7);
    dot("#ffebc9", 36, 38, 7);
    for (let i = 0; i < stars.length; i++)
      dot((Math.floor(time * 3) + i * 7) % 31 < 2 ? "#fff1bf" : "#8292ae", stars[i][0], stars[i][1]);
    for (let i = 0; i < 3; i++) {
      const age = Math.floor((time * 2 + i * 4) % 12);
      const x = 39 - Math.floor(age * age / 22);
      dot(smoke[age >> 2], x, 13 - age, 2 + (age >> 2));
      dot(smoke[age >> 2], x - 1, 12 - age, 2);
    }
    for (const f of flakes) {
      const y = Math.floor((f.y + time * f.speed) % 45) - 1;
      const x = Math.floor((f.x + time * f.speed / 6 + Math.sin(time + f.y) + 66) % 66) - 2;
      dot(f.color, x, y, f.width);
    }
  };
}

const scenes = { fireplace, woods_cabin: woodsCabin };
