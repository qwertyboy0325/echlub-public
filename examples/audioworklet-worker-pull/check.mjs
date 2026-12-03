// Checks the example without a browser: node check.mjs
//
// It loads the real generator.js, feeder.js and processor.js and wires them the
// way a Worker and an AudioWorklet are wired, with Node's own MessageChannel,
// and plays a simulated second of quanta against them. What it cannot check:
// that a real browser schedules the threads in time. For that, run the page.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { MessageChannel } from "node:worker_threads";

const require = createRequire(import.meta.url);
const { createGenerator } = require("./generator.js");
const { createFeeder } = require("./feeder.js");

// The processor file is a worklet script: it needs AudioWorkletProcessor and registerProcessor.
let Processor = null;
class FakeAudioWorkletProcessor {
  constructor() { this.port = { onmessage: null, postMessage: (m) => this.sent.push(m) }; this.sent = []; }
}
new Function("AudioWorkletProcessor", "registerProcessor", readFileSync(new URL("./processor.js", import.meta.url), "utf8"))(
  FakeAudioWorkletProcessor, (_name, cls) => { Processor = cls; });
assert.ok(Processor, "processor.js registers a processor");

const RATE = 48000, BLOCK = 512, AHEAD = 4096, QUANTUM = 128;

// A generator is a function of the frame number alone.
{
  const whole = createGenerator(RATE, 0).render(10_000);
  const g = createGenerator(RATE, 0);
  const pieces = new Float32Array(20_000);
  pieces.set(g.render(3_000), 0);       // frames 0..3000   (samples 0..6000)
  pieces.set(g.render(7_000), 6_000);   // frames 3000..10000
  assert.deepEqual(pieces, whole, "rendering in pieces gives the same frames");
  assert.deepEqual(createGenerator(RATE, 4_000).render(1_000), whole.slice(8_000, 10_000), "starting at a frame gives that frame's samples");
  assert.ok(whole.some((v) => v !== 0) && whole.every((v) => Math.abs(v) <= 0.25), "it makes sound, and not loud");
}

// The feeder keeps `ahead` frames in front of the player and ignores reports of another epoch.
{
  const out = [];
  const f = createFeeder({ block: BLOCK, ahead: AHEAD, render: (n) => new Float32Array(n * 2), send: (m) => out.push(m) });
  assert.equal(f.start(3), AHEAD / BLOCK, "the first fill is the whole lead");
  assert.equal(f.pull({ consumed: 0, epoch: 3 }), 0, "nothing played: nothing to add");
  assert.equal(f.pull({ consumed: 1024, epoch: 3 }), 2, "1024 played: two blocks make up for it");
  assert.equal(f.pull({ consumed: 5000, epoch: 2 }), 0, "a report from an old epoch is ignored");
  assert.ok(out.every((m) => m.epoch === 3 && m.block === BLOCK));
  assert.equal(f.sent, AHEAD + 1024);
}

// Feeder and player over a real MessageChannel, one simulated second of quanta.
async function play({ seconds, feedEvery }) {
  const player = new Processor();
  const ch = new MessageChannel();
  player.port.onmessage({ data: { port: ch.port1, epoch: 1 } });
  const gen = createGenerator(RATE, 0);
  const feeder = createFeeder({ block: BLOCK, ahead: AHEAD, render: (n) => gen.render(n), send: (m, t) => ch.port2.postMessage(m, t) });
  ch.port2.on("message", (r) => feeder.pull(r));
  feeder.start(1);
  const heard = [];
  const quanta = Math.round((seconds * RATE) / QUANTUM);
  for (let q = 0; q < quanta; q++) {
    // Give the "Worker" a chance to run, as a real scheduler would: messages are delivered between quanta.
    if (q % feedEvery === 0) await new Promise((r) => setImmediate(r));
    const l = new Float32Array(QUANTUM), r = new Float32Array(QUANTUM);
    player.process([], [[l, r]]);
    heard.push(...l);
  }
  ch.port1.close(); ch.port2.close();
  return { player, heard, feeder };
}

{
  const { player, heard, feeder } = await play({ seconds: 1, feedEvery: 1 });
  assert.equal(player.underruns, 0, "a fed player never runs dry");
  assert.equal(player.consumed, 48000);
  const want = createGenerator(RATE, 0).render(48000);
  for (let i = 0; i < 48000; i++) assert.equal(heard[i], want[2 * i], `frame ${i} is the generator's frame ${i}`);
  assert.ok(feeder.sent - feeder.consumed <= AHEAD + BLOCK, "the queue ahead stays bounded");
}

// Control: a feeder that is not served in time (the Worker is blocked) makes the player run dry, and the count shows it.
{
  const { player } = await play({ seconds: 1, feedEvery: 200 });
  assert.ok(player.underruns > 0, "the underrun counter can see starvation");
}

// A starved player counts underruns and plays silence, and does not crash.
{
  const player = new Processor();
  const l = new Float32Array(QUANTUM), r = new Float32Array(QUANTUM);
  player.process([], [[l, r]]);
  assert.equal(player.underruns, 0, "silence before the first block is not an underrun");
  player.blocks({ samples: new Float32Array(QUANTUM * 2).fill(0.5), block: QUANTUM, epoch: 0 });
  player.process([], [[l, r]]);
  assert.equal(l[0], 0.5);
  player.process([], [[l, r]]);
  assert.equal(player.underruns, 1, "after sound has started, an empty queue is an underrun");
  assert.ok(l.every((v) => v === 0));
}

// Epochs: older blocks are dropped, a newer one starts over.
{
  const p = new Processor();
  p.epoch = 5;
  p.blocks({ samples: new Float32Array(256), block: 128, epoch: 4 });
  assert.equal(p.queued, 0, "a block of an old epoch is dropped");
  p.blocks({ samples: new Float32Array(256), block: 128, epoch: 6 });
  assert.equal(p.epoch, 6, "a block of a newer epoch starts over");
  assert.equal(p.queued, 128, "and is kept");
}

console.log("check.mjs: OK");
