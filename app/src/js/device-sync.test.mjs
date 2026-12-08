import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

test("device sync pairing and recovery use the intended controls", async t => {
  const nodes = new Map();
  const element = () => ({
    children: [],
    dataset: {},
    options: [],
    value: "",
    classList: { toggle() {} },
    focus() { this.focused = true; },
    append(...children) { this.children.push(...children); },
    replaceChildren(...children) { this.children = children; },
    setAttribute() {},
  });
  const node = id => {
    if (!nodes.has(id)) nodes.set(id, {
      ...element(),
      querySelector: selector => node(id + selector),
      querySelectorAll: () => [],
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
  globalThis.document = { getElementById: node, createElement: element };
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { clipboard: { writeText: async text => clipboard.push(text) } },
  });
  globalThis.window = { __TAURI__: { core: { invoke: async (name, args) => {
    requests.push(name);
    if (name === "sync_control") controls.push(args.request);
    return status;
  } } } };
  const { bindDeviceSync, refreshSync, connectionText, parseInvitation, formatInvitation } = await import("./device-sync.js");
  bindDeviceSync();
  const event = { preventDefault() {} };
  const key = `YL1-${"Ab0_".repeat(22)}`;
  const hostIp = "192.168.50.92";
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
  await node("syncRetry").onclick();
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

  await t.test("create a group with no form values, with optional host overrides", async () => {
    status = { role: "standalone", recommended_ip: hostIp };
    await refreshSync();
    assert.equal(node("syncHostOptions").open || false, false);
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), { op: "host" });

    node("syncHostOptions").open = true;
    node("syncName").value = " Office Mac ";
    node("syncInterface").value = hostIp;
    node("syncPort").value = "18291";
    node("syncPort").valueAsNumber = 18291;
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), {
      op: "host", device_name: "Office Mac", ip: hostIp, port: 18291,
    });
    node("syncHostOptions").open = false;
    node("syncName").value = "";
  });

  await t.test("join by pasting one invitation or enter a legacy host IP and key", async () => {
    status = { role: "standalone" };
    await refreshSync();
    modeButtons[1].onclick();

    const invitation = `Expanse ${hostIp} ${key}`;
    assert.equal(formatInvitation(hostIp, key), invitation);
    assert.deepEqual(parseInvitation(`   ${invitation}\n`), { ip: hostIp, connection_key: key });
    assert.equal(parseInvitation(`Expanse ${hostIp}`), null);
    assert.equal(parseInvitation(`Expanse ${hostIp} not-a-key`), null);
    const ipv6 = "fd01::101";
    assert.deepEqual(parseInvitation(formatInvitation(ipv6, key)), { ip: ipv6, connection_key: key });

    node("syncManualJoin").open = false;
    node("syncInvite").value = "This is not an invitation";
    const before = controls.length;
    await node("syncPairForm").onsubmit(event);
    assert.equal(controls.length, before);
    assert.equal(node("syncError").hidden, false);
    assert.ok(node("syncError").textContent);

    node("syncInvite").value = invitation;
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), { op: "join", ip: hostIp, connection_key: key });
    assert.equal(node("syncInvite").value, invitation);

    node("syncManualJoin").open = true;
    node("syncAddress").value = ` ${hostIp} `;
    node("syncKey").value = ` ${key} `;
    node("syncHostOptions").open = true;
    node("syncName").value = " Office PC ";
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), {
      op: "join", ip: hostIp, connection_key: key, device_name: "Office PC",
    });
    status = { role: "client", connection: "connected", online: true, group_id: "new-group" };
    await refreshSync();
    assert.equal(node("syncInvite").value, "");
    assert.equal(node("syncKey").value, "");
    node("syncManualJoin").open = false;
    node("syncHostOptions").open = false;
    node("syncName").value = "";
  });

  await t.test("the host can issue a one-time key until the group is full", async () => {
    const host_ip = "192.168.50.92";
    status = { role: "host", host_ip, port: 18300, needs_repair: true };
    await refreshSync();
    assert.equal(node("syncHostKeyRow").hidden, false);
    assert.equal(node("syncCopyKey").hidden, true);
    assert.match(node("syncRepairHelp").textContent, /Generate a new connection key/);
    await node("syncNewKey").onclick();
    assert.deepEqual(controls.at(-1), { op: "pair_code" });

    const connection_key = key;
    const now = Math.floor(Date.now() / 1000);
    status = { role: "host", host_ip, port: 18300, connection_key, connection_key_expires_utc: now + 300 };
    await refreshSync();
    assert.equal(node("syncHostKey").textContent, connection_key);
    assert.match(node("syncExpiry").textContent, /^Valid until /);
    await node("syncCopyAddress").onclick();
    await node("syncCopyKey").onclick();
    await node("syncCopyInvite").onclick();
    assert.deepEqual(clipboard.slice(-3), [host_ip, connection_key, `Expanse ${host_ip} ${key}`]);

    status = { ...status, connection_key_expires_utc: now - 1 };
    await refreshSync();
    assert.equal(node("syncHostKey").textContent, "");
    assert.equal(node("syncCopyKey").hidden, true);

    status = { ...status, connection_key_expires_utc: now + 300, total_devices: 20, max_devices: 21 };
    await refreshSync();
    assert.equal(node("syncHostKeyRow").hidden, false);
    assert.equal(node("syncHostKey").textContent, connection_key);

    status = { ...status, total_devices: 21 };
    await refreshSync();
    assert.equal(node("syncHostKeyRow").hidden, true);
    assert.equal(node("syncGroupFull").hidden, false);
    assert.equal(node("syncHostKey").textContent, "");
  });

  await t.test("the roster shows group counts and revokes only the selected device", async () => {
    const members = [
      { device_id: "host", name: "Office Mac", online: true },
      { device_id: "win", name: "Work PC", online: true },
      { device_id: "mac", name: "Travel Mac", online: false, last_sync: 1735689600 },
    ];
    status = { role: "host", connection: "connected", host_id: "host", device_id: "host",
      devices: 2, total_devices: 3, max_devices: 21, members };
    await refreshSync();
    assert.match(node("syncConnection").textContent, /Connected · 2\/3 devices/);
    assert.equal(node("syncMembersSection").hidden, false);
    const [windows, mac] = node("syncMembers").children;
    assert.equal(windows.children[0].children[0].textContent, "Work PC");
    assert.match(mac.children[0].children[1].textContent, /^Offline · not synced · /);
    mac.children[1].onclick();
    assert.equal(node("syncConfirmText").textContent, "Revoke access for Travel Mac?");
    node("syncConfirm").returnValue = "ok";
    node("syncConfirm").close();
    await new Promise(setImmediate);
    assert.deepEqual(controls.at(-1), { op: "revoke", device_id: "mac" });

    status = { ...status, role: "client", device_id: "win", members };
    await refreshSync();
    const [host, peer] = node("syncMembers").children;
    assert.equal(host.children[0].children[1].textContent, "Host · Connected");
    assert.equal(host.children.length, 1);
    assert.equal(peer.children.length, 1);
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
    node("syncInvite").value = `Expanse ${host_ip} ${key}`;
    await node("syncPairForm").onsubmit(event);
    assert.deepEqual(controls.at(-1), { op: "join", ip: host_ip, connection_key: key });
    assert.equal(controls.some(request => request.op === "leave"), false);

    status = { ...status, connection: "connected", needs_repair: false };
    await refreshSync();
    assert.equal(node("syncSetup").hidden, true);
    assert.equal(node("syncReconnectForm").hidden, false);
    assert.equal(node("syncRepairHelp").hidden, true);
  });
});

test("device sync ends with instructions for creating and joining a group", async () => {
  const html = await readFile(new URL("../index.html", import.meta.url), "utf8");
  const start = html.indexOf('id="syncGuide"');
  assert.ok(start > html.indexOf('id="syncAdvanced"'));
  const guide = html.slice(start, html.indexOf("</section>", start));
  assert.match(guide, /How to use device sync/);
  assert.match(guide, /Create a group/);
  assert.match(guide, /Join a group/);
  assert.equal((guide.match(/<ol\b/g) || []).length, 2);
  assert.match(guide, /copy (?:the )?invitation/i);
  assert.match(guide, /paste (?:the )?(?:(?:full|entire) )?invitation/i);

  const zh = JSON.parse(await readFile(new URL("../i18n/zh.json", import.meta.url), "utf8"));
  assert.equal(zh["How to use device sync"], "设备同步教程");
  assert.equal(zh["Create a group"], "创建共享组");
  assert.equal(zh["Join a group"], "加入共享组");
});
