// Network credentials and device identity belong to the local sync service, outside Settings.
import { invoke, listen } from "./api.js";
import { locale, t, tr } from "./i18n.js";

const $ = (id) => document.getElementById(id);
const CONNECTION = {
  standalone: "Standalone", listening: "Waiting for a client", pairing: "Pairing…",
  pending: "Awaiting host approval", connecting: "Connecting…", connected: "Connected",
  reconnecting: "Reconnecting · not synced", offline: "Offline · not synced",
  disconnected: "Offline · not synced",
};
const ROLE = { standalone: "Standalone", host: "Host", client: "Client" };
const dateLabel = (seconds) => seconds ? new Date(seconds * 1000).toLocaleString(locale()) : "—";
const peerName = (peer) => typeof peer === "string" ? peer : peer?.device_name || peer?.name;
let current;
let mode = "host";
let busy = false;
let numberOfReads = 0;
let onChange = () => {};

function showMessage(message) {
  $("syncMessage").textContent = message;
}
function showError(message) {
  const reason = String(message || "");
  $("syncError").textContent = reason.includes("Host certificate fingerprint does not match.")
    ? t("Host certificate fingerprint does not match.") : tr(reason);
  $("syncError").hidden = !message;
}

export function connectionText(s) {
  if (!s || s.role === "standalone") return "";
  const connection = s.temporary_standalone ? "temporary_standalone" : s.connection;
  if (connection === "temporary_standalone") return t(s.manual_temporary ? "Temporary standalone mode" : "Offline standalone");
  const label = t(CONNECTION[connection] || "Not synced");
  const devices = s.devices ?? (connection === "connected" ? 2 : 1);
  return t("{status} · {n}/2 devices", { status: label, n: devices });
}

function setMode(value) {
  mode = value;
  const host = mode === "host";
  for (const btn of $("syncMode").querySelectorAll("button")) {
    btn.classList.toggle("on", btn.dataset.mode === mode);
    btn.setAttribute("aria-pressed", String(btn.dataset.mode === mode));
  }
  $("syncInterfaceRow").hidden = !host;
  $("syncInterface").required = host;
  $("syncInterface").disabled = !host;
  for (const [row, field] of [["syncAddressRow", "syncAddress"], ["syncCodeRow", "syncCode"], ["syncPinRow", "syncPin"]]) {
    $(row).hidden = host;
    $(field).required = !host;
    $(field).disabled = host;
  }
  $("syncPair").textContent = t(host ? "Create group" : "Request to join");
}

function display(s) {
  const prev = current;
  current = s;
  const host = s.role === "host";
  const client = s.role === "client";
  const standalone = !host && !client;
  const temporary = !!s.temporary_standalone;
  $("syncSetup").hidden = !standalone;
  $("syncGroup").hidden = standalone;
  let connection = standalone ? t("Standalone") : t(ROLE[s.role]) + " · " + connectionText(s);
  if (temporary) {
    const recovery = s.manual_temporary && s.can_return ? "Host timer available"
      : s.online ? "Waiting for the host timer" : "Reconnecting in the background";
    connection += " · " + t(recovery);
  }
  $("syncConnection").textContent = connection;
  $("syncStateRow").querySelector("label").textContent = t(temporary ? "Local timer" : "Shared timer");
  $("syncGroupIdRow").hidden = !s.group_id;
  $("syncGroupId").textContent = s.group_id || "";
  $("syncLocalRow").hidden = standalone;
  $("syncLocal").textContent = s.device_name || "—";
  $("syncMemberRow").hidden = !s.peer_name;
  $("syncPeer").textContent = s.peer_name || "";
  $("syncLastRow").hidden = standalone;
  $("syncLast").textContent = dateLabel(s.last_sync) + (s.cached ? " · " + t("Cached") : "");
  $("syncCoverageRow").hidden = !s.coverage || standalone;
  $("syncCoverage").textContent = t(s.coverage === "complete" ? "Complete" : "Incomplete");
  if (s.error || prev?.error) showError(s.error);
  const ips = s.interfaces || [];
  for (const id of ["syncInterface", "syncRetryInterface"]) {
    const select = $(id);
    if (ips.join("|") !== Array.from(select.options, o => o.value).join("|")) {
      const selected = select.value || s.host_ip;
      select.replaceChildren(...ips.map(ip => new Option(ip, ip)));
      if (ips.includes(selected)) select.value = selected;
    }
  }
  if (!$("syncName").value && s.device_name) $("syncName").value = s.device_name;
  if (!$("syncPort").value) $("syncPort").value = s.port || 17685;
  if (standalone && prev?.role !== s.role) setMode(mode);
  const ip = s.host_ip?.includes(":") ? "[" + s.host_ip + "]" : s.host_ip;
  const endpoint = ip && s.port ? ip + ":" + s.port : "";
  $("syncEndpoint").textContent = endpoint || "—";
  $("syncCopyAddress").disabled = !endpoint;
  $("syncFingerprint").textContent = s.fingerprint || "—";
  $("syncCopyPin").disabled = !s.fingerprint;
  $("syncHostCodeRow").hidden = !host || !!s.peer_name;
  $("syncHostCode").textContent = s.pairing_code || "—";
  $("syncExpiry").textContent = s.expires_at && s.pairing_code ? t("Valid until {time}", { time: dateLabel(s.expires_at) }) : "";
  $("syncPendingRow").hidden = !host || !s.pending_peer;
  $("pendingPair").hidden = !host || !s.pending_peer;
  $("syncPendingPeer").textContent = peerName(s.pending_peer) || "";
  $("syncParticipating").checked = !!s.participating;
  $("syncReconnectForm").hidden = standalone;
  $("syncNetworkHeading").textContent = t(host ? "Host network interface" : "Reconnect to host");
  $("syncRetry").textContent = t(host ? "Apply address and port" : "Retry connection");
  $("syncRetryAddressRow").hidden = host;
  $("syncRetryIp").disabled = host;
  $("syncRetryInterfaceRow").hidden = !host;
  $("syncRetryInterface").disabled = !host;
  $("syncRetryInterface").required = host;
  if (!prev || prev.host_ip !== s.host_ip || !$("syncRetryIp").value) $("syncRetryIp").value = s.host_ip || "";
  if (!prev || prev.port !== s.port || !$("syncRetryPort").value) $("syncRetryPort").value = s.port || 17685;
  $("syncTemporary").hidden = !client || !["offline", "disconnected"].includes(s.connection) || temporary;
  $("syncRevoke").hidden = !host || !s.peer_name;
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

async function control(request) {
  if (busy) return;
  busy = true;
  const panel = $("page-sync");
  panel.setAttribute("aria-busy", "true");
  for (const el of panel.querySelectorAll("button:not(:disabled),input:not(:disabled),select:not(:disabled)")) {
    el.dataset.syncBusy = "";
    el.disabled = true;
  }
  showError("");
  showMessage(t("Processing…"));
  try {
    const result = await invoke("sync_control", { request });
    ++numberOfReads;
    showMessage("");
    if (result?.role) display(result);
    if (request.op === "join" || request.op === "leave") $("syncCode").value = "";
  } catch (e) {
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

async function copy(text) {
  try {
    await navigator.clipboard.writeText(text);
    showMessage(t("Copied"));
  } catch {
    showError(t("Clipboard unavailable. Select and copy the text below."));
    showMessage(text);
  }
}

export function bindDeviceSync() {
  for (const btn of $("syncMode").querySelectorAll("button")) btn.onclick = () => setMode(btn.dataset.mode);
  $("syncPairForm").onsubmit = (e) => {
    e.preventDefault();
    const device_name = $("syncName").value.trim(), port = $("syncPort").valueAsNumber;
    if (mode === "host") return control({ op: "host", device_name, ip: $("syncInterface").value, port });
    return control({ op: "join", device_name, ip: $("syncAddress").value.trim(), port, code: $("syncCode").value.trim(), fingerprint: $("syncPin").value.trim() });
  };
  $("syncReconnectForm").onsubmit = (e) => {
    e.preventDefault();
    if (!current || current.role === "standalone") return;
    const host = current.role === "host";
    const ip = host ? $("syncRetryInterface").value : $("syncRetryIp").value.trim();
    const port = $("syncRetryPort").valueAsNumber;
    const request = { op: "reconnect", ip, port };
    if (host) return confirmAction("Apply address and port", t("Restart the group listener on this address and port?"), request);
    if (current.manual_temporary && current.can_return && ip === current.host_ip && port === current.port) {
      return confirmAction("Retry connection", t("Stop the temporary timer and resume the host's timer? Offline history stays separate."), { op: "return" });
    }
    return control(request);
  };
  $("syncNewCode").onclick = () => control({ op: "pair_code" });
  for (const [id, op] of [["syncApprove", "approve"], ["syncReject", "reject"]]) {
    $(id).onclick = () => control({ op, device_id: current.pending_peer?.device_id });
  }
  $("syncRevoke").onclick = () => confirmAction("Revoke device", t("Revoke access for {name}?", { name: current.peer_name }), { op: "revoke" });
  $("syncTemporary").onclick = () => confirmAction("Use temporary standalone mode", t("Start a separate local timer until you choose to return to the group?"), { op: "temporary" });
  $("syncLeave").onclick = () => confirmAction("Leave group", t("Leave this sync group and return to single-device use?"), { op: "leave" }, true);
  $("syncParticipating").onchange = (e) => control({ op: "participate", participating: e.target.checked });
  $("syncCopyAddress").onclick = () => copy($("syncEndpoint").textContent);
  $("syncCopyPin").onclick = () => copy(current.fingerprint);
  $("syncDiagnostics").onclick = async () => {
    // Only these fields can leave the settings page. Pairing secrets, addresses, names and raw errors are excluded.
    const version = await invoke("app_version");
    const s = current;
    const diagnostic = { version, protocol_version: s.protocol_version, role: s.role, connection: s.connection, sequence: s.sequence, cached: !!s.cached };
    if (s.error) {
      const reason = String(s.error).toLowerCase();
      const categories = ["fingerprint", "pairing code", "revoked", "declined", "version", "timeout", "keychain", "offline", "permission", "address"];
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
