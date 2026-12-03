// The page: starts the audio, starts the Worker, hands each of them one end of a
// MessageChannel, and watches the player. If the Worker cannot be started, raises
// an error, or the player runs dry while the page is playing, the page makes the
// sound itself (the same feeder, on this thread) from where the player had got to.
"use strict";

const RATE = 48000;
const BLOCK = 512;        // frames per block; also how often the player reports (4 quanta of 128)
const AHEAD = 4096;       // frames the feeder keeps queued ahead of the player: the safety margin, and the latency
const STARVED_MS = 600;   // the player ran dry for this long: stop trusting the Worker

const $ = (id) => document.getElementById(id);
const log = (s) => { $("log").textContent = s; };

let ctx, node, worker;
let mode = "worker";
let epoch = 0;
let playedBefore = 0;     // frames played in earlier epochs: the song position survives a fallback
let last = { consumed: 0, queued: 0, underruns: 0 };
let starvedSince = 0;
let fallbackFeeder = null;

// One channel per epoch. The player gets one end; the feeder (Worker or page) the other.
function newChannel() {
  const ch = new MessageChannel();
  node.port.postMessage({ port: ch.port1, epoch }, [ch.port1]);
  return ch.port2;
}

async function start() {
  $("start").disabled = true;
  ctx = new AudioContext({ sampleRate: RATE, latencyHint: "interactive" });
  await ctx.audioWorklet.addModule("processor.js");
  node = new AudioWorkletNode(ctx, "queue-player", { numberOfInputs: 0, outputChannelCount: [2] });
  node.connect(ctx.destination);
  node.port.onmessage = (e) => onReport(e.data);
  await ctx.resume();

  try {
    worker = new Worker("worker.js");     // a classic worker (see the write-up)
  } catch (err) {
    return fallBack(`no Worker: ${err.message}`);
  }
  worker.onerror = (e) => fallBack(`the Worker raised an error: ${e.message || "(no message)"}`);
  worker.postMessage({ t: "init", rate: RATE, block: BLOCK, ahead: AHEAD });
  worker.onmessage = (e) => {
    if (e.data.t !== "ready") return;
    epoch = 1;
    const port = newChannel();
    worker.postMessage({ t: "port", port, epoch, startFrame: playedBefore }, [port]);
    $("busy").disabled = false;
    $("kill").disabled = false;
  };
  // A Worker that never answers (a blocked load, a failed script) is caught here.
  setTimeout(() => { if (mode === "worker" && epoch === 0) fallBack("the Worker did not start in 3 s"); }, 3000);
}

function fallBack(why) {
  if (mode === "page") return;
  mode = "page";
  try { worker && worker.terminate(); } catch (_) { /* gone already */ }
  // The song position the player had reached; the generator carries on from there.
  playedBefore += last.consumed;
  epoch += 1;
  const port = newChannel();
  const gen = createGenerator(RATE, playedBefore);
  fallbackFeeder = createFeeder({
    block: BLOCK, ahead: AHEAD,
    render: (n) => gen.render(n),
    send: (msg, transfer) => port.postMessage(msg, transfer),
  });
  port.onmessage = (e) => fallbackFeeder.pull(e.data);
  fallbackFeeder.start(epoch);
  starvedSince = 0;
  log(`The Worker is out (${why}). The page makes the sound now.`);
}

function onReport(r) {
  if (r.epoch !== epoch) return;
  last = r;
  // The symptom we trust is the player's: underruns that keep coming while the page is playing.
  const now = performance.now();
  if (mode === "worker" && epoch > 0) {
    if (r.queued <= 0 && r.consumed > 0) {
      if (!starvedSince) starvedSince = now;
      else if (now - starvedSince > STARVED_MS) fallBack(`the player ran dry for ${STARVED_MS} ms`);
    } else starvedSince = 0;
  }
  $("mode").textContent = mode === "worker" ? "the Worker" : "this page (fallback)";
  $("queued").textContent = Math.round((r.queued * 1000) / RATE);
  $("played").textContent = ((playedBefore + r.consumed) / RATE).toFixed(1);
  $("underruns").textContent = r.underruns;
}

$("start").onclick = () => start().catch((e) => log(String(e)));
// The point of the exercise: a busy page does not stop the sound, because the Worker feeds the player.
$("busy").onclick = () => { const t = performance.now(); while (performance.now() - t < 1000); };
$("kill").onclick = () => { worker.terminate(); log("Worker stopped. The page notices when the queue runs dry."); };
