# An AudioWorklet fed by a Worker, without SharedArrayBuffer

Run it (any static file server works; `localhost` counts as a secure context):

```sh
cd examples/audioworklet-worker-pull
python3 -m http.server 8000
# open http://localhost:8000/ and press Start
```

You hear a slow arpeggio. The sound is made in a Worker and played by an
AudioWorklet; the page only starts them. Two buttons show what that buys:

- **Block this page for 1 s** freezes the page's thread. The sound goes on and the
  underrun count stays at 0, because the page is not in the audio path.
- **Stop the Worker** kills the sound maker. When the player has run dry for 600 ms the
  page starts making the sound itself, from where the player had got to.

The write-up is [`docs/guides/audioworklet-from-a-worker.md`](../../docs/guides/audioworklet-from-a-worker.md).

## Files

| File | Runs in | What it does |
| --- | --- | --- |
| `generator.js` | Worker, page | A tiny sound source (a function of the frame number). Stands in for an engine. |
| `feeder.js` | Worker, page | The producer's half of the pull protocol: keeps `ahead` frames queued. No timer, no port. |
| `worker.js` | Worker | Glue: receives a port, runs a feeder on it. |
| `processor.js` | AudioWorklet | Plays queued blocks, counts underruns, reports how far it has got every 512 frames. |
| `main.js`, `index.html` | page | Starts everything, watches the player, falls back to the page. |
| `check.mjs` | Node | Runs the real generator, feeder and processor against each other (no browser). |

## Check it

```sh
node examples/audioworklet-worker-pull/check.mjs
```

The check covers the protocol (lead kept, stale epochs dropped, underruns counted, with a
control that starves the player on purpose). It does not cover real browser scheduling:
that needs the page. The page has been run in desktop Chromium only.
