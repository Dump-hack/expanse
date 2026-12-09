// Loaded by the macOS settings WebView before its shared settings module.
(() => {
  const strings = {
    en: {
      title: "Stay active while watching supported videos",
      disabled: "Uses Accessibility to detect visible video playback. This setting applies only to this Mac.",
      accessibility_required: "Allow Accessibility access for Expanse to detect video playback.",
      waiting: "Waiting for visible playback in a supported player.",
      session_unconfirmed: "Expanse can't confirm this Mac is unlocked. It checks again after you unlock.",
      watching: "Video playback is keeping this Mac active.",
      lan_restricted: "Video playback detection is available for standalone timing.",
      unavailable: "Video playback detection is unavailable.",
      open: "Open Accessibility Settings",
    },
    zh: {
      title: "观看受支持的视频时保持活跃",
      disabled: "使用辅助功能识别可见视频的播放状态。此设置仅适用于这台 Mac。",
      accessibility_required: "请允许 Expanse 使用辅助功能以检测视频播放。",
      waiting: "正在等待受支持的播放器播放可见视频。",
      session_unconfirmed: "无法确认这台 Mac 已解锁。解锁后将重新检查。",
      watching: "视频播放正让这台 Mac 保持活跃。",
      lan_restricted: "视频播放检测适用于单机计时。",
      unavailable: "目前无法检测视频播放。",
      open: "打开辅助功能设置",
    },
    ja: {
      title: "対応する動画の視聴中はアクティブ状態を維持",
      disabled: "アクセシビリティを使って画面に表示されている動画の再生を検出します。この Mac にのみ適用されます。",
      accessibility_required: "動画の再生を検出するには、Expanse にアクセシビリティへのアクセスを許可してください。",
      waiting: "対応するプレイヤーで画面に表示される動画の再生を待っています。",
      session_unconfirmed: "この Mac のロック解除を確認できません。ロック解除後に再確認します。",
      watching: "動画の再生中は、この Mac のアクティブ状態が維持されます。",
      lan_restricted: "動画の再生検出は単独でのタイマー使用時に利用できます。",
      unavailable: "動画の再生を検出できません。",
      open: "アクセシビリティ設定を開く",
    },
    pt: {
      title: "Manter ativo ao ver vídeos em leitores compatíveis",
      disabled: "Usa a Acessibilidade para detetar a reprodução de vídeos visíveis. Esta opção aplica-se apenas a este Mac.",
      accessibility_required: "Permita o acesso à Acessibilidade para que o Expanse detete a reprodução de vídeos.",
      waiting: "À espera de um vídeo visível num leitor compatível.",
      session_unconfirmed: "Não é possível confirmar que este Mac está desbloqueado. A verificação será repetida após o desbloqueio.",
      watching: "A reprodução do vídeo mantém este Mac ativo.",
      lan_restricted: "A deteção de vídeo está disponível com o temporizador autónomo.",
      unavailable: "A deteção de vídeo está indisponível.",
      open: "Abrir as definições de Acessibilidade",
    },
    es: {
      title: "Mantener la actividad al ver vídeos en reproductores compatibles",
      disabled: "Usa Accesibilidad para detectar la reproducción de vídeos visibles. Solo se aplica a este Mac.",
      accessibility_required: "Permite que Expanse acceda a Accesibilidad para detectar la reproducción de vídeos.",
      waiting: "Esperando a que un reproductor compatible reproduzca un vídeo visible.",
      session_unconfirmed: "Expanse no puede confirmar que este Mac esté desbloqueado. Volverá a comprobarlo al desbloquearlo.",
      watching: "La reproducción del vídeo mantiene activo este Mac.",
      lan_restricted: "La detección de vídeo está disponible en el modo de temporizador independiente.",
      unavailable: "No se puede detectar la reproducción de vídeos.",
      open: "Abrir los ajustes de Accesibilidad",
    },
    fr: {
      title: "Rester actif pendant la lecture de vidéos prises en charge",
      disabled: "Utilise l’accessibilité pour détecter la lecture d’une vidéo visible. Ce réglage s’applique à ce Mac uniquement.",
      accessibility_required: "Autorisez Expanse à accéder à l’accessibilité pour détecter la lecture vidéo.",
      waiting: "En attente d’une vidéo visible dans un lecteur compatible.",
      session_unconfirmed: "Expanse ne peut pas confirmer que ce Mac est déverrouillé. La vérification reprendra après le déverrouillage.",
      watching: "La lecture de la vidéo maintient ce Mac actif.",
      lan_restricted: "La détection vidéo est disponible en mode de minuteur autonome.",
      unavailable: "La détection de la lecture vidéo est indisponible.",
      open: "Ouvrir les réglages d’accessibilité",
    },
    de: {
      title: "Beim Ansehen unterstützter Videos aktiv bleiben",
      disabled: "Erkennt die Wiedergabe sichtbarer Videos über Bedienungshilfen. Diese Einstellung gilt nur für diesen Mac.",
      accessibility_required: "Erlaube Expanse den Zugriff auf Bedienungshilfen, um die Videowiedergabe zu erkennen.",
      waiting: "Wartet auf ein sichtbares Video in einem unterstützten Player.",
      session_unconfirmed: "Expanse kann nicht bestätigen, dass dieser Mac entsperrt ist. Nach dem Entsperren wird erneut geprüft.",
      watching: "Die Videowiedergabe hält diesen Mac aktiv.",
      lan_restricted: "Die Videoerkennung ist im Einzelmodus des Timers verfügbar.",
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
      <label for="videoPlaybackPresence"><span></span><small id="videoPlaybackPresenceNote" aria-live="polite"></small></label>
      <div class="inline">
        <button type="button" class="btn" hidden></button>
        <input id="videoPlaybackPresence" type="checkbox" class="switch" data-bind="video_playback_presence" aria-describedby="videoPlaybackPresenceNote" />
      </div>`;
    row.querySelector("label span").textContent = words.title;
    const toggle = row.querySelector("input");
    const openButton = row.querySelector("button");
    openButton.textContent = words.open;
    const next = { page, words, toggle, openButton, note: row.querySelector("small"), invoke, loading: false };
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
