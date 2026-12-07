// The chess board scene of a2ui-optics-gl, as one module any page can mount:
// the material lab (/lab/optics/chess) and the chess service's game page both
// import it. It owns the renderer, frame scheduling, picking and the loading of
// a piece set; the page owns its controls and what a pick means.
//
// Served next to the wasm glue (/lab/optics/gl/), so the glue is found relative
// to this file wherever the importing page lives (the files carry CORS).
//
//   const scene = await mountChessScene(canvas, {
//     models: 'https://host/models/',  // piece sets: <models>pawn.stl, crystal/, polyhaven/
//     set: 'polyhaven', material: 'model', view: 'iso', fen: '<FEN>',
//     reflections: false,               // matte board (default true)
//     scale: 0.6,                       // render resolution 0.25 .. 1 (default 1)
//     autoScale: true,                  // lower scale after slow frames (default true)
//     onScale: (scale) => {},           // the automatic level of detail changed scale
//     onPick: (square) => {},           // a1 = 0 ... h8 = 63; called per click
//     onPieces: (text) => {},           // what the set loaded, what did not
//     onFrame: () => {},                // after every rendered frame
//   });
//   scene.setView('top'); scene.setMaterial('glass'); scene.setPosition(fen);
//   scene.loadSet('crystal');
//   scene.setReflections(true); scene.setScale(0.5);

const ROLES = ['pawn', 'knight', 'bishop', 'rook', 'queen', 'king'];
const STL_PARTS = [
  [1, 'pawn.stl'], [2, 'knight.stl'], [3, 'bishop.stl'], [4, 'rook.stl'], [5, 'queen.stl'],
  [6, 'king-body.stl'], [6, 'king-cross.stl', true],
];
// one representative node per role and colour in the Poly Haven set
const PH_NODES = {
  pawn: ['piece_pawn_white_01', 'piece_pawn_black_01'],
  knight: ['piece_knight_white_01', 'piece_knight_black_01'],
  bishop: ['piece_bishop_white_01', 'piece_bishop_black_01'],
  rook: ['piece_rook_white_01', 'piece_rook_black_01'],
  queen: ['piece_queen_white', 'piece_queen_black'],
  king: ['piece_king_white', 'piece_king_black'],
};
// 0 base colour, 1 normal, 2 metallic-roughness (ARM), 3 occlusion
const MAPS = ['base', 'normal', 'metal-rough', 'occlusion'];
export const SETS = ['jacob', 'crystal', 'polyhaven'];

async function fetchBytes(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(res.status);
  return new Uint8Array(await res.arrayBuffer());
}

// encoded image -> top-row-first RGBA, the way the renderer takes it; no colour
// management, so linear maps (normal, ARM) arrive as stored
async function decodeRgba(bytes, mime) {
  const bmp = await createImageBitmap(new Blob([bytes], { type: mime || '' }), {
    premultiplyAlpha: 'none', colorSpaceConversion: 'none',
  });
  const c = document.createElement('canvas');
  c.width = bmp.width; c.height = bmp.height;
  const g = c.getContext('2d');
  g.drawImage(bmp, 0, 0);
  const d = g.getImageData(0, 0, c.width, c.height);
  return [new Uint8Array(d.data.buffer), c.width, c.height];
}

export async function mountChessScene(canvas, opts = {}) {
  const glue = await import(new URL('a2ui_optics_gl.js', import.meta.url).href);
  await glue.default({ module_or_path: new URL('a2ui_optics_gl_bg.wasm', import.meta.url) });
  const r = new glue.ChessRenderer(canvas);
  const models = (opts.models || '/models/').replace(/\/?$/, '/');
  const onPick = opts.onPick || (() => {});
  const onPieces = opts.onPieces || (() => {});
  const onFrame = opts.onFrame || (() => {});
  const onScale = opts.onScale || (() => {});
  let generation = 0, queued = false, last = -1;

  // Automatic level of detail: a frame slower than SLOW_MS is drawn once more
  // to confirm it (the first frame after a load also uploads meshes and
  // textures), and two slow frames in a row lower `scale` by a quarter, down
  // to MIN_SCALE. Choosing a scale by hand (`setScale`) turns this off.
  const SLOW_MS = 50, MIN_SCALE = 0.25;
  let auto = opts.autoScale !== false, slow = 0;
  function adapt(ms) {
    if (!auto || ms <= SLOW_MS || scale <= MIN_SCALE) { slow = 0; return; }
    if (++slow < 2) { schedule(); return; }
    slow = 0;
    scale = Math.max(MIN_SCALE, Math.round(scale * 0.75 * 20) / 20);
    onScale(scale);
    resize();
  }

  function schedule() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      const ms = r.render(true);
      if (ms >= 0) last = ms;
      onFrame();
      if (ms >= 0) adapt(ms);
    });
  }

  // The scene is traced per pixel, so its cost grows with the backing store.
  // More than 1.5 device pixels per CSS pixel, or a side longer than MAX_SIDE,
  // buys little sharpness and stalls weaker GPUs; the canvas is scaled up instead.
  // `scale` (0.25 .. 1, the quality slider) lowers that further for slow GPUs.
  const MAX_DPR = 1.5, MAX_SIDE = 960;
  let scale = clampScale(opts.scale);
  function clampScale(v) { const x = Number(v); return x >= 0.25 && x <= 1 ? x : 1; }
  function resize() {
    const b = canvas.getBoundingClientRect();
    const dpr = scale * Math.min(window.devicePixelRatio || 1, MAX_DPR,
      MAX_SIDE / Math.max(1, b.width, b.height));
    const w = Math.max(1, Math.round(b.width * dpr)), h = Math.max(1, Math.round(b.height * dpr));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; schedule(); }
  }

  // `failed` lists files that did not load: a missing mesh leaves that piece on
  // its SDF solid, a missing map leaves the mesh without that map.
  function reportPieces(label, done, failed) {
    onPieces((done.length ? label + ': ' + done.join(', ') : 'SDF pieces') +
      (failed.length ? '\nnot loaded: ' + failed.join(', ') : ''));
    schedule();
  }

  async function loadStl(gen) {
    const done = [], failed = [];
    let kingBody = false;
    for (const [role, file, part] of STL_PARTS) {
      if (part && !kingBody) { failed.push(file); continue; } // no body: the king stays SDF
      try {
        const bytes = await fetchBytes(models + file);
        if (gen !== generation) return;
        const n = part ? r.load_piece_mesh_part(role, bytes) : r.load_piece_mesh(role, bytes);
        done.push(file + ' (' + n + ' triangles)');
        if (role === 6) kingBody = true;
      } catch (e) {
        failed.push(file);
      }
    }
    reportPieces('meshes from ' + models, done, failed);
  }

  async function loadCrystal(gen) {
    const done = [], failed = [];
    for (let i = 0; i < 6; i++) {
      const file = 'crystal/' + ROLES[i] + '.glb';
      try {
        const doc = glue.GltfDoc.from_glb(await fetchBytes(models + file));
        if (gen !== generation) { doc.free(); return; }
        const n = r.load_piece_gltf(i + 1, 2, doc, '');
        doc.free();
        done.push(ROLES[i] + ' (' + n + ' triangles)');
      } catch (e) {
        failed.push(file);
      }
    }
    reportPieces('glTF from ' + models + 'crystal/', done, failed);
  }

  async function loadPolyhaven(gen) {
    const dir = models + 'polyhaven/';
    const done = [], failed = [];
    let doc;
    try {
      const [json, bin] = await Promise.all([
        fetch(dir + 'chess_set_1k.gltf').then((x) => { if (!x.ok) throw new Error(x.status); return x.text(); }),
        fetchBytes(dir + 'chess_set.bin'),
      ]);
      doc = glue.GltfDoc.from_gltf(json, bin);
    } catch (e) {
      reportPieces('', [], ['chess_set_1k.gltf']);
      return;
    }
    try {
      if (gen !== generation) return;
      for (const role of ROLES) {
        for (let colour = 0; colour < 2; colour++) {
          const node = PH_NODES[role][colour];
          try {
            const n = r.load_piece_gltf(ROLES.indexOf(role) + 1, colour, doc, node);
            done.push(node + ' (' + n + ')');
          } catch (e) {
            failed.push(node);
          }
        }
      }
      // the material's maps per colour, named by the pawn's material
      for (let colour = 0; colour < 2; colour++) {
        const node = PH_NODES.pawn[colour];
        for (let m = 0; m < MAPS.length; m++) {
          const uri = doc.map_uri(node, m);
          if (!uri) continue;
          try {
            const [rgba, w, h] = await decodeRgba(await fetchBytes(dir + uri), 'image/jpeg');
            if (gen !== generation) return;
            r.set_piece_map(colour, m, rgba, w, h);
            done.push(uri.split('/').pop());
          } catch (e) {
            failed.push(MAPS[m] + ' map ' + (colour ? 'black' : 'white'));
          }
        }
      }
    } finally {
      doc.free();
    }
    reportPieces('glTF from ' + dir, done, failed);
  }

  // A newer call cancels a load still running (the generation counter).
  async function loadSet(name) {
    const gen = ++generation;
    r.clear_piece_meshes();
    onPieces('loading ' + name + '…');
    schedule();
    if (name === 'crystal') await loadCrystal(gen);
    else if (name === 'polyhaven') await loadPolyhaven(gen);
    else await loadStl(gen);
  }

  canvas.addEventListener('click', (e) => {
    const b = canvas.getBoundingClientRect();
    const sq = r.pick((e.clientX - b.left) * canvas.width / b.width, (e.clientY - b.top) * canvas.height / b.height);
    onPick(sq);
  });
  window.addEventListener('resize', resize);

  if (opts.view) r.set_view(opts.view);
  if (opts.material) r.set_material(opts.material);
  if (opts.reflections === false) r.set_reflections(false);
  if (opts.fen) r.set_position(opts.fen);
  resize();
  schedule();
  if (opts.set !== null) loadSet(SETS.includes(opts.set) ? opts.set : 'jacob');

  return {
    renderer: r,
    glue,
    loadSet,
    resize,
    schedule,
    lastMs: () => last,
    setView(v) { const ok = r.set_view(v); if (ok) schedule(); return ok; },
    setMaterial(m) { const ok = r.set_material(m); if (ok) schedule(); return ok; },
    setPosition(fen) { r.set_position(fen); schedule(); },
    setReflections(on) { r.set_reflections(!!on); schedule(); },
    setScale(v) { auto = false; scale = clampScale(v); resize(); schedule(); },
    scale: () => scale,
  };
}
