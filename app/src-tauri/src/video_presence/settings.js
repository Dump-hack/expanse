// Loaded by the macOS settings WebView before its shared settings module.
(() => {
  const strings = {
    en: {
      title: "Stay active while watching videos (experimental)",
      support: "Currently supported only in the Bilibili app for macOS.",
      disabled: "Uses Accessibility to detect visible video playback in standalone and LAN sync modes.",
      accessibility_required: "Allow Accessibility access for Expanse to detect video playback.",
      waiting: "Waiting for visible playback in a supported player.",
      session_unconfirmed: "Waiting for this Mac’s session to become active.",
      watching: "Video playback is keeping this Mac active.",
      unavailable: "Video playback detection is unavailable.",
      open: "Open Accessibility Settings",
    },
    zh: {
      title: "观看视频时保持活跃（实验性功能）",
      support: "目前仅支持哔哩哔哩 macOS 客户端。",
      disabled: "使用辅助功能识别可见视频，在单机和协同计时中均可生效。",
      accessibility_required: "请允许 Expanse 使用辅助功能以检测视频播放。",
      waiting: "正在等待受支持的播放器播放可见视频。",
      session_unconfirmed: "正在等待这台 Mac 的会话可用。",
      watching: "视频播放正让这台 Mac 保持活跃。",
      unavailable: "目前无法检测视频播放。",
      open: "打开辅助功能设置",
    },
    ja: {
      title: "動画の視聴中はアクティブ状態を維持（試験的機能）",
      support: "現在は macOS 版の Bilibili アプリのみに対応しています。",
      disabled: "アクセシビリティを使って、単独モードと協調モードで表示中の動画の再生を検出します。",
      accessibility_required: "動画の再生を検出するには、Expanse にアクセシビリティへのアクセスを許可してください。",
      waiting: "対応するプレイヤーで画面に表示される動画の再生を待っています。",
      session_unconfirmed: "この Mac のセッションがアクティブになるのを待っています。",
      watching: "動画の再生中は、この Mac のアクティブ状態が維持されます。",
      unavailable: "動画の再生を検出できません。",
      open: "アクセシビリティ設定を開く",
    },
    pt: {
      title: "Manter ativo ao ver vídeos (experimental)",
      support: "De momento, só é compatível com a aplicação Bilibili para macOS.",
      disabled: "Usa a Acessibilidade para detetar vídeos visíveis no temporizador autónomo e no modo de sincronização local.",
      accessibility_required: "Permita o acesso à Acessibilidade para que o Expanse detete a reprodução de vídeos.",
      waiting: "À espera de um vídeo visível num leitor compatível.",
      session_unconfirmed: "À espera de uma sessão ativa neste Mac.",
      watching: "A reprodução do vídeo mantém este Mac ativo.",
      unavailable: "A deteção de vídeo está indisponível.",
      open: "Abrir as definições de Acessibilidade",
    },
    es: {
      title: "Mantener la actividad al ver vídeos (experimental)",
      support: "Por ahora, solo es compatible con la aplicación de Bilibili para macOS.",
      disabled: "Usa Accesibilidad para detectar vídeos visibles en el modo independiente y en el modo sincronizado.",
      accessibility_required: "Permite que Expanse acceda a Accesibilidad para detectar la reproducción de vídeos.",
      waiting: "Esperando a que un reproductor compatible reproduzca un vídeo visible.",
      session_unconfirmed: "Esperando a que la sesión de este Mac esté activa.",
      watching: "La reproducción del vídeo mantiene activo este Mac.",
      unavailable: "No se puede detectar la reproducción de vídeos.",
      open: "Abrir los ajustes de Accesibilidad",
    },
    fr: {
      title: "Rester actif pendant la lecture de vidéos (fonction expérimentale)",
      support: "Seule l’application Bilibili pour macOS est actuellement prise en charge.",
      disabled: "Utilise l’accessibilité pour détecter les vidéos visibles en mode autonome et en mode synchronisé.",
      accessibility_required: "Autorisez Expanse à accéder à l’accessibilité pour détecter la lecture vidéo.",
      waiting: "En attente d’une vidéo visible dans un lecteur compatible.",
      session_unconfirmed: "En attente d’une session active sur ce Mac.",
      watching: "La lecture de la vidéo maintient ce Mac actif.",
      unavailable: "La détection de la lecture vidéo est indisponible.",
      open: "Ouvrir les réglages d’accessibilité",
    },
    de: {
      title: "Beim Ansehen von Videos aktiv bleiben (experimentell)",
      support: "Derzeit wird nur die Bilibili-App für macOS unterstützt.",
      disabled: "Erkennt sichtbare Videowiedergabe über Bedienungshilfen im Einzelmodus und im LAN-Verbund.",
      accessibility_required: "Erlaube Expanse den Zugriff auf Bedienungshilfen, um die Videowiedergabe zu erkennen.",
      waiting: "Wartet auf ein sichtbares Video in einem unterstützten Player.",
      session_unconfirmed: "Wartet auf eine aktive Sitzung auf diesem Mac.",
      watching: "Die Videowiedergabe hält diesen Mac aktiv.",
      unavailable: "Die Erkennung der Videowiedergabe ist nicht verfügbar.",
      open: "Einstellungen für Bedienungshilfen öffnen",
    },
  };

  let controls;

  function paint(row, status) {
    const message = row.words[status] ?? row.words.unavailable;
    if (row.note.textContent !== message) row.note.textContent = message;
    row.openButton.hidden = status !== "accessibility_required";
  }

  async function refresh() {
    const row = controls;
    if (!row || !row.toggle.checked || row.loading || document.hidden || !row.page.classList.contains("active")) {
      return;
    }
    row.loading = true;
    let status;
    try {
      status = await row.invoke("video_playback_presence_status");
    } catch {
      status = "unavailable";
    } finally {
      row.loading = false;
    }
    if (row === controls && row.toggle.checked) paint(row, status);
  }

  document.addEventListener("expanse-settings-render", ({ detail: { get, invoke, toast } }) => {
    const page = document.getElementById("page-breaks");
    const idleRow = page?.querySelector('[data-bind="idle_reset_mins"]')?.closest(".row");
    if (!idleRow) return;
    const words = strings[document.documentElement.lang.split("-")[0]] ?? strings.en;
    const row = document.createElement("div");
    row.className = "row";
    row.dataset.noI18n = "";
    row.innerHTML = `
      <label for="videoPlaybackPresence">
        <span></span>
        <small id="videoPlaybackPresenceSupport"></small>
        <small id="videoPlaybackPresenceNote" aria-live="polite"></small>
      </label>
      <div class="inline">
        <button type="button" class="btn" hidden></button>
        <input id="videoPlaybackPresence" type="checkbox" class="switch" data-bind="video_playback_presence" aria-describedby="videoPlaybackPresenceSupport videoPlaybackPresenceNote" />
      </div>`;
    row.querySelector("label span").textContent = words.title;
    row.querySelector("#videoPlaybackPresenceSupport").textContent = words.support;
    const toggle = row.querySelector("input");
    const openButton = row.querySelector("button");
    openButton.textContent = words.open;
    const next = { page, words, toggle, openButton, note: row.querySelector("#videoPlaybackPresenceNote"), invoke, loading: false };
    controls = next;
    paint(next, get("video_playback_presence") ? "waiting" : "disabled");
    toggle.addEventListener("change", () => paint(next, toggle.checked ? "waiting" : "disabled"));
    openButton.addEventListener("click", () => {
      invoke("open_video_playback_accessibility_settings").catch(() => toast(words.unavailable));
    });
    idleRow.before(row);
    queueMicrotask(refresh);
  });

  window.addEventListener("focus", refresh);
  window.setInterval(refresh, 2_000);
})();
