import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const html = await readFile(new URL("../cursor.html", import.meta.url), "utf8");
const page = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1].replace(/^\s*import [^\n]+;/gm, "");

for (const [scenario, state, countdown] of [
  ["scheduled heads-up", { phase: "working", next_break_in: 60 }, "1:00"],
  ["final countdown", { phase: "working", next_break_in: 5 }, "5"],
  ["preview while paused", { phase: "paused" }, "1:00"],
]) {
  test(`a hidden cursor window shows the ${scenario} before its first paint`, async () => {
    const countdownElement = {};
    const elements = {
      pill: { offsetWidth: 160, offsetHeight: 38 },
      badge: {},
      label: {
        set innerHTML(markup) {
          countdownElement.textContent = markup.match(/<span id="n">(.*?)<\/span>/)?.[1];
        },
      },
      n: countdownElement,
    };
    const sizes = [];
    await vm.runInNewContext(`(async () => { ${page} })()`, {
      document: { getElementById: id => elements[id] },
      // A hidden native WebView can wait until it is shown to deliver a paint frame.
      requestAnimationFrame() {},
      setInterval() {},
      clockBadge: () => "",
      setClock() {},
      playSound() {},
      initI18n() {},
      t: (key, args) => key.replace(/\{(\w+)\}/g, (_, name) => args[name]),
      listen() {},
      invoke: async (name, args) => {
        if (name === "get_settings") return { prebreak_secs: 60, prebreak_visible_secs: 20 };
        if (name === "get_state") return state;
        if (name === "fit_window") sizes.push([args.width, args.height]);
      },
    });
    assert.equal(countdownElement.textContent, countdown);
    assert.deepEqual(sizes, [[201, 79]]);
  });
}
