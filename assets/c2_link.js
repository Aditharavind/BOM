/* ==========================================================================
   C2 link layer  (runs inside the UI webview / browser)
     - discovers the backend, keeps a WebSocket for telemetry + commands
     - one low-latency WebRTC receive-only connection per *visible* camera
     - pushes events to Rust through dioxus.send()
   ========================================================================== */
(function () {
  const BACKEND_PORT = 8088;
  const LS = (k, v) => { try { if (v === undefined) return localStorage.getItem(k); localStorage.setItem(k, v); } catch (_) { return null; } };

  if (window.c2 && window.c2.stop) window.c2.stop();   // hot-reload / re-init safe

  const S = { emit: () => {}, base: null, ws: null, pcs: {}, timers: [], stopped: false, wsTry: 0, hw: {}, hwSeen: false };

  const uniq = (a) => a.filter((x, i) => x && a.indexOf(x) === i);

  /** "192.168.1.20" | "192.168.1.20:8088" | "http://192.168.1.20:8088/x" -> "http://192.168.1.20:8088" */
  function normBase(u) {
    if (!u) return null;
    u = String(u).trim();
    if (!u) return null;
    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(u)) u = 'http://' + u;
    try {
      const x = new URL(u);
      if (x.protocol !== 'http:' && x.protocol !== 'https:') return null;
      const port = x.port || (x.protocol === 'http:' ? String(BACKEND_PORT) : '');
      return `${x.protocol}//${x.hostname}${port ? ':' + port : ''}`;
    } catch (_) { return null; }
  }
  // Name shown in the backend's /api/operators and /api/sessions lists.
  const clientName = () => LS('c2_name') || (window.KavachHud ? 'kavach-tablet' : (/Android/i.test(navigator.userAgent) ? 'android' : 'browser'));
  const configured = () => normBase(new URLSearchParams(location.search).get('backend')) || normBase(LS('c2_backend'));

  const candidates = () => {
    const q = normBase(new URLSearchParams(location.search).get('backend'));
    // On Android/desktop the app itself is served from a custom scheme (https://dioxus.index.html):
    // never treat our own origin as the backend there.
    const http = location.protocol.startsWith('http') && !location.hostname.startsWith('dioxus.');
    return uniq([
      q, normBase(LS('c2_backend')),
      http ? location.origin : null,
      http ? `${location.protocol}//${location.hostname}:${BACKEND_PORT}` : null,
      `http://127.0.0.1:${BACKEND_PORT}`,
    ]);
  };

  /** -> { ok: true } | { ok: false, err: "human readable reason" } */
  async function probe(base) {
    const ac = new AbortController(); const t = setTimeout(() => ac.abort(), 2500);
    try {
      const r = await fetch(base + '/api/health', { signal: ac.signal, cache: 'no-store' });
      clearTimeout(t);
      if (!r.ok) return { ok: false, err: `${base} answered HTTP ${r.status} - not the KAVACH backend` };
      let j = null;
      try { j = await r.json(); } catch (_) {}
      // must really be the C2 backend, not some other web server / an SPA fallback page
      if (j && j.ok === true && Array.isArray(j.cameras)) return { ok: true };
      return { ok: false, err: `${base} is reachable but is not the KAVACH backend` };
    } catch (e) {
      clearTimeout(t);
      if (e && e.name === 'AbortError')
        return { ok: false, err: `no answer from ${base} (timeout). Same network as the backend? Its firewall must allow 8088/tcp.` };
      return { ok: false, err: `cannot reach ${base} (connection refused or blocked). Is the backend running? Firewall: allow 8088/tcp.` };
    }
  }

  /* ---------- websocket: telemetry in, commands out ---------- */
  async function connectWs() {
    if (S.stopped || S.ws || S.connecting) return;    // one discovery round at a time
    S.connecting = true;
    try { await connectWsOnce(); } finally { S.connecting = false; }
  }

  async function connectWsOnce() {
    let base = null;
    const want = configured();
    let why = '';
    for (const c of candidates()) {
      const r = await probe(c);
      if (r.ok) { base = c; break; }
      if (c === want) why = r.err;            // only the operator's own setting deserves an error message
    }
    if (S.stopped || S.ws) return;
    if (!base) { S.emit({ t: 'link', up: false, base: null, want: want || '', err: why || 'no KAVACH backend found on this network - set its address in Settings' }); return; }
    S.base = base;
    const ws = new WebSocket(base.replace(/^http/, 'ws') + '/ws?client=' + encodeURIComponent(clientName()));
    S.ws = ws;
    ws.onopen = () => S.emit({ t: 'link', up: true, base, want: want || '', err: '' });
    // backend frames carry `type`; link-layer events carry `t` -> normalise to `t`
    ws.onmessage = (e) => {
      try {
        const m = JSON.parse(e.data); m.t = m.t || m.type;
        if (m.t === 'cams' && Array.isArray(m.cams)) {       // backend camera health
          S.hw = {}; S.hwSeen = true;
          for (const c of m.cams) S.hw[c.id] = c.state;
        }
        S.emit(m);
      } catch (_) {}
    };
    const down = () => {
      if (S.ws !== ws) return;
      S.ws = null; S.base = null; S.hw = {}; S.hwSeen = false;
      S.emit({ t: 'link', up: false, base: null, want: want || '', err: `lost the WebSocket to ${base}` });
      closeAllCams();
    };
    ws.onclose = down; ws.onerror = down;
  }

  /* ---------- cameras ---------- */
  const vid = (i) => document.getElementById('cam-video-' + i);
  const visible = (i) => { const v = vid(i); return !!(v && v.offsetParent !== null && !document.hidden); };

  function waitIce(pc, ms) {
    return new Promise((res) => {
      if (pc.iceGatheringState === 'complete') return res();
      const t = setTimeout(res, ms);
      pc.addEventListener('icegatheringstatechange', () => {
        if (pc.iceGatheringState === 'complete') { clearTimeout(t); res(); }
      });
    });
  }

  async function connectCam(i) {
    if (S.pcs[i] || !S.base) return;
    const base = S.base;
    const rec = { pc: null, last: null, bytes: 0, t: 0, frames: 0, quiet: 0, closed: false };
    S.pcs[i] = rec;
    S.emit({ t: 'cam', id: i, state: 'connecting' });
    try {
      const pc = new RTCPeerConnection({ iceServers: [], bundlePolicy: 'max-bundle' });
      rec.pc = pc;
      pc.addTransceiver('video', { direction: 'recvonly' });
      pc.ontrack = (e) => {
        const v = vid(i); if (!v) return;
        v.srcObject = e.streams[0] || new MediaStream([e.track]);
        v.muted = true; v.playsInline = true;
        v.play().catch(() => {});
        try { e.receiver.playoutDelayHint = 0; } catch (_) {}      // Chromium: no extra playout delay
        try { e.receiver.jitterBufferTarget = 0; } catch (_) {}    // newer spec name
      };
      pc.onconnectionstatechange = () => {
        if (pc.connectionState === 'failed')
          dropCam(i, 'down', 'video path failed - laptop firewall must allow UDP 50000-50200');
        else if (pc.connectionState === 'closed') dropCam(i, 'down');
      };
      await pc.setLocalDescription(await pc.createOffer());
      await waitIce(pc, 1200);
      const r = await fetch(`${base}/api/cam/${i}/offer?client=${encodeURIComponent(clientName())}`, {
        method: 'POST', headers: { 'content-type': 'application/json' },
        body: JSON.stringify(pc.localDescription),
      });
      if (!r.ok) {
        const txt = await r.text(); let msg = txt;
        try { msg = JSON.parse(txt).error || txt; } catch (_) {}
        throw new Error(msg);
      }
      const ans = await r.json();
      rec.session = ans.session_id;
      await pc.setRemoteDescription({ type: ans.type, sdp: ans.sdp });
    } catch (err) {
      console.warn('cam', i, err);
      dropCam(i, 'down', 'signalling failed: ' + (err && err.message ? err.message : err));
    }
  }

  function dropCam(i, state, err) {
    const rec = S.pcs[i]; if (!rec) return;
    delete S.pcs[i]; rec.closed = true;
    try { rec.pc && rec.pc.close(); } catch (_) {}
    const v = vid(i); if (v) { try { v.srcObject = null; } catch (_) {} }
    S.emit({ t: 'cam', id: i, state: state || 'idle', err: err || '' });
  }
  function closeAllCams() { Object.keys(S.pcs).forEach((i) => dropCam(+i, 'idle')); }

  async function pollStats() {
    for (const [k, rec] of Object.entries(S.pcs)) {
      const i = +k; if (!rec.pc || rec.closed) continue;
      try {
        const rep = await rec.pc.getStats();
        let inb = null, pair = null;
        rep.forEach((s) => {
          if (s.type === 'inbound-rtp' && s.kind === 'video') inb = s;
          if (s.type === 'candidate-pair' && (s.nominated || s.state === 'succeeded') && s.currentRoundTripTime != null) pair = s;
        });
        if (!inb) continue;
        const now = performance.now();
        const dt = rec.t ? (now - rec.t) / 1000 : 0;
        const kbps = dt ? Math.round(((inb.bytesReceived - rec.bytes) * 8) / 1000 / dt) : 0;
        const dF = inb.framesDecoded - rec.frames;
        rec.bytes = inb.bytesReceived; rec.t = now; rec.frames = inb.framesDecoded;
        const live = inb.framesDecoded > 0 && (dF > 0 || !dt);
        rec.quiet = live ? 0 : rec.quiet + 1;
        if (rec.quiet > 6) { dropCam(i, 'down', 'no video frames for 6 s - reconnecting'); continue; }
        const jb = inb.jitterBufferEmittedCount ? Math.round((inb.jitterBufferDelay / inb.jitterBufferEmittedCount) * 1000) : null;
        S.emit({
          t: 'cam', id: i, state: live ? 'live' : 'connecting',
          w: inb.frameWidth || 0, h: inb.frameHeight || 0, fps: inb.framesPerSecond || 0, kbps,
          rtt: pair ? Math.round(pair.currentRoundTripTime * 1000) : null,
          lost: inb.packetsLost || 0, jb,
        });
      } catch (_) {}
    }
  }

  function tick() {
    if (S.stopped) return;
    if (!S.ws) connectWs();
    // only open video for cameras the backend reports as live (old backends: no reports -> try anyway)
    const camOk = (i) => !S.hwSeen || S.hw[i] === 'live';
    for (let i = 0; i < 3; i++) {
      const want = !!S.base && visible(i) && camOk(i);
      if (want && !S.pcs[i]) connectCam(i);
      if (!want && S.pcs[i]) dropCam(i, 'idle');
    }
  }

  function stop() {
    S.stopped = true; S.timers.forEach(clearInterval);
    try { S.ws && S.ws.close(); } catch (_) {}
    closeAllCams();
  }

  window.c2 = {
    stop,
    cmd: (o) => { if (S.ws && S.ws.readyState === 1) S.ws.send(JSON.stringify(o)); },
    pref: (k, v) => LS(k, v),
    setBackend: (url) => {
      const n = normBase(url) || '';
      LS('c2_backend', n);
      S.emit({ t: 'prefs', backend: n });
      try { S.ws && S.ws.close(); } catch (_) {}
      S.ws = null; S.base = null; closeAllCams();
      connectWs();
    },
    /** debug: receive-side stats of every active camera connection */
    dbg: async () => {
      const o = {};
      for (const [i, r] of Object.entries(S.pcs)) {
        if (!r.pc) continue;
        const rep = await r.pc.getStats(); const row = { ice: r.pc.iceConnectionState, conn: r.pc.connectionState };
        rep.forEach((s) => {
          if (s.type === 'inbound-rtp') Object.assign(row, { pkts: s.packetsReceived, bytes: s.bytesReceived, lost: s.packetsLost, decoded: s.framesDecoded, dropped: s.framesDropped, keys: s.keyFramesDecoded, dec: s.decoderImplementation, pli: s.pliCount, nack: s.nackCount, w: s.frameWidth, h: s.frameHeight, fps: s.framesPerSecond, err: s.decodeErrors });
          if (s.type === 'codec') row.codec = s.mimeType + ' ' + (s.sdpFmtpLine || '');
        });
        o[i] = row;
      }
      return o;
    },
    /** backend log backlog -> {t:'logs_backlog', entries:[…]} */
    logsBacklog: async (limit) => {
      if (!S.base) return;
      try {
        const j = await (await fetch(`${S.base}/api/logs?limit=${limit || 1000}`, { cache: 'no-store' })).json();
        S.emit({ t: 'logs_backlog', entries: j.entries || [] });
      } catch (_) {}
    },
    base: () => S.base,
    health: async () => { if (!S.base) return null; try { return await (await fetch(S.base + '/api/health')).json(); } catch (_) { return null; } },
  };

  // start
  S.emit = (m) => dioxus.send(m);
  // KAVACH Android app: the operator HUD engine (USB board + controller) pushes its state here.
  window.__kvPush = (o) => { try { S.emit(Object.assign({ t: 'hud' }, typeof o === 'string' ? JSON.parse(o) : o)); } catch (_) {} };
  // HUD E-STOP "hold to release": handled right here instead of through the Rust UI, so the hold
  // starts on the engine the instant the finger lands and the fill animates locally (no 100 ms
  // state-push round trip). The engine still times the hold and decides the release.
  if (!window.__kvHoldWired) {
    window.__kvHoldWired = true;
    let held = null;
    const end = () => {
      if (!held) return;
      delete held.dataset.hold; held = null;
      try { window.KavachHud && window.KavachHud.endRelease(); } catch (_) {}
    };
    document.addEventListener('pointerdown', (e) => {
      const b = e.target.closest && e.target.closest('.kv-estop.engaged');
      if (!b || !window.KavachHud) return;
      held = b; b.dataset.hold = '1';
      try { b.setPointerCapture(e.pointerId); } catch (_) {}
      try { window.KavachHud.beginRelease(); } catch (_) {}
    }, true);
    for (const ev of ['pointerup', 'pointercancel', 'lostpointercapture']) document.addEventListener(ev, end, true);
  }
  S.emit({ t: 'prefs', theme: LS('c2_theme'), backend: normBase(LS('c2_backend')) || '' });
  S.timers.push(setInterval(tick, 1000), setInterval(pollStats, 1000));
  tick();
})();
