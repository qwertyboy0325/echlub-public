// The producer's half of the pull protocol, with no Worker, port or timer in
// it, so it runs the same in a Worker, on the page (the fallback) and in the
// check under Node.
//
// The player (the AudioWorklet) reports how many frames it has played. The feeder
// knows how many it has sent. Whatever is missing from `ahead` frames of
// lead is rendered now, in blocks, and sent. There is no timer: the player's
// reports are the clock, so a busy or hidden page cannot slow it down.
//
// `send(message, transferList)` carries a block to the player. A block is
// { samples: Float32Array (interleaved stereo), block, epoch }.
"use strict";

function createFeeder({ block, ahead, render, send }) {
  let epoch = 0;
  let sent = 0;       // frames sent in this epoch
  let consumed = 0;   // frames the player says it has played in this epoch

  function fill() {
    const missing = ahead - (sent - consumed);
    const blocks = Math.max(0, Math.ceil(missing / block));
    for (let i = 0; i < blocks; i++) {
      const samples = render(block);
      send({ samples, block, epoch }, [samples.buffer]);
      sent += block;
    }
    return blocks;
  }

  return {
    // A new sound start. Blocks of an older epoch are dropped by the player.
    start(newEpoch) {
      epoch = newEpoch;
      sent = 0;
      consumed = 0;
      return fill();
    },
    // The player's report: { consumed, queued, epoch }. A report from another
    // epoch (it was in flight when the epoch changed) is ignored.
    pull(report) {
      if (report.epoch !== epoch) return 0;
      consumed = report.consumed;
      return fill();
    },
    get sent() { return sent; },
    get consumed() { return consumed; },
    get epoch() { return epoch; },
  };
}

if (typeof module !== "undefined") module.exports = { createFeeder };
