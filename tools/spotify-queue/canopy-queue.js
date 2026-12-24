// Tells CanopyWin (on this PC only) which songs come next, for its full-screen music view.
// Installed into Spotify's page by install.ps1. It only reads the queue and changes nothing in Spotify.
(() => {
  if (window.__canopyQueue) return;
  window.__canopyQueue = true;
  const TO = "http://127.0.0.1:47873/queue";
  let api = null, tries = 0, last = "", lastAt = 0;

  const isPlayer = (o) => {
    try {
      return !!o && typeof o === "object" && typeof o.getQueue === "function" && typeof o.getState === "function" && typeof o.getEvents === "function";
    } catch { return false; }
  };
  const KEY = Symbol.for("PlayerAPI");
  // Spotify hands its services to components through React, so the player is found in what they hold on to
  const inFiber = (f) => {
    for (let c = f.dependencies?.firstContext, n = 0; c && n < 40; c = c.next, n++) {
      const v = c.memoizedValue;
      if (isPlayer(v)) return v;
      if (v && typeof v.resolve === "function") {
        try { const p = v.resolve(KEY); if (isPlayer(p)) return p; } catch {}
      }
    }
    for (let h = f.memoizedState, n = 0; h && typeof h === "object" && "next" in h && n < 80; h = h.next, n++) {
      const m = h.memoizedState;
      if (isPlayer(m)) return m;
      const list = Array.isArray(m) ? m : Array.isArray(m?.deps) ? m.deps : null;
      const p = list?.find(isPlayer);
      if (p) return p;
    }
    return null;
  };
  const find = () => {
    for (const el of [document.body, ...document.body.querySelectorAll("div")].slice(0, 400)) {
      const k = Object.keys(el).find((x) => x.startsWith("__reactContainer$"));
      if (!k) continue;
      const todo = [el[k]?.stateNode?.current ?? el[k]];
      for (let n = 0; todo.length && n < 80000; n++) {
        const f = todo.pop();
        try { const p = inFiber(f); if (p) return p; } catch {}
        if (f.sibling) todo.push(f.sibling);
        if (f.child) todo.push(f.child);
      }
    }
    return null;
  };

  const song = (i) => {
    const im = i?.album?.images ?? i?.images ?? [];
    const pic = im.find((x) => x.label === "large") ?? im.find((x) => x.label === "xlarge") ?? im[0];
    return {
      title: i?.name ?? "",
      artist: (i?.artists ?? []).map((a) => a.name).filter(Boolean).join(", "),
      img: (pic?.url ?? "").replace(/^spotify:image:/, "https://i.scdn.co/image/"),
    };
  };
  const post = (o) => {
    const body = JSON.stringify(o);
    // again now and then, in case CanopyWin was started later
    if (body === last && Date.now() - lastAt < 10000) return;
    last = body;
    lastAt = Date.now();
    fetch(TO, { method: "POST", mode: "no-cors", body }).catch(() => { lastAt = 0; });
  };
  const send = () => {
    try {
      const q = api.getQueue();
      const next = [...(q?.queued ?? []), ...(q?.nextUp ?? [])].slice(0, 12).filter((i) => i?.type !== "ad").map(song).filter((s) => s.title).slice(0, 5);
      post({ current: song(q?.current ?? api.getState()?.item), next });
    } catch (e) { post({ error: String(e).slice(0, 200) }); }
  };
  const start = () => {
    api = find();
    if (!api) {
      if (++tries === 20) post({ error: "player not found" });
      return void setTimeout(start, tries < 60 ? 1000 : 15000);
    }
    for (const ev of ["queue_update", "update"]) {
      try { api.getEvents().addListener(ev, () => setTimeout(send, 50)); } catch {}
    }
    send();
    setInterval(send, 3000);
  };
  setTimeout(start, 1500);
})();
