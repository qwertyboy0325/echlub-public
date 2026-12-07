// Plucked-string tension page: records or loads audio, runs echlub-analysis
// (WebAssembly, built from crates/echlub-analysis-web) and draws the result.
// Everything stays in the browser.
'use strict';

const $ = (id) => document.getElementById(id);
const G = 9.80665;

let wasm = null;            // the module's exports
let audioCtx = null;        // created on the first gesture
let take = null;            // { samples: Float32Array, rate, name }
let plucks = [];            // parsed JSON from the module
let selected = 0;

// ---------------------------------------------------------------- module

async function loadWasm() {
  const url = 'echlub_analysis_web.wasm?v=1'; // same ?v= as index.html's main.js
  let inst;
  try {
    inst = await WebAssembly.instantiateStreaming(fetch(url), {});
  } catch (_) {
    const bytes = await (await fetch(url)).arrayBuffer();
    inst = await WebAssembly.instantiate(bytes, {});
  }
  wasm = inst.instance.exports;
}

function analyse(samples, rate) {
  const n = samples.length;
  const bytes = n * 4;
  const ptr = wasm.web_alloc(bytes);
  new Float32Array(wasm.memory.buffer, ptr, n).set(samples);
  const len = wasm.pluck_analyse(ptr, n, rate, num('maxp', 16), num('skip', 20), num('maxms', 1000));
  const json = new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, wasm.pluck_json_ptr(), len));
  wasm.web_free(ptr, bytes);
  return JSON.parse(json);
}

// ---------------------------------------------------------------- inputs

function num(id, fallback) {
  const v = parseFloat($(id).value);
  return Number.isFinite(v) ? v : fallback;
}

/** { lengthM, diameterM, mu } or nulls when not given. */
function wire() {
  const lengthMm = parseFloat($('len').value);
  const diameterMm = parseFloat($('dia').value);
  const mat = $('mat').value;
  const lengthM = lengthMm > 0 ? lengthMm / 1000 : null;
  const diameterM = diameterMm > 0 ? diameterMm / 1000 : null;
  let mu = null;
  if (mat === 'custom') {
    const g = parseFloat($('mu').value);
    mu = g > 0 ? g / 1000 : null;
  } else if (diameterM) {
    mu = wasm.pluck_mass_per_length(diameterM, parseFloat(mat));
  }
  return { lengthM, diameterM, mu, density: mat === 'custom' ? null : parseFloat(mat) };
}

/** Tension figures for one pluck, or null when the wire is not given. */
function tensions(p, w) {
  if (!w.lengthM || !w.mu || p.f0 == null) return null;
  const b = p.b ?? 0;
  const pinned = wasm.pluck_tension(p.f0, b, 0, w.lengthM, w.mu);
  const clamped = wasm.pluck_tension(p.f0, b, 1, w.lengthM, w.mu);
  const ideal = wasm.pluck_ideal_tension(p.partials[0][1], w.lengthM, w.mu);
  const e = (t) => (p.b != null && w.diameterM) ? wasm.pluck_implied_youngs_modulus(p.b, w.diameterM, t, w.lengthM) / 1e9 : null;
  return { pinned, clamped, ideal, ePinned: e(pinned), eClamped: e(clamped) };
}

// ---------------------------------------------------------------- audio in

function ctx() {
  if (!audioCtx) audioCtx = new (window.AudioContext || window.webkitAudioContext)();
  return audioCtx;
}

function mono(buffer) {
  const n = buffer.length, ch = buffer.numberOfChannels;
  const out = new Float32Array(n);
  for (let c = 0; c < ch; c++) {
    const d = buffer.getChannelData(c);
    for (let i = 0; i < n; i++) out[i] += d[i] / ch;
  }
  return out;
}

async function loadFile(file) {
  status(`讀取 ${file.name}…`);
  try {
    const buf = await ctx().decodeAudioData(await file.arrayBuffer());
    setTake(mono(buf), buf.sampleRate, file.name);
  } catch (e) {
    status(`無法解碼 ${file.name}：${e.message || e}`, true);
  }
}

let rec = null;

async function startRecording() {
  const c = ctx();
  await c.resume();
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 1 },
    });
  } catch (e) {
    status(`無法使用麥克風：${e.message || e}`, true);
    return;
  }
  const code = `class Rec extends AudioWorkletProcessor {
    process(inputs) { const x = inputs[0] && inputs[0][0]; if (x) this.port.postMessage(x.slice(0)); return true; }
  }
  registerProcessor('pluck-rec', Rec);`;
  const url = URL.createObjectURL(new Blob([code], { type: 'application/javascript' }));
  await c.audioWorklet.addModule(url);
  URL.revokeObjectURL(url);
  const src = c.createMediaStreamSource(stream);
  const node = new AudioWorkletNode(c, 'pluck-rec');
  const mute = c.createGain();
  mute.gain.value = 0;
  src.connect(node).connect(mute).connect(c.destination);
  const chunks = [];
  let count = 0;
  node.port.onmessage = (ev) => {
    const x = ev.data;
    chunks.push(x);
    count += x.length;
    let peak = 0;
    for (let i = 0; i < x.length; i++) peak = Math.max(peak, Math.abs(x[i]));
    const db = 20 * Math.log10(Math.max(peak, 1e-6));
    $('level').style.width = `${Math.max(0, Math.min(100, (db + 60) / 60 * 100))}%`;
    $('level').style.background = peak > 0.98 ? '#d23c3c' : '';
    $('rectime').textContent = `${(count / c.sampleRate).toFixed(1)} s`;
  };
  rec = { stream, src, node, mute, chunks, rate: c.sampleRate };
  $('rec').textContent = '■ 停止並分析';
  status('錄音中…撥完所有輻條後按「停止並分析」。');
}

function stopRecording() {
  const r = rec;
  rec = null;
  r.node.port.onmessage = null;
  r.src.disconnect();
  r.node.disconnect();
  r.mute.disconnect();
  r.stream.getTracks().forEach((t) => t.stop());
  $('rec').textContent = '● 開始錄音';
  $('level').style.width = '0';
  const n = r.chunks.reduce((a, x) => a + x.length, 0);
  const out = new Float32Array(n);
  let o = 0;
  for (const x of r.chunks) { out.set(x, o); o += x.length; }
  if (n < r.rate * 0.2) { status('錄音太短。', true); return; }
  const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-');
  setTake(out, r.rate, `pluck-${stamp}.wav`);
}

/** Three synthetic spokes (2 mm stainless, 290 mm, 800 / 1000 / 1200 N, pinned stiff wires). */
function demoTake() {
  const sr = 48000, L = 0.29, D = 0.002, rho = 7930, E = 200e9;
  const mu = rho * Math.PI * D * D / 4;
  const out = new Float32Array(Math.round(3.5 * sr));
  let seed = 11;
  for (let i = 0; i < out.length; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    out[i] = (seed / 4294967296 * 2 - 1) * 0.001;
  }
  [800, 1000, 1200].forEach((T, k) => {
    const f0 = Math.sqrt(T / mu) / (2 * L);
    const B = Math.PI ** 3 * E * D ** 4 / (64 * T * L * L);
    const start = Math.round((0.5 + k) * sr);
    const parts = [];
    for (let p = 1; p <= 14; p++) {
      const f = p * f0 * Math.sqrt(1 + B * p * p);
      if (f < 0.45 * sr) parts.push([2 * Math.PI * f / sr, 0.4 / p ** 1.5, (4 + 1.5 * p) / sr]);
    }
    for (let i = 0; i < Math.round(0.9 * sr); i++) {
      const a = Math.min(i / (0.001 * sr), 1);
      let s = 0;
      for (const [w, amp, dec] of parts) s += amp * Math.exp(-i * dec) * Math.sin(w * i);
      out[start + i] += a * s;
    }
  });
  return { samples: out, rate: sr };
}

// ---------------------------------------------------------------- analysis

function setTake(samples, rate, name) {
  take = { samples, rate, name };
  $('savewav').disabled = false;
  run();
}

function run() {
  if (!take || !wasm) return;
  status(`分析 ${take.name}（${(take.samples.length / take.rate).toFixed(1)} 秒，${take.rate} Hz）…`);
  setTimeout(() => {
    const t0 = performance.now();
    plucks = analyse(take.samples, take.rate);
    const ms = performance.now() - t0;
    selected = Math.min(selected, Math.max(0, plucks.length - 1));
    const ok = plucks.filter((p) => p.f0 != null).length;
    let msg = `${take.name}：找到 ${plucks.length} 次撥弦，其中 ${ok} 次算出音高與泛音（${ms.toFixed(0)} ms）。`;
    if (plucks.length && !plucks[0].detected) msg += ' 沒有偵測到明確的起音，改從聲音開始處分析。';
    if (!wire().lengthM) msg += ' 填入振動長度後會顯示張力。';
    status(msg);
    render();
  }, 30);
}

// ---------------------------------------------------------------- output

function status(text, err = false) {
  $('status').textContent = text;
  $('status').classList.toggle('err', err);
}

const fmt = (v, d) => (v == null || !Number.isFinite(v)) ? '—' : v.toFixed(d);
const kgf = (n) => `<span class="big">${fmt(n / G, 1)}</span> kgf <span class="muted">${fmt(n, 0)} N</span>`;

function render() {
  $('results').classList.toggle('hidden', !take);
  const w = wire();
  const rows = plucks.map((p, i) => {
    const t = tensions(p, w);
    const f1 = p.partials.length ? p.partials[0][1] : null;
    return `<tr data-i="${i}" class="${i === selected ? 'sel' : ''}">
      <td>${i + 1}</td><td>${fmt(p.onset, 3)}</td>
      <td>${t ? kgf(t.pinned) : '—'}</td><td>${t ? kgf(t.clamped) : '—'}</td>
      <td>${fmt(f1, 2)}</td><td>${fmt(p.f0, 2)}</td>
      <td>${p.b == null ? '—' : p.b.toFixed(5)}</td><td>${fmt(p.fit, 2)}</td>
      <td class="muted">${t ? `${fmt(t.ideal / G, 1)} kgf` : '—'}</td>
      <td class="muted">${t && t.ePinned != null ? `${fmt(t.ePinned, 0)} ／ ${fmt(t.eClamped, 0)} GPa` : '—'}</td></tr>`;
  });
  $('tbody').innerHTML = rows.join('') || '<tr><td colspan="10" class="muted">沒有找到撥弦。</td></tr>';
  for (const tr of $('tbody').querySelectorAll('tr[data-i]')) {
    tr.onclick = () => { selected = +tr.dataset.i; render(); };
  }
  drawWave();
  renderDetail();
}

function renderDetail() {
  const p = plucks[selected];
  $('detail').classList.toggle('hidden', !p);
  if (!p) return;
  $('dtitle').textContent = `第 ${selected + 1} 擊（${p.onset.toFixed(3)} s，分析 ${((p.to - p.from) * 1000).toFixed(0)} ms）`;
  const f1 = p.partials.length ? p.partials[0][1] : null;
  const pred = (n) => n * p.f0 * Math.sqrt(1 + (p.b ?? 0) * n * n);
  $('ptbody').innerHTML = p.partials.map(([n, hz, db]) => `<tr><td>${n}</td><td>${hz.toFixed(2)}</td><td>${db.toFixed(1)}</td>
    <td>${fmt(1200 * Math.log2(hz / (n * f1)), 1)}</td><td>${p.f0 == null ? '—' : fmt(1200 * Math.log2(hz / pred(n)), 2)}</td></tr>`).join('')
    || '<tr><td colspan="5" class="muted">這一擊沒有找到泛音。</td></tr>';
  drawSpectrum(p);
  drawCents(p);
}

// ---------------------------------------------------------------- drawing

function css(name) { return getComputedStyle(document.documentElement).getPropertyValue(name).trim(); }

function canvas2d(id) {
  const c = $(id);
  const dpr = window.devicePixelRatio || 1;
  if (!c._h) c._h = c.height; // the CSS height given in the markup
  const w = c.clientWidth;
  c.width = Math.round(w * dpr);
  c.height = Math.round(c._h * dpr);
  c._dpr = dpr;
  const g = c.getContext('2d');
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, c._h);
  g.font = '12px -apple-system, "PingFang TC", "Noto Sans TC", sans-serif';
  return { g, w, h: c._h };
}

function drawWave() {
  if (!take) return;
  const { g, w, h } = canvas2d('wave');
  const x = take.samples, sr = take.rate, dur = x.length / sr;
  const p = plucks[selected];
  if (p) {
    g.fillStyle = css('--span');
    g.fillRect(p.from / dur * w, 0, (p.to - p.from) / dur * w, h);
  }
  let peak = 1e-6;
  for (let i = 0; i < x.length; i++) peak = Math.max(peak, Math.abs(x[i]));
  g.strokeStyle = css('--trace');
  g.beginPath();
  const per = x.length / w;
  for (let px = 0; px < w; px++) {
    let lo = 0, hi = 0;
    const a = Math.floor(px * per), b = Math.min(x.length, Math.floor((px + 1) * per) + 1);
    for (let i = a; i < b; i++) { lo = Math.min(lo, x[i]); hi = Math.max(hi, x[i]); }
    g.moveTo(px + 0.5, h / 2 - hi / peak * (h / 2 - 6));
    g.lineTo(px + 0.5, h / 2 - lo / peak * (h / 2 - 6) + 1);
  }
  g.stroke();
  g.fillStyle = css('--mark');
  g.strokeStyle = css('--mark');
  plucks.forEach((q, i) => {
    const px = q.onset / dur * w;
    g.beginPath(); g.moveTo(px, 0); g.lineTo(px, h); g.stroke();
    g.fillText(String(i + 1), px + 3, 13);
  });
  $('wave').onclick = (ev) => {
    const t = ev.offsetX / w * dur;
    let best = -1;
    plucks.forEach((q, i) => { if (q.onset <= t + 0.02) best = i; });
    if (best >= 0) { selected = best; render(); }
  };
}

function axes(g, w, h, pad, xmin, xmax, ymin, ymax, xlab, ylab, xstep, ystep) {
  const X = (v) => pad.l + (v - xmin) / (xmax - xmin) * (w - pad.l - pad.r);
  const Y = (v) => pad.t + (ymax - v) / (ymax - ymin) * (h - pad.t - pad.b);
  g.strokeStyle = css('--grid');
  g.fillStyle = css('--muted');
  g.lineWidth = 1;
  for (let v = Math.ceil(ymin / ystep) * ystep; v <= ymax + 1e-9; v += ystep) {
    g.beginPath(); g.moveTo(pad.l, Y(v)); g.lineTo(w - pad.r, Y(v)); g.stroke();
    g.textAlign = 'right'; g.fillText(String(Math.round(v)), pad.l - 6, Y(v) + 4);
  }
  g.textAlign = 'center';
  for (let v = Math.ceil(xmin / xstep) * xstep; v <= xmax + 1e-9; v += xstep) {
    g.fillText(String(Math.round(v)), X(v), h - pad.b + 16);
  }
  g.fillText(xlab, (pad.l + w - pad.r) / 2, h - 4);
  g.save(); g.translate(12, (pad.t + h - pad.b) / 2); g.rotate(-Math.PI / 2); g.fillText(ylab, 0, 0); g.restore();
  g.textAlign = 'left';
  return { X, Y };
}

function niceStep(range, target) {
  const raw = range / target, mag = 10 ** Math.floor(Math.log10(raw));
  return [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) || raw;
}

function drawSpectrum(p) {
  const { g, w, h } = canvas2d('spec');
  if (!p.spec.length) return;
  const top = Math.ceil(Math.max(...p.spec) / 10) * 10;
  const bottom = top - 90;
  const pad = { l: 46, r: 12, t: 12, b: 40 };
  const { X, Y } = axes(g, w, h, pad, 0, p.spec_hz, bottom, top, '頻率 Hz', 'dB', niceStep(p.spec_hz, 8), 10);
  g.save();
  g.beginPath(); g.rect(pad.l, pad.t, w - pad.l - pad.r, h - pad.t - pad.b); g.clip();
  if (p.f0 != null) {
    g.strokeStyle = css('--fit'); g.setLineDash([3, 3]);
    for (let n = 1; ; n++) {
      const f = n * p.f0 * Math.sqrt(1 + (p.b ?? 0) * n * n);
      if (f > p.spec_hz) break;
      g.beginPath(); g.moveTo(X(f), Y(bottom)); g.lineTo(X(f), Y(bottom) - 14); g.stroke();
    }
    g.setLineDash([]);
  }
  g.strokeStyle = css('--trace'); g.lineWidth = 1.2;
  g.beginPath();
  p.spec.forEach((v, i) => {
    const x = X((i + 0.5) / p.spec.length * p.spec_hz), y = Y(Math.max(v, bottom));
    i ? g.lineTo(x, y) : g.moveTo(x, y);
  });
  g.stroke();
  g.fillStyle = css('--mark');
  for (const [n, hz, db] of p.partials) {
    g.beginPath(); g.arc(X(hz), Y(db), 3.5, 0, 2 * Math.PI); g.fill();
    g.textAlign = 'center'; g.fillText(String(n), X(hz), Y(db) - 8);
  }
  g.restore();
}

function drawCents(p) {
  const { g, w, h } = canvas2d('cents');
  if (!p.partials.length) return;
  const f1 = p.partials[0][1];
  const pts = p.partials.map(([n, hz]) => [n, 1200 * Math.log2(hz / (n * f1))]);
  const nmax = Math.max(...pts.map((q) => q[0]), 2);
  const ymax = Math.max(50, ...pts.map((q) => q[1])) * 1.1;
  const pad = { l: 46, r: 10, t: 12, b: 40 };
  const { X, Y } = axes(g, w, h, pad, 1, nmax, Math.min(0, ...pts.map((q) => q[1])), ymax, '泛音 n', '比 n×第一泛音高（¢）', niceStep(nmax - 1, 6), niceStep(ymax, 5));
  if (p.f0 != null) {
    g.strokeStyle = css('--fit'); g.lineWidth = 2;
    g.beginPath();
    for (let i = 0; i <= 100; i++) {
      const n = 1 + (nmax - 1) * i / 100;
      const c = 1200 * Math.log2(n * p.f0 * Math.sqrt(1 + (p.b ?? 0) * n * n) / (n * f1));
      i ? g.lineTo(X(n), Y(c)) : g.moveTo(X(n), Y(c));
    }
    g.stroke();
  }
  g.strokeStyle = css('--muted'); g.lineWidth = 1; g.setLineDash([4, 4]);
  g.beginPath(); g.moveTo(X(1), Y(0)); g.lineTo(X(nmax), Y(0)); g.stroke(); g.setLineDash([]);
  g.fillStyle = css('--mark');
  for (const [n, c] of pts) { g.beginPath(); g.arc(X(n), Y(c), 3.5, 0, 2 * Math.PI); g.fill(); }
}

// ---------------------------------------------------------------- files out

function download(name, blob) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  document.body.appendChild(a);
  a.click();
  setTimeout(() => { URL.revokeObjectURL(a.href); a.remove(); }, 1000);
}

function csv(rows) {
  return new Blob(['﻿' + rows.map((r) => r.map((v) => v == null ? '' : String(v)).join(',')).join('\r\n') + '\r\n'], { type: 'text/csv' });
}

function base() { return (take?.name || 'pluck').replace(/\.[^.]+$/, ''); }

function exportResults() {
  const w = wire();
  const rows = [['hit', 'onset_s', 'f1_hz', 'f0_fit_hz', 'B', 'fit_rms_cents', 'partials_found',
    'tension_pinned_N', 'tension_pinned_kgf', 'tension_clamped_N', 'tension_clamped_kgf', 'tension_from_f1_ideal_N',
    'E_pinned_GPa', 'E_clamped_GPa', 'length_mm', 'diameter_mm', 'density_kg_m3', 'mass_per_length_g_m', 'file', 'sample_rate']];
  plucks.forEach((p, i) => {
    const t = tensions(p, w);
    rows.push([i + 1, p.onset.toFixed(4), p.partials[0]?.[1]?.toFixed(3), p.f0?.toFixed(4), p.b?.toFixed(7), p.fit?.toFixed(3), p.partials.length,
      t?.pinned.toFixed(1), t ? (t.pinned / G).toFixed(2) : null, t?.clamped.toFixed(1), t ? (t.clamped / G).toFixed(2) : null, t?.ideal.toFixed(1),
      t?.ePinned?.toFixed(1), t?.eClamped?.toFixed(1), w.lengthM ? w.lengthM * 1000 : null, w.diameterM ? w.diameterM * 1000 : null,
      w.density, w.mu ? (w.mu * 1000).toFixed(4) : null, `"${take.name.replace(/"/g, '""')}"`, take.rate]);
  });
  download(`${base()}-tension.csv`, csv(rows));
}

function exportPartials() {
  const rows = [['hit', 'n', 'freq_hz', 'level_db', 'cents_vs_n_f1', 'cents_vs_fit']];
  plucks.forEach((p, i) => {
    const f1 = p.partials[0]?.[1];
    for (const [n, hz, db] of p.partials) {
      const pred = p.f0 == null ? null : n * p.f0 * Math.sqrt(1 + (p.b ?? 0) * n * n);
      rows.push([i + 1, n, hz.toFixed(4), db.toFixed(2), (1200 * Math.log2(hz / (n * f1))).toFixed(3), pred ? (1200 * Math.log2(hz / pred)).toFixed(4) : null]);
    }
  });
  download(`${base()}-partials.csv`, csv(rows));
}

/** 32-bit float WAV of the current take (the exact samples analysed). */
function exportWav() {
  const x = take.samples, n = x.length;
  const buf = new ArrayBuffer(44 + n * 4), v = new DataView(buf);
  const s = (o, t) => { for (let i = 0; i < t.length; i++) v.setUint8(o + i, t.charCodeAt(i)); };
  s(0, 'RIFF'); v.setUint32(4, 36 + n * 4, true); s(8, 'WAVE'); s(12, 'fmt ');
  v.setUint32(16, 16, true); v.setUint16(20, 3, true); v.setUint16(22, 1, true);
  v.setUint32(24, take.rate, true); v.setUint32(28, take.rate * 4, true); v.setUint16(32, 4, true); v.setUint16(34, 32, true);
  s(36, 'data'); v.setUint32(40, n * 4, true);
  new Float32Array(buf, 44, n).set(x);
  download(take.name.endsWith('.wav') ? take.name : `${base()}.wav`, new Blob([buf], { type: 'audio/wav' }));
}

// ---------------------------------------------------------------- wiring

$('rec').onclick = () => (rec ? stopRecording() : startRecording());
$('file').onchange = (e) => { const f = e.target.files[0]; if (f) loadFile(f); e.target.value = ''; };
$('demo').onclick = () => {
  if (!$('len').value) $('len').value = '290';
  $('dia').value = '2.0';
  $('mat').value = '7930';
  $('mat').onchange();
  const d = demoTake();
  setTake(d.samples, d.rate, '示範：三根輻條 800／1000／1200 N（合成）');
};
$('savewav').onclick = exportWav;
$('csv').onclick = exportResults;
$('csvp').onclick = exportPartials;
$('mat').onchange = () => { $('mulabel').classList.toggle('hidden', $('mat').value !== 'custom'); render(); };
for (const id of ['len', 'dia', 'mu']) $(id).oninput = () => take && render();
for (const id of ['maxp', 'skip', 'maxms']) $(id).onchange = run;
const drop = $('drop');
drop.ondragover = (e) => { e.preventDefault(); drop.classList.add('over'); };
drop.ondragleave = () => drop.classList.remove('over');
drop.ondrop = (e) => { e.preventDefault(); drop.classList.remove('over'); const f = e.dataTransfer.files[0]; if (f) loadFile(f); };
window.addEventListener('resize', () => take && render());

// Source link: on GitHub Pages (<account>.github.io/<repo>/...) point at that repository.
if (location.hostname.endsWith('.github.io')) {
  const account = location.hostname.split('.')[0];
  const repo = location.pathname.split('/').filter(Boolean)[0];
  if (repo) $('srclink').href = `https://github.com/${account}/${repo}/tree/main/crates/echlub-analysis`;
}

$('rec').disabled = $('demo').disabled = true;
loadWasm().then(() => {
  $('rec').disabled = $('demo').disabled = false;
  status('準備好了：錄音、選擇檔案，或先試試示範錄音。');
}).catch((e) => status(`分析模組載入失敗：${e.message || e}`, true));
