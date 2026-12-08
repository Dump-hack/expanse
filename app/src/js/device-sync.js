// Network credentials and device identity belong to the local sync service, outside Settings.
import { invoke, listen } from "./api.js";
import { locale, t, tr } from "./i18n.js";

const $ = (id) => document.getElementById(id);
const CONNECTION = {
  standalone: "Standalone", listening: "Waiting for a client", pairing: "Pairing…",
  connecting: "Connecting…", connected: "Connected",
  reconnecting: "Reconnecting · not synced", offline: "Offline · not synced",
  disconnected: "Offline · not synced",
};
const ROLE = { standalone: "Standalone", host: "Host", client: "Client" };
const dateLabel = (seconds) => seconds ? new Date(seconds * 1000).toLocaleString(locale()) : "—";
const INVITATION_KEY = /^YL1-[A-Za-z0-9_-]+$/;
let current;
let mode = "host";
let busy = false;
let joining = false;
let invalidField;
let numberOfReads = 0;
let onChange = () => {};
let renderedMembers;

function showMessage(message) {
  $("syncMessage").textContent = message;
}
function showError(message) {
  const reason = String(message || "");
  $("syncError").textContent = reason.includes("Host certificate fingerprint does not match.")
    ? t("The host identity does not match.") : tr(reason);
  $("syncError").hidden = !message;
}

function clearInvalidField() {
  if (!invalidField) return;
  $(invalidField).removeAttribute("aria-invalid");
  invalidField = undefined;
  showError("");
}

function showInputError(id, message) {
  if (invalidField !== id) clearInvalidField();
  invalidField = id;
  const field = $(id);
  field.setAttribute("aria-invalid", "true");
  showError(t(message));
  field.focus();
}

function invitationAddress(ip) {
  if (ip?.includes(":") && /^[0-9a-f:.]+$/i.test(ip)) {
    try { return !!new URL(`http://[${ip}]/`).hostname; } catch { return false; }
  }
  return /^\d{1,3}(?:\.\d{1,3}){3}$/.test(ip) && ip.split(".").every(part => Number(part) <= 255);
}

export function parseInvitation(value) {
  const [app, ip, key, ...extra] = value.trim().split(/\s+/);
  if (app !== "Expanse" || extra.length || !invitationAddress(ip) || !INVITATION_KEY.test(key || "")) return null;
  return { ip, connection_key: key };
}

export function formatInvitation(ip, key) {
  return invitationAddress(ip) && INVITATION_KEY.test(key || "") ? `Expanse ${ip} ${key}` : "";
}

export function connectionText(s) {
  if (!s || s.role === "standalone") return "";
  const connection = s.temporary_standalone ? "temporary_standalone" : s.connection;
  if (connection === "temporary_standalone") return t(s.manual_temporary ? "Temporary standalone mode" : "Offline standalone");
  const label = t(CONNECTION[connection] || "Not synced");
  const devices = s.devices ?? (connection === "connected" ? 2 : 1);
  const total = s.total_devices || Math.max(2, devices);
  return t("{status} · {n}/{total} devices", { status: label, n: devices, total });
}

function setMode(value, focus = false) {
  if (mode !== value) clearInvalidField();
  mode = value;
  const host = mode === "host";
  const manual = !host && $("syncManualJoin").open;
  $("syncMode").hidden = !host;
  $("syncJoinFields").hidden = host;
  $("syncJoinActions").hidden = host;
  $("syncInviteRow").hidden = !!manual;
  $("syncInvite").disabled = host || !!manual;
  for (const [field, visible] of [
    ["syncName", true], ["syncInterface", host], ["syncPort", host], ["syncAddress", !host], ["syncKey", !host],
  ]) {
    $(`${field}Row`).hidden = !visible;
    $(field).disabled = !visible || (["syncAddress", "syncKey"].includes(field) && !manual);
  }
  if (focus) $(host ? "syncCreate" : manual ? "syncAddress" : "syncInvite").focus();
}

function groupIsFull(s) {
  return s.role === "host" && !s.needs_repair && s.total_devices >= s.max_devices;
}

function activeConnectionKey(s) {
  return s.role === "host" && !groupIsFull(s) && s.connection_key_expires_utc * 1000 > Date.now()
    ? s.connection_key || "" : "";
}

function clearJoinDraft() {
  $("syncInvite").value = "";
  $("syncKey").value = "";
  clearInvalidField();
}

function displayInterfaces(s) {
  const ips = s.interfaces || [];
  const preferred = s.recommended_ip || ips[0];
  for (const id of ["syncInterface", "syncRetryInterface"]) {
    const select = $(id);
    const automatic = id === "syncInterface";
    const entries = ips.map(ip => [ip, ip]);
    if (automatic) entries.unshift(["", preferred
      ? t("Automatic ({address})", { address: preferred }) : t("Automatic")]);
    if (entries.map(([value, label]) => value + label).join("|") !==
        Array.from(select.options, option => option.value + option.textContent).join("|")) {
      const selected = select.value || (!automatic && (s.host_ip || preferred));
      select.replaceChildren(...entries.map(([value, label]) => {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = label;
        return option;
      }));
      if (ips.includes(selected)) select.value = selected;
    }
  }
}

function displayMembers(s) {
  const host = s.role === "host";
  const members = (s.members || []).filter(member => member.device_id !== s.device_id);
  $("syncMembersSection").hidden = members.length === 0;
  const signature = JSON.stringify([host, s.host_id, locale(), members.map(({ device_id, name, online, last_sync }) =>
    [device_id, name, online, online ? null : last_sync])]);
  if (signature === renderedMembers) return;
  renderedMembers = signature;
  $("syncMembers").replaceChildren(...members.map(member => {
    const row = document.createElement("div");
    row.className = "row";
    row.setAttribute("role", "listitem");
    const label = document.createElement("div");
    label.className = "sync-member-label";
    const name = document.createElement("span");
    name.setAttribute("data-no-i18n", "");
    name.textContent = member.name;
    const detail = document.createElement("small");
    const connection = member.online ? t("Connected") : t("Offline · not synced");
    detail.textContent = [
      member.device_id === s.host_id ? t("Host") : "",
      connection,
      member.online ? "" : member.last_sync && dateLabel(member.last_sync),
    ].filter(Boolean).join(" · ");
    label.append(name, detail);
    row.append(label);
    if (host) {
      const button = document.createElement("button");
      button.className = "btn danger";
      button.type = "button";
      button.textContent = t("Revoke device");
      button.setAttribute("aria-label", t("Revoke access for {name}?", { name: member.name }));
      button.disabled = busy;
      if (busy) button.dataset.syncBusy = "";
      button.onclick = () => confirmAction("Revoke device", t("Revoke access for {name}?", { name: member.name }),
        { op: "revoke", device_id: member.device_id });
      row.append(button);
    }
    return row;
  }));
}

function display(s) {
  const prev = current;
  current = s;
  const host = s.role === "host";
  const client = s.role === "client";
  const standalone = !host && !client;
  const repairClient = client && s.needs_repair;
  const temporary = !!s.temporary_standalone;
  if (joining && client && s.group_id && s.connection === "connected" && !repairClient) {
    joining = false;
    clearJoinDraft();
    showMessage(t("Joined the shared group."));
  } else if (joining && standalone && (prev?.role === "client" || s.error)) {
    joining = false;
    showMessage("");
  }
  $("syncSummary").hidden = standalone;
  $("syncSetup").hidden = !standalone && !repairClient;
  $("syncSetupHint").hidden = !!repairClient;
  $("syncGroup").hidden = standalone;
  $("syncJoinProgress").hidden = !client || !joining;
  $("syncBack").hidden = !!repairClient;
  $("syncRepairHelp").hidden = !s.needs_repair;
  $("syncRepairHelp").textContent = s.needs_repair ? t(host
    ? "Generate a new connection key and use it to pair the other device once after upgrading."
    : "Use a new connection key from the host to pair this device once after upgrading.") : "";
  let connection = standalone ? t("Standalone") : t(ROLE[s.role]) + " · " + connectionText(s);
  if (temporary) {
    const recovery = host ? (s.online ? "Restoring shared timer" : "Waiting for a client")
      : s.manual_temporary && s.can_return ? "Host timer available"
        : s.online ? "Waiting for the host timer" : "Reconnecting in the background";
    connection += " · " + t(recovery);
  }
  $("syncConnection").textContent = connection;
  $("syncStateRow").querySelector("label").textContent = t(temporary ? "Local timer" : "Shared timer");
  $("syncGroupIdRow").hidden = !s.group_id;
  $("syncGroupId").textContent = s.group_id || "";
  $("syncLocalRow").hidden = standalone;
  $("syncLocal").textContent = s.device_name || "—";
  displayMembers(s);
  $("syncLastRow").hidden = standalone;
  $("syncLast").textContent = dateLabel(s.last_sync) + (s.cached ? " · " + t("Cached") : "");
  $("syncCoverageRow").hidden = !s.coverage || standalone;
  $("syncCoverage").textContent = t(s.coverage === "complete" ? "Complete" : "Incomplete");
  if (s.error || prev?.error) showError(s.error);
  displayInterfaces(s);
  if (!$("syncName").value && s.device_name) $("syncName").value = s.device_name;
  if (!$("syncPort").value) $("syncPort").value = s.port || s.default_port || 17685;
  if (repairClient) {
    if (!$("syncAddress").value && s.host_ip) $("syncAddress").value = s.host_ip;
    setMode("join");
  } else if (standalone && prev?.role !== s.role) {
    setMode(mode);
  }
  $("syncEndpoint").textContent = s.host_ip || "—";
  $("syncCopyAddress").disabled = !s.host_ip;
  const full = groupIsFull(s);
  $("syncHostKeyRow").hidden = !host || full;
  $("syncGroupFull").hidden = !full;
  const key = activeConnectionKey(s);
  const invitation = formatInvitation(s.host_ip, key);
  const canCopy = !!invitation;
  $("syncCopyInvite").hidden = !canCopy;
  $("syncNewKey").className = canCopy ? "btn" : "btn primary";
  $("syncManualKeyRow").hidden = !key;
  $("syncHostKey").textContent = key;
  $("syncHostKey").hidden = !key;
  $("syncCopyKey").hidden = !key;
  const shareText = $("syncShareText");
  if (shareText.value !== invitation) {
    shareText.value = "";
    shareText.hidden = true;
    $("syncShareLabel").hidden = true;
  }
  $("syncExpiry").textContent = key ? t("Valid until {time}", { time: dateLabel(s.connection_key_expires_utc) }) : "";
  $("syncInviteStatus").textContent = key
    ? t("Share this invitation with one device. {expiry}", { expiry: $("syncExpiry").textContent })
    : t("Create a separate invitation for each new device.");
  $("syncNewKey").textContent = t(key ? "Create a new invitation" : "Create invitation");
  $("syncParticipating").checked = !!s.participating;
  $("syncReconnectForm").hidden = standalone || !!repairClient;
  $("syncNetworkHeading").textContent = t(host ? "Host network interface" : "Reconnect to host");
  $("syncRetryAdvanced").textContent = t(host ? "Apply address and port" : "Retry connection");
  $("syncRetryAddressRow").hidden = host;
  $("syncRetryIp").disabled = host;
  $("syncRetryInterfaceRow").hidden = !host;
  $("syncRetryInterface").disabled = !host;
  $("syncRetryInterface").required = host;
  if (!prev || prev.host_ip !== s.host_ip || !$("syncRetryIp").value) $("syncRetryIp").value = s.host_ip || "";
  if (!prev || prev.port !== s.port || !$("syncRetryPort").value) $("syncRetryPort").value = s.port || s.default_port || 17685;
  $("syncTemporary").hidden = !client || !["offline", "disconnected"].includes(s.connection) || temporary;
  $("syncRecovery").hidden = !client || repairClient || !s.group_id || s.connection === "connected";
  $("syncLeave").textContent = t(host ? "Disband group" : "Leave group");
  onChange(s, prev);
}

export async function refreshSync() {
  const read = ++numberOfReads;
  try {
    const s = await invoke("sync_status");
    if (s && read === numberOfReads) display(s);
  } catch (e) {
    if (read === numberOfReads) showError(e);
  }
}

async function control(request, { keepInvitation = false } = {}) {
  if (busy) return;
  busy = true;
  if (request.op === "join") joining = true;
  let focusTarget;
  const panel = $("page-sync");
  panel.setAttribute("aria-busy", "true");
  for (const el of panel.querySelectorAll("button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled)")) {
    el.dataset.syncBusy = "";
    el.disabled = true;
  }
  clearInvalidField();
  showError("");
  showMessage(t("Processing…"));
  try {
    const result = await invoke("sync_control", { request });
    ++numberOfReads;
    showMessage(request.op === "join" ? t("Connecting…") : "");
    if (request.op === "leave") {
      joining = false;
      if (!keepInvitation) clearJoinDraft();
    }
    if (result?.role) display(result);
    if (request.op === "host" && result?.role === "host") {
      focusTarget = formatInvitation(result.host_ip, activeConnectionKey(result)) ? "syncCopyInvite" : "syncNewKey";
    }
  } catch (e) {
    if (request.op === "join") joining = false;
    showMessage("");
    showError(e);
  } finally {
    busy = false;
    panel.removeAttribute("aria-busy");
    for (const el of panel.querySelectorAll("[data-sync-busy]")) {
      delete el.dataset.syncBusy;
      el.disabled = false;
    }
    setMode(mode);
    await refreshSync();
    if (focusTarget) $(focusTarget).focus();
  }
}

function confirmAction(title, message, op, withSettings = false) {
  const dialog = $("syncConfirm");
  $("syncConfirmText").textContent = message;
  $("syncConfirmAction").textContent = t(title);
  $("syncRestoreChoice").hidden = !withSettings;
  $("syncRestore").value = "previous";
  dialog.returnValue = "cancel";
  dialog.addEventListener("close", () => {
    if (dialog.returnValue === "ok") {
      if (withSettings) op.restore_previous = $("syncRestore").value === "previous";
      control(op);
    }
  }, { once: true });
  dialog.showModal();
}

async function copy(text, showOnFailure = true) {
  try {
    await navigator.clipboard.writeText(text);
    showMessage(t("Copied"));
    return true;
  } catch {
    showError(t("Clipboard unavailable. Select and copy the text below."));
    showMessage(showOnFailure ? text : "");
    return false;
  }
}

function submitPair() {
  const advanced = $("syncHostOptions").open;
  const device_name = advanced ? $("syncName").value.trim() : "";
  const name = device_name ? { device_name } : {};
  if (mode === "host") {
    const request = { op: "host", ...name };
    if (advanced) {
      const ip = $("syncInterface").value;
      const port = $("syncPort").valueAsNumber;
      if (ip) request.ip = ip;
      if ($("syncPort").value) {
        if (!Number.isInteger(port) || port < 1 || port > 65535) {
          return showInputError("syncPort", "Choose a port from 1 to 65535.");
        }
        request.port = port;
      }
    }
    return control(request);
  }
  let invite;
  if ($("syncManualJoin").open) {
    const ip = $("syncAddress").value.trim();
    const connection_key = $("syncKey").value.trim();
    if (!invitationAddress(ip)) return showInputError("syncAddress", "Enter a private LAN IP address.");
    if (!connection_key) return showInputError("syncKey", "Enter a valid connection key.");
    invite = { ip, connection_key };
  } else {
    invite = parseInvitation($("syncInvite").value);
    if (!invite) return showInputError("syncInvite", "Paste the entire invitation copied from the host.");
  }
  return control({ op: "join", ...invite, ...name });
}

function reconnect(ip, port) {
  if (!current || current.role === "standalone") return;
  const request = { op: "reconnect", ip, port };
  if (current.role === "host") return confirmAction("Apply address and port", t("Restart the group listener on this address and port?"), request);
  if (current.manual_temporary && current.can_return && ip === current.host_ip && port === current.port) {
    return confirmAction("Retry connection", t("Stop the temporary timer and resume the host's timer? Offline history stays separate."), { op: "return" });
  }
  return control(request);
}

export function bindDeviceSync() {
  renderedMembers = undefined;
  for (const btn of $("syncMode").querySelectorAll("button")) btn.onclick = () => setMode(btn.dataset.mode, btn.dataset.mode === "join");
  $("syncBack").onclick = () => setMode("host", true);
  $("syncManualJoin").ontoggle = () => {
    clearInvalidField();
    setMode(mode);
  };
  for (const id of ["syncInvite", "syncAddress", "syncKey", "syncPort"]) {
    $(id).oninput = () => {
      if (invalidField === id) clearInvalidField();
    };
  }
  $("syncPairForm").onsubmit = (e) => {
    e.preventDefault();
    return submitPair();
  };
  $("syncReconnectForm").onsubmit = (e) => {
    e.preventDefault();
    const ip = current?.role === "host" ? $("syncRetryInterface").value : $("syncRetryIp").value.trim();
    return reconnect(ip, $("syncRetryPort").valueAsNumber);
  };
  $("syncRetry").onclick = () => reconnect(current?.host_ip, current?.port);
  $("syncCancelJoin").onclick = () => {
    if (joining && current?.role === "client" && current.connection !== "connected") {
      return control({ op: "leave", restore_previous: true }, { keepInvitation: true });
    }
  };
  $("syncNewKey").onclick = () => control({ op: "pair_code" });
  $("syncTemporary").onclick = () => confirmAction("Use temporary standalone mode", t("Start a separate local timer until you choose to return to the group?"), { op: "temporary" });
  $("syncLeave").onclick = () => {
    const host = current?.role === "host";
    confirmAction(host ? "Disband group" : "Leave group", t(host
      ? "Disband this sync group and revoke access for all devices?"
      : "Leave this sync group and return to single-device use?"), { op: "leave" }, true);
  };
  $("syncParticipating").onchange = (e) => control({ op: "participate", participating: e.target.checked });
  $("syncCopyInvite").onclick = async () => {
    const invitation = formatInvitation(current.host_ip, activeConnectionKey(current));
    if (!invitation) return refreshSync();
    if (await copy(invitation, false)) return;
    const field = $("syncShareText");
    field.value = invitation;
    $("syncShareLabel").hidden = false;
    field.hidden = false;
    field.focus();
    field.select();
  };
  $("syncCopyAddress").onclick = () => copy(current.host_ip);
  $("syncCopyKey").onclick = () => {
    const key = activeConnectionKey(current);
    if (key) return copy(key, false);
    return refreshSync();
  };
  $("syncDiagnostics").onclick = async () => {
    // Only these fields can leave the settings page. Pairing secrets, addresses, names and raw errors are excluded.
    const version = await invoke("app_version");
    const s = current;
    const diagnostic = { version, protocol_version: s.protocol_version, role: s.role, connection: s.connection, sequence: s.sequence, cached: !!s.cached };
    if (s.error) {
      const reason = String(s.error).toLowerCase();
      const categories = ["fingerprint", "identity", "connection key", "credentials", "revoked", "version", "timeout", "offline", "permission", "address"];
      diagnostic.error_code = categories.find(category => reason.includes(category))?.replaceAll(" ", "_") || "connection_failure";
    }
    copy(JSON.stringify(diagnostic, null, 2));
  };
  $("syncRefresh").onclick = refreshSync;
  setMode(mode);
  if (current) display(current);
}

export async function watchDeviceSync(callback) {
  onChange = callback;
  await listen("sync-status", (s) => {
    if (s?.role) { ++numberOfReads; display(s); }
    else refreshSync();
  });
  await refreshSync();
  setInterval(() => {
    if (document.visibilityState === "visible" && $("page-sync").classList.contains("active") && !busy) refreshSync();
  }, 5000);
}
