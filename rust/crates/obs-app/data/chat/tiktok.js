// Lecture d'un direct TikTok depuis sa page publique, ouverte dans le
// navigateur intégré : la page ouvre elle-même sa connexion au chat, ce
// script transmet au programme les messages qu'elle reçoit. Rien n'est
// envoyé à TikTok. La vidéo n'est pas lue (ni image, ni son).
(() => {
  if (window !== window.top) return;
  const post = (s) => { try { window.ipc.postMessage(s); } catch (e) {} };
  const base64 = (buffer) => {
    const a = new Uint8Array(buffer);
    let s = "";
    for (let i = 0; i < a.length; i += 8192) s += String.fromCharCode.apply(null, a.subarray(i, i + 8192));
    return btoa(s);
  };
  let live = false;
  let frames = 0;
  const Native = window.WebSocket;
  window.WebSocket = new Proxy(Native, {
    construct(target, args) {
      const ws = new target(...args);
      if (/\/webcast\/im\//.test(String(args[0]))) {
        ws.addEventListener("message", async (e) => {
          let d = e.data;
          if (d instanceof Blob) d = await d.arrayBuffer();
          if (!(d instanceof ArrayBuffer)) return;
          frames++;
          if (!live) { live = true; post("E|direct"); }
          post("B|" + base64(d));
        });
        ws.addEventListener("close", () => { if (live) { live = false; post("E|coupe"); } });
      }
      return ws;
    },
  });
  // Pas de vidéo : le chat seul.
  HTMLMediaElement.prototype.play = function () {
    return Promise.reject(new DOMException("", "NotAllowedError"));
  };
  const fetchNative = window.fetch;
  window.fetch = function (u) {
    if (/\.flv(\?|$)|\.m3u8(\?|$)/.test(String((u && u.url) || u))) return Promise.reject(new TypeError("vidéo non lue"));
    return fetchNative.apply(this, arguments);
  };
  // Ni chat ni trame après 25 s : pas de direct, ou une vérification à faire.
  setTimeout(() => {
    if (frames) return;
    const captcha = document.querySelector('[class*="captcha" i], [id*="captcha" i]');
    post(captcha ? "E|verification" : "E|hors");
  }, 25000);
})();
