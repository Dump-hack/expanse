import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

test("device sync pairing and recovery use the intended controls", async t => {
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
  const clipboard = [];
  const modeButtons = ["host", "join"].map(mode => ({
    dataset: { mode }, classList: { toggle() {} }, setAttribute() {},
  }));
  node("syncMode").querySelectorAll = () => modeButtons;
  globalThis.document = { getElementById: node };
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { clipboard: { writeText: async text => clipboard.push(text) } },
  });
  globalThis.window = { __TAURI__: { core: { invoke: async (name, args) => {
    requests.push(name);
    if (name === "sync_control") controls.push(args.request);
    return status;
  } } } };
  const { bindDeviceSync, refreshSync, connectionText } = await import("./device-sync.js");
  bindDeviceSync();
  const event = { preventDefault() {} };
  async function apply(connection, temporary_standalone, online) {
    status = { role: "client", connection, temporary_standalone, online, manual_temporary: false, can_return: false };
    await refreshSync();
  }

  const html = await readFile(new URL("../index.html", import.meta.url), "utf8");
  assert.doesNotMatch(html, /\bid="(?:syncReturn|syncPin|syncFingerprint|syncCode|syncApprove|syncReject|pendingPair)"/);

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

  await t.test("the host uses a local timer until the shared timer is restored", async () => {
    status = { role: "host", connection: "reconnecting", temporary_standalone: false, online: false };
    await refreshSync();
    assert.match(node("syncConnection").textContent, /Host · Reconnecting/);
    assert.equal(node("syncStateRowlabel").textContent, "Shared timer");

    status = { ...status, connection: "temporary_standalone", temporary_standalone: true };
    await refreshSync();
    assert.match(node("syncConnection").textContent, /Host · Offline standalone · Waiting for a client/);
    assert.equal(node("syncStateRowlabel").textContent, "Local timer");

    status = { ...status, online: true };
    await refreshSync();
    assert.match(node("syncConnection").textContent, /Host · Offline standalone · Restoring shared timer/);
    assert.equal(node("syncStateRowlabel").textContent, "Local timer");

    status = { ...status, connection: "connected", temporary_standalone: false };
    await refreshSync();
    assert.match(node("syncConnection").textContent, /Host · Connected · 2\/2 devices/);
    assert.equal(node("syncStateRowlabel").textContent, "Shared timer");
  });

  await t.test("the join form submits just the host IP and opaque key", async () => {
    status = { role: "standalone" };
    await refreshSync();
    assert.equal(node("syncPortRow").hidden, false);
    assert.equal(node("syncKey").disabled, true);

    modeButtons[1].onclick();
    for (const field of ["syncName", "syncInterface", "syncPort"]) {
      assert.equal(node(`${field}Row`).hidden, true);
      assert.equal(node(field).disabled, true);
    }
    for (const field of ["syncAddress", "syncKey"]) {
      assert.equal(node(`${field}Row`).hidden, false);
      assert.equal(node(field).required, true);
    }

    node("syncAddress").value = " 192.168.50.92 ";
    node("syncKey").value = " yonder1.example-opaque-value ";
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), { op: "join", ip: "192.168.50.92", connection_key: "yonder1.example-opaque-value" });
    assert.equal(node("syncKey").value, "");
  });

  await t.test("old hosts can generate a key and only unpaired hosts can expose a current key", async () => {
    const host_ip = "192.168.50.92";
    status = { role: "host", host_ip, port: 18300, needs_repair: true, peer_name: "Old client" };
    await refreshSync();
    assert.equal(node("syncHostKeyRow").hidden, false);
    assert.equal(node("syncCopyKey").hidden, true);
    assert.match(node("syncRepairHelp").textContent, /Generate a new connection key/);
    await node("syncNewKey").onclick();
    assert.deepEqual(controls.at(-1), { op: "pair_code" });

    const connection_key = "yonder1.example-opaque-value";
    const now = Math.floor(Date.now() / 1000);
    status = { role: "host", host_ip, port: 18300, connection_key, connection_key_expires_utc: now + 300 };
    await refreshSync();
    assert.equal(node("syncHostKey").textContent, connection_key);
    assert.match(node("syncExpiry").textContent, /^Valid until /);
    await node("syncCopyAddress").onclick();
    await node("syncCopyKey").onclick();
    assert.deepEqual(clipboard, [host_ip, connection_key]);

    status = { ...status, connection_key_expires_utc: now - 1 };
    await refreshSync();
    assert.equal(node("syncHostKey").textContent, "");
    assert.equal(node("syncCopyKey").hidden, true);

    status = { ...status, connection_key_expires_utc: now + 300, peer_name: "New client" };
    await refreshSync();
    assert.equal(node("syncHostKeyRow").hidden, true);
    assert.equal(node("syncHostKey").textContent, "");
  });

  await t.test("an old client can re-pair without leaving its saved group", async () => {
    const host_ip = "192.168.50.93";
    node("syncAddress").value = "";
    status = { role: "client", host_ip, group_id: "saved-group", needs_repair: true, port: 18300 };
    await refreshSync();
    assert.equal(node("syncSetup").hidden, false);
    assert.equal(node("syncMode").hidden, true);
    assert.equal(node("syncReconnectForm").hidden, true);
    assert.equal(node("syncAddress").value, host_ip);
    assert.match(node("syncRepairHelp").textContent, /pair this device once after upgrading/);
    assert.equal(node("syncGroupId").textContent, "saved-group");
    node("syncKey").value = "v1.repair-key";
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), { op: "join", ip: host_ip, connection_key: "v1.repair-key" });
    assert.equal(controls.some(request => request.op === "leave"), false);

    status = { ...status, connection: "connected", needs_repair: false };
    await refreshSync();
    assert.equal(node("syncSetup").hidden, true);
    assert.equal(node("syncReconnectForm").hidden, false);
    assert.equal(node("syncRepairHelp").hidden, true);
  });
});
