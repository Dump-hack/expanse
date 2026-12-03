import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

test("offline timer remains local until the user confirms return", async () => {
  const nodes = new Map();
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, {
      options: [],
      querySelector: selector => node(id + selector),
      querySelectorAll: () => [],
      setAttribute() {},
      removeAttribute() {},
      addEventListener(name, listener) { this[name] = listener; },
      showModal() { this.open = true; },
    });
    return nodes.get(id);
  };
  let status;
  const requests = [];
  const controls = [];
  globalThis.document = { getElementById: node };
  globalThis.window = { __TAURI__: { core: { invoke: async (name, args) => {
    requests.push(name);
    if (name === "sync_control") controls.push(args.request);
    return status;
  } } } };
  const { bindDeviceSync, refreshSync, connectionText } = await import("./device-sync.js");
  bindDeviceSync();
  async function apply(connection, temporary_standalone, online, can_return = false) {
    status = { role: "client", connection, temporary_standalone, online, can_return };
    await refreshSync();
  }

  const html = await readFile(new URL("../index.html", import.meta.url), "utf8");
  assert.match(html, /\bid="syncReturn"/);

  await apply("reconnecting", false, false);
  assert.match(node("syncConnection").textContent, /Reconnecting/);
  assert.equal(node("syncStateRowlabel").textContent, "Shared timer");
  assert.equal(node("syncReturn").hidden, true);

  await apply("temporary_standalone", true, false);
  assert.match(node("syncConnection").textContent, /Reconnecting in the background/);
  assert.equal(connectionText(status), "Offline standalone");
  assert.equal(node("syncStateRowlabel").textContent, "Local timer");
  assert.equal(node("syncReturn").hidden, false);
  assert.equal(node("syncReturn").disabled, true);
  assert.equal(node("syncReconnectForm").hidden, false);

  await apply("temporary_standalone", true, true);
  assert.match(node("syncConnection").textContent, /Waiting for the host timer/);
  assert.equal(node("syncReturn").disabled, true);

  await apply("temporary_standalone", true, true, true);
  assert.match(node("syncConnection").textContent, /Host timer available/);
  assert.equal(node("syncStateRowlabel").textContent, "Local timer");
  assert.equal(node("syncReturn").disabled, false);
  assert.equal(node("syncReconnectForm").hidden, true);
  assert.deepEqual(requests, Array(4).fill("sync_status"));

  node("syncReturn").onclick();
  assert.equal(node("syncConfirm").open, true);
  assert.deepEqual(controls, []);
  status = { role: "client", connection: "connected", temporary_standalone: false, online: true };
  node("syncConfirm").returnValue = "ok";
  node("syncConfirm").close();
  await new Promise(setImmediate);
  assert.deepEqual(controls, [{ op: "return" }]);
  assert.equal(node("syncStateRowlabel").textContent, "Shared timer");
  assert.match(node("syncConnection").textContent, /Connected · 2\/2 devices/);
});
