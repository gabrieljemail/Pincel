# Pincel from CodeHS (via jsDelivr)

> **Status: not yet verified.** The steps below are a plan. CodeHS's editor sandbox has not been confirmed to run scripts
> from a CDN, and the jsDelivr route has not been tested end to end. Test the one-line import first (step 3).

## 1. Put the browser build in the repo

Commit the two files that `pincel.js` needs, both from `web/`:

- `web/pincel.js`: the loader.
- `web/pincel.wasm`: the engine, built with `scripts/build_web.ps1` (about 4.7 MB).

`pincel.js` finds `pincel.wasm` next to itself, so keep them in the same folder.

## 2. Tag a release

Pin a tag or commit, not `latest`:

```text
git tag v0.1.0
git push origin v0.1.0
```

jsDelivr serves the files at:

```text
https://cdn.jsdelivr.net/gh/USER/REPO@v0.1.0/web/pincel.js
```

jsDelivr serves GitHub files with CORS headers and a JavaScript MIME type, which browsers need for modules. Raw
`raw.githubusercontent.com` links lack the CORS header.

## 3. Test the import in CodeHS

Put this in a CodeHS program and check the console:

```javascript
import { Pincel } from "https://cdn.jsdelivr.net/gh/USER/REPO@v0.1.0/web/pincel.js";
console.log(typeof Pincel.start);   // expect "function"
```

If the import fails, CodeHS's sandbox probably blocks external scripts. Fallbacks: host the page elsewhere and use
CodeHS's Embed option, or ask CodeHS support.

## 4. Drive Pincel from code

The loader's API is in [Pincel in the browser](web.md). A minimal program:

```javascript
import { Pincel } from "https://cdn.jsdelivr.net/gh/USER/REPO@v0.1.0/web/pincel.js";

const layout = `
<Canvas background="#262626" foreground="#f7f7f7">
  <Stack orientation="vertical">
    <Text fontSize="24">Score: $score</Text>
    <Button id="play" on:click="emit(play)">Play</Button>
  </Stack>
</Canvas>`;

// Pincel draws into a <canvas>. Create one and add it to the page.
const canvas = document.createElement("canvas");
canvas.width = 400;
canvas.height = 300;
document.body.appendChild(canvas);

const ui = await Pincel.start(canvas, { layout });
ui.setVars({ score: 0 });

let score = 0;
ui.on("play", () => {        // runs when the layout emits "play"
  score += 1;
  ui.setVar("score", score); // updates $score in the layout
});
```

Common calls:

| Call | Does |
| --- | --- |
| `Pincel.start(canvas, { layout })` | Loads the engine and the layout (`layout` is XML text or a URL) |
| `ui.setVar(name, value)` / `ui.setVars({...})` | Sets layout variables (`$name`) |
| `ui.set(id, name, value)` | Sets a property on the element with that `id` |
| `ui.on(name, handler)` | Receives `emit(name)` from a layout trigger |
| `ui.load(urlOrXml)` | Replaces the UI; keeps the old one if the new layout has errors |
| `ui.stop()` | Stops the loop and removes the listeners |

Pass the layout as XML text, not a URL, when you can. Layouts and images fetched by URL are resolved relative to the
layout's address, which needs extra files hosted alongside.

## Notes

- Use `.../gh/USER/REPO@TAG/...` in every URL. Changing a tag does not update code that already pins an older one.
- Images from another site need CORS headers. Images inside the same release folder are fine.
- The engine draws on the CPU into a 2D canvas, so no WebGPU or WebGL is needed.
