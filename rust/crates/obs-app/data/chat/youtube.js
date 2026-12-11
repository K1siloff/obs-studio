// Lecture du chat d'un direct YouTube depuis sa fenêtre de chat publique,
// ouverte dans le navigateur intégré : ce script transmet au programme les
// messages que la page reçoit. Rien n'est envoyé dans le chat.
(() => {
  if (window !== window.top) return;
  const post = (s) => { try { window.ipc.postMessage(s); } catch (e) {} };
  const host = location.hostname;
  if (host === "consent.youtube.com") { post("E|accord"); return; }
  const chat = location.pathname.startsWith("/live_chat");
  // Suite d'objets JSON (`[{…}, {…}`) envoyés un à un, découpée à mesure.
  const stream = async (body) => {
    const reader = body.getReader();
    const decoder = new TextDecoder();
    let buffer = "", depth = 0, start = 0, quoted = false, escaped = false;
    for (let i = 0; ; ) {
      const { done, value } = await reader.read();
      if (done) return;
      buffer += decoder.decode(value, { stream: true });
      for (; i < buffer.length; i++) {
        const c = buffer[i];
        if (quoted) {
          if (escaped) escaped = false;
          else if (c === "\\") escaped = true;
          else if (c === '"') quoted = false;
        } else if (c === '"') quoted = true;
        else if (c === "{") {
          if (depth++ === 0) start = i;
        } else if (c === "}" && --depth === 0) {
          post("Y|" + buffer.slice(start, i + 1));
          buffer = buffer.slice(i + 1);
          i = -1;
        }
      }
    }
  };
  if (chat) {
    const fetchNative = window.fetch;
    window.fetch = async function (u) {
      const r = await fetchNative.apply(this, arguments);
      try {
        const url = String((u && u.url) || u);
        if (/live_chat\/get_live_chat/.test(url)) r.clone().text().then((t) => post("Y|" + t));
        // Une partie des visiteurs reçoit le chat par une réponse continue.
        else if (/live_chat\/get_live_interactivity/.test(url)) stream(r.clone().body).catch(() => {});
      } catch (e) {}
      return r;
    };
  }
  // Pas de vidéo ni de son : la page ne sert qu'à trouver le chat.
  HTMLMediaElement.prototype.play = function () {
    return Promise.reject(new DOMException("", "NotAllowedError"));
  };
  const ready = (f) => {
    if (document.readyState !== "loading") f();
    else document.addEventListener("DOMContentLoaded", f);
  };
  ready(() => {
    if (!chat) {
      // Page du direct de la chaîne : son identifiant mène à la fenêtre de chat.
      const link = document.querySelector('link[rel="canonical"]');
      const id = link && new URL(link.href, location.href).searchParams.get("v");
      const player = window.ytInitialPlayerResponse;
      const now = player && player.videoDetails && player.videoDetails.isLive;
      if (id && now) location.replace("https://www.youtube.com/live_chat?is_popout=1&v=" + id);
      else post("E|hors");
      return;
    }
    const data = window.ytInitialData;
    const c = data && ((data.contents && data.contents.liveChatRenderer)
      || (data.continuationContents && data.continuationContents.liveChatContinuation));
    if (!c) { post("E|hors"); return; }
    // « Tous les messages » plutôt que « Top des messages ».
    try {
      const menu = c.header.liveChatHeaderRenderer.viewSelector.sortFilterSubMenuRenderer.subMenuItems;
      if (menu[1] && !menu[1].selected && !/[?&]continuation=/.test(location.search)) {
        const k = menu[1].continuation.reloadContinuationData.continuation;
        const id = new URLSearchParams(location.search).get("v") || "";
        location.replace("/live_chat?is_popout=1&v=" + id + "&continuation=" + encodeURIComponent(k));
        return;
      }
    } catch (e) {}
    post("E|direct");
    post("Y|" + JSON.stringify({ actions: c.actions || [] }));
    // Spectateurs, comme la page du direct : toutes les 30 secondes.
    const id = new URLSearchParams(location.search).get("v");
    const viewers = async () => {
      try {
        const context = window.ytcfg.get("INNERTUBE_CONTEXT");
        const r = await fetch("/youtubei/v1/updated_metadata?prettyPrint=false", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ context, videoId: id }),
        });
        post("M|" + (await r.text()));
      } catch (e) {}
    };
    if (id) { viewers(); setInterval(viewers, 30000); }
  });
})();
