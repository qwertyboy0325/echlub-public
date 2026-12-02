// "Video clip": record 15 to 30 s of what the page plays into one video file the
// visitor saves, with the browser's own parts only: a canvas drawn each frame
// (the app's canvas in the middle of a portrait 1080x1920 picture, the song's
// title and a small EchLub mark above it, a spectrum below), canvas.captureStream,
// a MediaStreamAudioDestinationNode tapped from the same graph the page plays
// through (and an AnalyserNode for the spectrum), and MediaRecorder. No library.
//
// The clip is the song played in real time from the playhead, so the page
// seeks there and plays, and starts the recorder when the first block of the
// song reaches the player's output (the player queue still holds a moment of
// older sound; it is never recorded).
//
// Phases: idle, pausing (paused, waiting for a block that proves it),
// starting (play sent, waiting for the first block the transport played in),
// output (waiting for that block to reach the output), recording.

const W = 1080, H = 1920;
// Where the app's picture goes (between the title and the spectrum), and the spectrum's box.
const APP = { y: 300, h: 1240 };
const SPEC = { x: 60, y: 1590, w: 960, h: 250, bars: 56 };

// The recorder's formats, best first: MP4 (H.264 and AAC: Safari, newer Chrome) is what Threads and Instagram take;
// WebM is the fallback (Firefox, older Chrome).
const MIMES = [
  "video/mp4;codecs=avc1.640028,mp4a.40.2", "video/mp4;codecs=avc1.4d0028,mp4a.40.2", "video/mp4;codecs=avc1.42E01E,mp4a.40.2",
  "video/mp4;codecs=avc1,mp4a.40.2", "video/mp4",
  "video/webm;codecs=vp9,opus", "video/webm;codecs=vp8,opus", "video/webm",
];

export function supported() {
  return typeof MediaRecorder === "function" && typeof HTMLCanvasElement !== "undefined" && typeof HTMLCanvasElement.prototype.captureStream === "function";
}

// `want` ("mp4" or "webm") limits the choice (for the page's checks); the first format the browser says it records.
export function pickMime(want = "") {
  const ok = (m) => { try { return MediaRecorder.isTypeSupported(m); } catch (_) { return false; } };
  return MIMES.filter((m) => !want || m.startsWith(`video/${want}`)).find(ok) || "";
}

// A rounded rectangle path (CanvasRenderingContext2D.roundRect is Safari 16+, Chrome 99+).
function rr(g, x, y, w, h, r) {
  if (typeof g.roundRect === "function") { g.roundRect(x, y, w, h, r); return; }
  r = Math.min(r, w / 2, h / 2);
  g.moveTo(x + r, y); g.arcTo(x + w, y, x + w, y + h, r); g.arcTo(x + w, y + h, x, y + h, r); g.arcTo(x, y + h, x, y, r); g.arcTo(x, y, x + w, y, r); g.closePath();
}

const mmss = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

// `env`: { $, pump, rate, T, toast, startSound, saveBlob, report(k, v), params }
export function createClip(env) {
  const { $, pump, rate: RATE, T, toast, startSound, saveBlob, report, params } = env;
  const LENGTHS = (params.get("clip_s") || "15,20,30").split(",").map(Number).filter((n) => n > 0);
  const st = { phase: "idle", mime: "", want: params.get("clip_mime") || "", length: LENGTHS.includes(20) ? 20 : LENGTHS[0], startSec: 0, seconds: 0,
    playFrame: 0, recFrom: 0, since: 0, result: null, error: "", frames: 0, aborted: "", picture: null };
  let tap = null, canvas = null, g = null, rec = null, chunks = [], raf = 0, timer = 0, dlg = 0, last = null;
  const status = () => { try { return JSON.parse(pump.handle.status()); } catch (_) { return {}; } };
  const posSec = () => (status().position || 0) / RATE;
  const endSec = () => (status().endFrame || 0) / RATE;
  // What the clip would be if started now: from the playhead, the chosen length, shortened where the song ends (a moment of tail is kept).
  function plan() {
    const start = posSec(), end = endSec();
    let seconds = st.length;
    if (end > 0 && start + seconds > end + 2) seconds = Math.max(3, Math.min(seconds, end + 2 - start));
    return { start, seconds: Math.round(seconds * 10) / 10, end };
  }
  const publish = () => report("clip", { phase: st.phase, mime: st.mime, startSec: st.startSec, seconds: st.seconds, result: st.result, error: st.error, frames: st.frames, aborted: st.aborted, picture: st.picture });

  // ---- the dialog
  function refreshDialog() {
    const p = plan();
    const short = p.seconds < st.length - 0.05;
    $("clip-start").textContent = T(`Starts at the playhead, ${mmss(p.start)}.`, `從播放頭 ${mmss(p.start)} 開始。`) +
      (short ? " " + T(`The song ends at ${mmss(p.end)}, so the clip is ${Math.round(p.seconds)} s.`, `歌在 ${mmss(p.end)} 結束，所以影片是 ${Math.round(p.seconds)} 秒。`) : "");
  }
  function open() {
    if (st.phase !== "idle") return;
    if (!supported()) { toast(T("This browser cannot record video.", "這個瀏覽器不能錄影片。")); return; }
    const box = $("clip-len");
    box.textContent = "";
    for (const n of LENGTHS) {
      const l = document.createElement("label");
      const r = document.createElement("input");
      r.type = "radio"; r.name = "cliplen"; r.value = String(n); r.checked = n === st.length;
      r.addEventListener("change", () => { st.length = n; refreshDialog(); });
      l.append(r, ` ${n} ${T("s", "秒")}`);
      box.append(l);
    }
    $("clipbox").hidden = false;
    refreshDialog();
    clearInterval(dlg);
    dlg = setInterval(refreshDialog, 300);
    $("clip-go").focus();
  }
  function close() { $("clipbox").hidden = true; clearInterval(dlg); }

  // ---- the tap on the audio graph (made once, when the first clip starts)
  function ensureTap() {
    if (tap) return tap;
    const ctx = pump.ctx;
    const dest = ctx.createMediaStreamDestination();
    const an = ctx.createAnalyser();
    an.fftSize = 2048; an.smoothingTimeConstant = 0.72; an.minDecibels = -88; an.maxDecibels = -18;
    pump.out.connect(dest);
    pump.out.connect(an);
    tap = { dest, an, bins: new Uint8Array(an.frequencyBinCount) };
    return tap;
  }

  // ---- the picture
  function logo(x, y, s) {
    g.fillStyle = "#6c9bff";
    g.beginPath(); rr(g, x, y, s, s, s * 0.24); g.fill();
    g.fillStyle = "#0b1020";
    for (const [i, h] of [0.34, 0.62, 0.44, 0.72, 0.28].entries()) {
      const bw = s * 0.09, gap = s * 0.055, left = x + (s - (5 * bw + 4 * gap)) / 2;
      g.beginPath(); rr(g, left + i * (bw + gap), y + (s - s * h) / 2, bw, s * h, bw / 2); g.fill();
    }
  }
  function fitText(text, maxW, size, weight) {
    let s = size;
    for (; s > 30; s -= 2) { g.font = `${weight} ${s}px ${FONT}`; if (g.measureText(text).width <= maxW) break; }
    g.font = `${weight} ${s}px ${FONT}`;
    return s;
  }
  const FONT = '-apple-system, BlinkMacSystemFont, "Segoe UI", "Noto Sans TC", "PingFang TC", Roboto, Helvetica, Arial, sans-serif';
  let drawn = 0;
  function frame(now) {
    raf = requestAnimationFrame(frame);
    // 30 pictures a second are what is recorded: a frame in two costs the main thread, which also renders the song, half.
    if (now - drawn < 30) return;
    drawn = now;
    const app = $("app");
    const bg = g.createLinearGradient(0, 0, 0, H);
    bg.addColorStop(0, "#26262b"); bg.addColorStop(1, "#141416");
    g.fillStyle = bg; g.fillRect(0, 0, W, H);
    // title and mark
    g.textBaseline = "alphabetic"; g.textAlign = "left";
    logo(60, 74, 76);
    g.fillStyle = "#ececee"; g.font = `700 46px ${FONT}`; g.fillText("EchLub", 150, 126);
    g.fillStyle = "#a0a0a8"; g.font = `400 30px ${FONT}`; g.textAlign = "right"; g.fillText(T("DAW in the browser", "瀏覽器裡的 DAW"), W - 60, 124); g.textAlign = "left";
    fitText(pump.title || "EchLub", W - 120, 76, 700);
    g.fillStyle = "#ececee"; g.fillText(pump.title || "EchLub", 60, 244);
    // the app's own picture, as large as the middle allows
    if (app && app.width > 0 && app.height > 0) {
      const k = Math.min(W / app.width, APP.h / app.height);
      const w = app.width * k, h = app.height * k, x = (W - w) / 2, y = APP.y + (APP.h - h) / 2;
      g.save(); g.beginPath(); rr(g, x, y, w, h, 18); g.clip();
      try { g.drawImage(app, x, y, w, h); } catch (_) { /* a frame the browser would not read: the next one will do */ }
      g.restore();
    }
    // spectrum: log-spaced bars from about 50 Hz to 14 kHz
    const { an, bins } = tap;
    an.getByteFrequencyData(bins);
    const hz = (an.context.sampleRate / 2) / bins.length;
    const gap = 6, bw = (SPEC.w - gap * (SPEC.bars - 1)) / SPEC.bars;
    const grad = g.createLinearGradient(0, SPEC.y + SPEC.h, 0, SPEC.y);
    grad.addColorStop(0, "#6c9bff"); grad.addColorStop(1, "#ff7ab6");
    g.fillStyle = grad;
    for (let i = 0; i < SPEC.bars; i++) {
      const f0 = 50 * Math.pow(14000 / 50, i / SPEC.bars), f1 = 50 * Math.pow(14000 / 50, (i + 1) / SPEC.bars);
      const a = Math.max(0, Math.floor(f0 / hz)), b = Math.max(a + 1, Math.ceil(f1 / hz));
      let m = 0;
      for (let k = a; k < b && k < bins.length; k++) m = Math.max(m, bins[k]);
      const v = Math.pow(m / 255, 1.25);
      const h = Math.max(8, v * SPEC.h);
      g.beginPath(); rr(g, SPEC.x + i * (bw + gap), SPEC.y + SPEC.h - h, bw, h, bw / 2); g.fill();
    }
    // progress
    const done = st.phase === "saving" ? 1 : st.phase === "recording" ? Math.min(1, (pump.consumed - st.recFrom) / (st.seconds * RATE)) : 0;
    g.fillStyle = "#3a3a3f"; g.beginPath(); rr(g, 60, 1876, W - 120, 8, 4); g.fill();
    g.fillStyle = "#6c9bff"; g.beginPath(); rr(g, 60, 1876, Math.max(8, (W - 120) * done), 8, 4); g.fill();
    st.frames++;
  }

  // ---- the run
  function bar(msg, { cancel = false, save = false, share = false } = {}) {
    $("clipbar").hidden = false;
    $("clip-msg").textContent = msg;
    $("clip-cancel").hidden = !cancel;
    $("clip-save").hidden = !save;
    $("clip-share").hidden = !share;
    $("clip-x").hidden = cancel;
  }
  function stopTimers() { clearInterval(timer); timer = 0; cancelAnimationFrame(raf); raf = 0; document.removeEventListener("visibilitychange", onHidden); }
  function abort(why, text) {
    stopTimers();
    st.phase = "idle"; st.aborted = why;
    if (rec && rec.state !== "inactive") { rec.onstop = null; try { rec.stop(); } catch (_) { /* already over */ } }
    rec = null; chunks = [];
    try { pump.handle.transport_pause_at(st.startSec); } catch (_) { /* the app is gone */ }
    if (text) { bar(text); toast(text, null, 8000); } else $("clipbar").hidden = true;
    publish();
  }
  function onHidden() { if (document.hidden && st.phase !== "idle") abort("hidden", T("Recording stopped: the page was in the background. Keep it in front while it records.", "錄影中斷：頁面跑到背景了。錄影時請保持在前景。")); }

  async function start() {
    close();
    if (st.phase !== "idle") return;
    // The tap (a button's click) turns the sound on: a phone allows sound only inside it.
    if (pump.mode !== "audio") await startSound();
    if (pump.mode !== "audio") { toast(T("The clip needs the sound on. Tap Start sound, then try again.", "錄影需要開啟聲音。請先按開啟聲音，再試一次。"), null, 6000); return; }
    const mime = pickMime(st.want);
    if (!mime) { toast(T("This browser cannot record MP4 or WebM video.", "這個瀏覽器沒辦法錄 MP4 或 WebM 影片。"), null, 6000); return; }
    ensureTap();
    if (!canvas) {
      canvas = document.createElement("canvas");
      canvas.width = W; canvas.height = H;
      // In the page (out of sight), as a few browsers draw and capture only canvases that are.
      canvas.style.cssText = "position:fixed;left:0;top:0;width:2px;height:2px;opacity:0;pointer-events:none";
      canvas.setAttribute("aria-hidden", "true");
      document.body.append(canvas);
      g = canvas.getContext("2d", { alpha: false });
    }
    const p = plan();
    Object.assign(st, { mime, startSec: p.start, seconds: p.seconds, phase: "pausing", since: performance.now(), result: null, error: "", aborted: "", frames: 0, picture: null });
    // The song's first ten seconds are compared with the native reference: a seek and a new start would spoil that comparison.
    if (!pump.player.hashDone) pump.reference = null;
    pump.handle.transport_pause_at(p.start);
    bar(T("Getting ready…", "準備中…"), { cancel: true });
    document.addEventListener("visibilitychange", onHidden);
    timer = setInterval(poll, 40);
    publish();
  }

  // Called by the page's pump for every batch of blocks it renders: `flags` has a byte per block (1: the transport played in it),
  // `sentBefore` is the frame count the first block starts at in the player's timeline.
  function onBlocks(flags, sentBefore, block) {
    if (st.phase === "pausing" && flags.length && flags[flags.length - 1] === 0) {
      st.phase = "starting"; st.since = performance.now();
      pump.handle.transport_play_from(st.startSec);
    } else if (st.phase === "starting") {
      // The pause is behind us: the first block played is the song's start.
      const i = flags.indexOf(1);
      if (i >= 0) { st.playFrame = sentBefore + i * block; st.phase = "output"; st.since = performance.now(); }
    }
  }

  function poll() {
    if (st.phase === "idle") return;
    const waited = performance.now() - st.since;
    if (pump.mode !== "audio") { abort("sound-off", T("Recording stopped: the sound was turned off.", "錄影中斷：聲音被關掉了。")); return; }
    if (st.phase === "pausing" || st.phase === "starting" || st.phase === "output") {
      if (waited > 8000) { abort("stuck", T("The clip could not start: the song did not play.", "影片沒辦法開始：歌沒有播起來。")); return; }
      // The player's output reached the song's first frame. Its count of frames played comes every 50 ms, so it may be
      // that much behind: start that much early (a moment of silence at the head is better than a clipped first note).
      if (st.phase === "output" && pump.consumed >= st.playFrame - 1800) begin();
      return;
    }
    if (st.phase === "recording") {
      const got = pump.consumed - st.recFrom;
      bar(T(`Recording ${mmss(got / RATE)} / ${mmss(st.seconds)}`, `錄影中 ${mmss(got / RATE)} / ${mmss(st.seconds)}`), { cancel: true });
      if (!st.picture && got > st.seconds * RATE * 0.6) st.picture = sample();
      if (got >= st.seconds * RATE) finish();
    }
  }

  // How many different colours the picture has in the app's box and in the spectrum's (a check that the app's canvas was
  // really drawn into the video, and that the spectrum moves: a blank frame has one).
  function sample() {
    const colours = (x, y, w, h) => {
      const d = g.getImageData(x, y, w, h).data, seen = new Set();
      for (let i = 0; i < d.length; i += 4 * 3) seen.add((d[i] >> 3) << 10 | (d[i + 1] >> 3) << 5 | (d[i + 2] >> 3));
      return seen.size;
    };
    return { app: colours(0, APP.y, W, APP.h), spectrum: colours(SPEC.x, SPEC.y, SPEC.w, SPEC.h) };
  }

  function begin() {
    const stream = new MediaStream([...canvas.captureStream(30).getVideoTracks(), ...tap.dest.stream.getAudioTracks()]);
    try {
      rec = new MediaRecorder(stream, { mimeType: st.mime, videoBitsPerSecond: 6_000_000, audioBitsPerSecond: 192_000 });
    } catch (e) { abort("recorder", T(`The browser would not start the recorder (${e.message}).`, `瀏覽器沒辦法啟動錄影（${e.message}）。`)); return; }
    chunks = [];
    rec.ondataavailable = (e) => { if (e.data && e.data.size) chunks.push(e.data); };
    rec.onerror = (e) => abort("recorder", T(`The recorder stopped: ${(e.error && e.error.message) || "error"}.`, `錄影出錯：${(e.error && e.error.message) || "error"}。`));
    drawn = 0;
    frame(performance.now());
    st.recFrom = pump.consumed; st.phase = "recording";
    rec.start(1000);
    publish();
  }

  function finish() {
    st.phase = "saving";
    const r = rec; rec = null;
    r.onstop = async () => {
      cancelAnimationFrame(raf); raf = 0;
      const type = (r.mimeType || st.mime).split(";")[0];
      const blob = new Blob(chunks, { type });
      chunks = [];
      stopTimers();
      pump.handle.transport_pause_at(st.startSec);
      const ext = type === "video/mp4" ? "mp4" : "webm";
      const name = `${(pump.title || "EchLub").replace(/[^\p{L}\p{N}_-]+/gu, "-").replace(/^-+|-+$/g, "") || "EchLub"}-clip.${ext}`;
      const head = new Uint8Array(await blob.slice(0, 12).arrayBuffer());
      st.result = { name, type, bytes: blob.size, head: [...head].map((b) => b.toString(16).padStart(2, "0")).join(""), seconds: st.seconds };
      st.phase = "idle";
      last = { blob, name, type };
      if (!blob.size) { st.error = "empty"; toast(T("The recorder gave an empty file. Try again.", "錄出來的檔案是空的，請再試一次。"), null, 8000); bar(T("The recording was empty.", "錄到的是空的。")); publish(); return; }
      const mb = (blob.size / 1048576).toFixed(1);
      const share = typeof navigator.canShare === "function" && (() => { try { return navigator.canShare({ files: [new File([blob], name, { type })] }); } catch (_) { return false; } })();
      bar(T(`Video ready: ${name} (${mb} MB)`, `影片好了：${name}（${mb} MB）`), { save: true, share });
      const webm = ext === "webm"
        ? " " + T("This browser records WebM; Threads, Instagram and the iPhone's Photos want MP4, so it may need converting first.", "這個瀏覽器錄出的是 WebM；Threads、Instagram 和 iPhone 相簿要 MP4，可能要先轉檔。")
        : "";
      // A computer saves it at once; on a phone a save needs a fresh tap (the bar's buttons), as a download started long after the last one may be refused.
      if (!matchMedia("(pointer: coarse)").matches) saveBlob(blob, name, webm);
      else toast(T(`Video ready (${mb} MB). Tap Save or Share below.`, `影片好了（${mb} MB）。請按下方的儲存或分享。`) + webm, null, 12000);
      publish();
    };
    try { r.stop(); } catch (_) { r.onstop(); }
  }

  $("clip").addEventListener("click", open);
  $("clip-go").addEventListener("click", () => { start().catch((e) => { abort("error", String(e && e.message ? e.message : e)); }); });
  $("clip-no").addEventListener("click", close);
  $("clipbox").addEventListener("keydown", (e) => { if (e.key === "Escape") close(); });
  $("clip-cancel").addEventListener("click", () => abort("cancelled"));
  $("clip-x").addEventListener("click", () => { $("clipbar").hidden = true; });
  $("clip-save").addEventListener("click", () => { if (last) saveBlob(last.blob, last.name, ""); });
  $("clip-share").addEventListener("click", async () => {
    if (!last) return;
    try { await navigator.share({ files: [new File([last.blob], last.name, { type: last.type })], title: pump.title || "EchLub" }); }
    catch (e) { if (!e || e.name !== "AbortError") toast(T("Sharing did not work here: use Save instead.", "這裡沒辦法分享：請改用儲存。"), null, 6000); }
  });
  if (!supported()) $("clip").hidden = true;
  return { state: st, onBlocks, open, start };
}
