// A tiny sound source, so the example has something to play: a slow arpeggio of
// decaying sine tones, computed from the frame number alone (no state besides
// the frame counter), so the same frames come out wherever they are rendered:
// in the Worker or, after a fallback, on the page.
//
// This is a classic script (no import/export) because a Worker loads it with
// importScripts and the page with <script>. Under Node it exports for the check.
"use strict";

function createGenerator(rate, startFrame) {
  const notes = [220.0, 277.18, 329.63, 440.0]; // A3, C#4, E4, A4
  const noteFrames = Math.round(rate * 0.25);   // a note every quarter of a second
  let frame = startFrame || 0;

  return {
    // The next `frames` frames, stereo interleaved (L R L R ...), in a new buffer
    // that the caller may transfer.
    render(frames) {
      const out = new Float32Array(frames * 2);
      for (let i = 0; i < frames; i++, frame++) {
        const k = Math.floor(frame / noteFrames);
        const into = frame - k * noteFrames;                 // frames since this note began
        const attack = Math.min(1, into / (rate * 0.005));   // 5 ms in: no click at a note's start
        const env = attack * Math.exp(-into / (rate * 0.18));
        const f = notes[k % notes.length];
        const v = 0.25 * env * Math.sin((2 * Math.PI * f * frame) / rate);
        out[2 * i] = v;
        out[2 * i + 1] = v;
      }
      return out;
    },
    // The frame the next render starts at.
    get frame() { return frame; },
  };
}

if (typeof module !== "undefined") module.exports = { createGenerator };
