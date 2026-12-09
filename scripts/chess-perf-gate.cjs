#!/usr/bin/env node
// Responsiveness gate for the chess scene (a2ui-optics-gl + chess_scene.js).
//
//   node scripts/chess-perf-gate.cjs [pkg-dir]   # default crates/a2ui-optics-gl/pkg
//
// Needs the wasm package (scripts/build-optics-wasm.sh) and Playwright with
// Chromium. Runs on SwiftShader, Chromium's software GPU: the same renderer a
// remote desktop without a GPU gets, and the slowest place the scene meets, so
// a shader that grows or a frame that blocks shows up here before it reaches a
// user. Three budgets, each one a past freeze:
//
// 1. COMPILE: the first draw of the scene shader on an 8 x 8 canvas. The draw
//    is almost free, so this is the shader compile, which a browser without
//    parallel compilation does on the page's thread. It was 9.8 s before the
//    loops were folded, about 1.5 s after.
// 2. FRAME: a frame after the compile, at full quality, 200 x 125. Measures
//    the per-pixel cost.
// 3. MOUNT: the scene module on a software GPU must give up (keep the page's
//    plain view) without stalling the page: the longest gap between animation
//    frames while it mounts stays under the 125 ms first-screen budget.
//
// The budgets carry headroom for a slower CI runner; they exist to catch the
// order-of-magnitude regressions that froze pages, not to grade small changes.

'use strict';
const http = require('http');
const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

const COMPILE_BUDGET_MS = Number(process.env.CHESS_COMPILE_BUDGET_MS || 4000);
const FRAME_BUDGET_MS = Number(process.env.CHESS_FRAME_BUDGET_MS || 400);
const MOUNT_GAP_BUDGET_MS = Number(process.env.CHESS_MOUNT_GAP_BUDGET_MS || 125);

const root = path.resolve(__dirname, '..');
const pkg = path.resolve(process.argv[2] || path.join(root, 'crates/a2ui-optics-gl/pkg'));
const files = {
  '/a2ui_optics_gl.js': [path.join(pkg, 'a2ui_optics_gl.js'), 'text/javascript'],
  '/a2ui_optics_gl_bg.wasm': [path.join(pkg, 'a2ui_optics_gl_bg.wasm'), 'application/wasm'],
  '/chess-scene.js': [path.join(root, 'crates/a2ui-paint-web/src/chess_scene.js'), 'text/javascript'],
};

const FEN = 'r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/3P1N2/PPP2PPP/RNBQK2R w KQkq - 0 1';

// 1 + 2: the renderer alone, timed with a blocking readback on purpose.
const renderPage = `<!doctype html><canvas id=c width=8 height=8></canvas>
<script type=module>
const glue = await import('./a2ui_optics_gl.js');
await glue.default({ module_or_path: './a2ui_optics_gl_bg.wasm' });
const c = document.getElementById('c');
const r = new glue.ChessRenderer(c);
r.set_position('${FEN}'); r.set_view('iso'); r.set_material('glass');
let t = performance.now(); r.render(true); const compile = performance.now() - t;
c.width = 200; c.height = 125; r.render(true);
r.set_view('top'); t = performance.now(); r.render(true); const frame = performance.now() - t;
window.out = { compile, frame, renderer: glue.chess_gpu_probe ? glue.chess_gpu_probe(c) : -1 };
</script>`;

// 3: the module as a page mounts it, the frame gaps recorded throughout.
const mountPage = `<!doctype html><canvas id=c style="width:640px;height:400px;display:block"></canvas>
<script type=module>
let gap = 0, prev = performance.now();
(function tick() { const t = performance.now(); gap = Math.max(gap, t - prev); prev = t; requestAnimationFrame(tick); })();
const { mountChessScene } = await import('./chess-scene.js');
const t0 = performance.now();
let result;
try {
  await mountChessScene(document.getElementById('c'), { set: null, view: 'iso', fen: '${FEN}' });
  result = 'mounted';
} catch (e) { result = 'kept the plain view: ' + e.message; }
const mount = performance.now() - t0;
await new Promise((r) => setTimeout(r, 1500));
window.out = { result, mount, gap };
</script>`;

const server = http.createServer((req, res) => {
  const url = req.url.split('?')[0];
  if (url === '/render.html' || url === '/mount.html') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(url === '/render.html' ? renderPage : mountPage);
    return;
  }
  const f = files[url];
  if (!f) { res.writeHead(404); res.end(); return; }
  fs.readFile(f[0], (e, b) => {
    if (e) { res.writeHead(404); res.end(); return; }
    res.writeHead(200, { 'content-type': f[1] });
    res.end(b);
  });
});

async function run(browser, port, page) {
  const p = await browser.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  await p.goto(`http://127.0.0.1:${port}/${page}`);
  try {
    await p.waitForFunction('window.out', null, { timeout: 120000 });
  } catch (e) {
    throw new Error(`${page} did not finish: ${errors.join('; ') || e.message}`);
  }
  const out = await p.evaluate(() => window.out);
  await p.close();
  return out;
}

server.listen(0, '127.0.0.1', async () => {
  const port = server.address().port;
  const browser = await chromium.launch({ args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
  const failures = [];
  try {
    const r = await run(browser, port, 'render.html');
    console.log(`gpu probe ${r.renderer} (tier ${r.renderer & 0xff}, parallel compile ${!!(r.renderer & 0x100)})`);
    console.log(`compile (first draw, 8x8): ${r.compile.toFixed(0)} ms, budget ${COMPILE_BUDGET_MS} ms`);
    console.log(`frame (200x125, full quality): ${r.frame.toFixed(1)} ms, budget ${FRAME_BUDGET_MS} ms`);
    if (r.renderer < 0) failures.push('the renderer has no chess_gpu_probe');
    else if ((r.renderer & 0xff) !== 2) failures.push('the gate expects a software GPU (SwiftShader); the probe reports another tier');
    if (!(r.compile <= COMPILE_BUDGET_MS)) failures.push(`shader compile ${r.compile.toFixed(0)} ms > ${COMPILE_BUDGET_MS} ms`);
    if (!(r.frame <= FRAME_BUDGET_MS)) failures.push(`frame ${r.frame.toFixed(1)} ms > ${FRAME_BUDGET_MS} ms`);

    const m = await run(browser, port, 'mount.html');
    console.log(`mount on a software GPU: ${m.result} after ${m.mount.toFixed(0)} ms; longest frame gap ${m.gap.toFixed(0)} ms, budget ${MOUNT_GAP_BUDGET_MS} ms`);
    if (m.result === 'mounted') failures.push('a software GPU without parallel compile mounted the scene (its first draw stalls the page)');
    if (!(m.gap <= MOUNT_GAP_BUDGET_MS)) failures.push(`the page stalled ${m.gap.toFixed(0)} ms while the scene mounted`);
  } catch (e) {
    failures.push(e.message);
  } finally {
    await browser.close();
    server.close();
  }
  if (failures.length) {
    console.error('FAIL\n  ' + failures.join('\n  '));
    process.exit(1);
  }
  console.log('PASS');
});
