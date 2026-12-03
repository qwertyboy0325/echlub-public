# Playing sound from a Worker through an AudioWorklet, without SharedArrayBuffer

The problem: you have audio that is expensive to make (an engine, a synth, a decoder) and you
do not want it on the page's thread, where a layout or a garbage collection can make it late.
The AudioWorklet must be fed from somewhere else. The usual answer is a `SharedArrayBuffer`
ring buffer, but that needs the page to be cross-origin isolated (two response headers), and
some hosts, GitHub Pages among them, cannot send them.

This is the other answer: the Worker **posts finished blocks to the AudioWorklet over a
`MessagePort`**, and the AudioWorklet **tells the Worker how far it has got**. It needs no
headers and no shared memory. A runnable example with no dependencies is in
[`examples/audioworklet-worker-pull`](../../examples/audioworklet-worker-pull); this page
explains it.

## The shape

```
page        creates a MessageChannel, gives one end to the worklet and the other to the Worker
Worker      renders blocks  ---- {samples, block, epoch} ---->  AudioWorklet   plays 128 frames a quantum
Worker      <---- {consumed, queued, epoch} ----  AudioWorklet   every 4 quanta (512 frames)
```

The page is not in the audio path. It only starts things and shows a readout.

## Pull, not push

The Worker has **no timer**. Every report from the worklet says "I have played `consumed`
frames". The Worker knows how many it has sent, so it knows how far ahead it is, and it renders
exactly what is missing from a target lead (`ahead`) and posts it:

```js
const missing = ahead - (sent - consumed);
for (let i = 0; i < Math.ceil(missing / block); i++) { /* render a block, post it, sent += block */ }
```

Why this way:

- The player's clock is the only clock that matters. A timer in the Worker drifts against the
  audio hardware's clock; a pull cannot, because it is made of the audio clock's own ticks.
- Nothing in the loop is a timer, and browsers may throttle timers on hidden pages. The
  browser demo this is modelled on also notes that a hidden tab does not slow the pulls.
- The amount queued ahead is bounded by construction, so memory does not grow when the Worker is faster
  than real time.

`ahead` is the one number to tune. It is the safety margin and also the latency of anything
that reacts to the user (a note played live, a fader): a bigger lead survives a longer stall,
a smaller one answers sooner. The example uses 4096 frames (about 85 ms at 48 kHz); that is a
demonstration value, not a recommendation, and no latency has been measured here.

Because blocks are `Float32Array`s whose buffers are **transferred** (`postMessage(msg,
[samples.buffer])`), nothing is copied on the way, and the Worker has no copy afterwards.

## The player never waits

The worklet's `process` takes the next queued block, copies 128 frames, and if the queue is
empty fills the rest with silence and counts an **underrun**. It never blocks and never asks
anyone for anything inside `process`; the report (`postMessage`) is fire and forget. Silence
before the first block is not counted: an underrun is only a gap after sound has started.

## Epochs: starting over safely

Messages cross in both directions and can be in flight when you seek, stop or switch
producers. Every block and every report carries an **epoch** number. The player drops blocks
of an older epoch and starts over on a newer one; the producer ignores reports of any other
epoch than its own. A seek, or a change of who feeds the player, is then just "start
epoch n+1": stale blocks that were already in flight can never be played.

## A fallback that does not need the Worker to say it died

A Worker can fail to start, throw, or hang. The page watches the one thing that matters, the
**player's queue**: if it has been empty for 600 ms while sound should be playing, the page
terminates the Worker, starts a new epoch on a new channel, and runs the same feeder on its
own thread from the position the player had reached. `feeder.js` has no Worker, port or
timer in it, so the same code runs in both places. The position comes from the last report, so
up to about 100 ms of sound can repeat at the switch.

## Choices worth knowing about

- **A classic Worker** (`new Worker("worker.js")` with `importScripts`), not a module Worker.
  The browser demo this is modelled on tried module Workers and went back to classic ones
  because of a WebKit bug with several concurrent loads; check whether that still applies to you.
- **One channel per epoch**, created by the page. The worklet's own `port` carries only the
  hand-over and the readout.
- **Garbage:** each block is a new `Float32Array` and each report a new object. For a first
  version this is fine; a tighter one would recycle buffers (send them back over the port).
  Not done here.
- **Secure context:** `AudioWorklet` needs `https` or `localhost`.
- **The sound source here is not an engine**: a few decaying sines, a function of the frame
  number alone, so the same frames come out wherever they are rendered. Replace `render`.

## What is checked, and what is not

`node examples/audioworklet-worker-pull/check.mjs` runs the real `generator.js`, `feeder.js` and
`processor.js` against each other over Node's `MessageChannel` for one simulated second:
the player plays exactly the generator's frames, never underruns when fed, the queue stays
bounded, stale epochs are dropped, and a control that serves the feeder too late does produce
underruns (so the counter is shown to be able to see them).

The page itself was run in desktop Chromium: sound started, the page's thread blocked for
1.5 s without an underrun, and stopping the Worker made the page take over after 600 ms of
silence. Safari, Firefox and phones were not tried. Real scheduling under load on a slow
device is not covered by any check here.
