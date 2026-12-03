import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

test("automatic recovery needs no action and manual standalone can exit through Retry", async () => {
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
  async function apply(connection, temporary_standalone, online) {
    status = { role: "client", connection, temporary_standalone, online, manual_temporary: false, can_return: false };
    await refreshSync();
  }

  const html = await readFile(new URL("../index.html", import.meta.url), "utf8");
  assert.doesNotMatch(html, /\bid="syncReturn"/);

  await apply("reconnecting", false, false);
  assert.match(node("syncConnection").textContent, /Reconnecting/);
  assert.equal(node("syncStateRowlabel").textContent, "Shared timer");
  assert.equal(node("syncTemporary").hidden, true);
  assert.equal(node("syncReconnectForm").hidden, false);

  await apply("temporary_standalone", true, false);
  assert.match(node("syncConnection").textContent, /Reconnecting in the background/);
  assert.equal(connectionText({ connection: "temporary_standalone", devices: 1 }), "Offline standalone");
  assert.equal(node("syncStateRowlabel").textContent, "Local timer");
  assert.equal(node("syncReconnectForm").hidden, false);

  await apply("temporary_standalone", true, true);
  assert.match(node("syncConnection").textContent, /Waiting for the host timer/);
  assert.equal(node("syncStateRowlabel").textContent, "Local timer");
  assert.equal(node("syncReconnectForm").hidden, false);

  await apply("connected", false, true);
  assert.equal(node("syncStateRowlabel").textContent, "Shared timer");
  assert.match(node("syncConnection").textContent, /Connected · 2\/2 devices/);
  assert.equal(nodes.has("syncReturn"), false);
  assert.deepEqual(requests, Array(4).fill("sync_status"));

  status = {
    role: "client", connection: "temporary_standalone", temporary_standalone: true,
    manual_temporary: true, online: true, can_return: false, host_ip: "192.168.50.92", port: 17685,
  };
  await refreshSync();
  node("syncRetryPort").valueAsNumber = status.port;
  const submit = () => node("syncReconnectForm").onsubmit({ preventDefault() {} });

  assert.match(node("syncConnection").textContent, /Temporary standalone mode · Waiting for the host timer/);
  await submit();
  assert.deepEqual(controls, [{ op: "reconnect", ip: "192.168.50.92", port: 17685 }]);

  status.can_return = true;
  await refreshSync();
  assert.match(node("syncConnection").textContent, /Host timer available/);
  assert.equal(node("syncReconnectForm").hidden, false);

  node("syncRetryIp").value = "192.168.50.91";
  await submit();
  assert.deepEqual(controls.at(-1), { op: "reconnect", ip: "192.168.50.91", port: 17685 });
  assert.notEqual(node("syncConfirm").open, true);

  node("syncRetryIp").value = status.host_ip;
  await submit();
  assert.equal(node("syncConfirm").open, true);
  assert.equal(controls.length, 2);
  node("syncConfirm").returnValue = "ok";
  node("syncConfirm").close();
  await new Promise(setImmediate);
  assert.deepEqual(controls.at(-1), { op: "return" });
});
