// The AudioWorklet: plays the blocks it is sent, 128 frames a quantum, and every
// 4 quanta (512 frames) tells whoever feeds it how far it has got. It never
// waits: if a block is not there, that part of the quantum is silence and the
// underrun is counted.
//
// From the page:   {port, epoch}   the MessagePort blocks come on (and reports go back on); a new epoch starts over
// On that port:    {samples, block, epoch}  in;  {consumed, queued, epoch}  out
// To the page:     {consumed, queued, underruns, epoch}  about every 100 ms
"use strict";

class QueuePlayer extends AudioWorkletProcessor {
  constructor() {
    super();
    this.epoch = 0;
    this.link = null;
    this.reset();
    this.port.onmessage = (e) => {
      const d = e.data;
      if (!d.port) return;
      this.epoch = d.epoch;
      this.reset();
      this.link = d.port;
      this.link.onmessage = (m) => this.blocks(m.data);
    };
  }

  reset() {
    this.queue = [];      // Float32Arrays, interleaved stereo
    this.head = null;     // the one being played
    this.at = 0;          // index into head
    this.queued = 0;      // frames waiting (head's rest included)
    this.consumed = 0;    // frames played in this epoch
    this.underruns = 0;
    this.started = false; // true once something has played: silence before that is not an underrun
    this.sincePull = 0;
    this.sinceReport = 0;
  }

  // Blocks of an older epoch are dropped; a newer one starts over.
  blocks(d) {
    if (d.epoch < this.epoch) return;
    if (d.epoch > this.epoch) { this.epoch = d.epoch; this.reset(); }
    this.queue.push(d.samples);
    this.queued += d.samples.length / 2;
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    const left = out[0];
    const right = out[1] || out[0];
    const n = left.length;
    let i = 0;
    while (i < n) {
      if (!this.head) {
        this.head = this.queue.shift() || null;
        this.at = 0;
        if (!this.head) break;
      }
      const h = this.head;
      while (i < n && this.at < h.length) {
        left[i] = h[this.at];
        right[i] = h[this.at + 1];
        this.at += 2;
        i++;
      }
      if (this.at >= h.length) this.head = null;
    }
    this.consumed += i;
    this.queued -= i;
    if (i > 0) this.started = true;
    if (i < n) {
      for (let k = i; k < n; k++) { left[k] = 0; right[k] = 0; }
      if (this.started) this.underruns++;
    }

    // The pull: how far the player has got, to whoever feeds it.
    this.sincePull += n;
    if (this.link && this.sincePull >= 512) {
      this.sincePull = 0;
      this.link.postMessage({ consumed: this.consumed, queued: this.queued, epoch: this.epoch });
    }
    // The page's readout.
    this.sinceReport += n;
    if (this.sinceReport >= 4800) {
      this.sinceReport = 0;
      this.port.postMessage({ consumed: this.consumed, queued: this.queued, underruns: this.underruns, epoch: this.epoch });
    }
    return true;
  }
}
registerProcessor("queue-player", QueuePlayer);
