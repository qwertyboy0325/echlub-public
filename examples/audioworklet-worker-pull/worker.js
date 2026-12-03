// The Worker: renders blocks when the player asks and posts them straight to
// the AudioWorklet over a MessagePort that the page handed over. It has no
// timer and does not touch the page. A classic worker on purpose (see the write-up).
//
// From the page:  {t:"init", rate, block, ahead}
//                 {t:"port", port, epoch, startFrame}   (the port is transferred)
// To the page:    {t:"ready"}   once, when init is done
"use strict";

importScripts("generator.js", "feeder.js");

let cfg = null;
let feeder = null;

onmessage = (e) => {
  const m = e.data;
  if (m.t === "init") {
    cfg = m;
    postMessage({ t: "ready" });
  } else if (m.t === "port" && cfg) {
    const gen = createGenerator(cfg.rate, m.startFrame);
    feeder = createFeeder({
      block: cfg.block,
      ahead: cfg.ahead,
      render: (n) => gen.render(n),
      send: (msg, transfer) => m.port.postMessage(msg, transfer),
    });
    // The player's reports arrive here; each one makes the feeder top the queue up.
    m.port.onmessage = (ev) => feeder.pull(ev.data);
    feeder.start(m.epoch);
  }
};
