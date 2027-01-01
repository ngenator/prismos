(() => {
  const canvas = document.getElementById("hud-canvas");
  const ctx = canvas.getContext("2d");
  const prismFrame = document.getElementById("prism-frame");
  const connBadge = document.getElementById("conn-status");
  const announcer = document.getElementById("announcer");
  const logOut = document.getElementById("log-output");

  const announce = (msg) => {
    announcer.textContent = "";
    requestAnimationFrame(() => { announcer.textContent = msg; });
  };

  let audioCtx = null;
  function playAudioEvent(ev) {
    if (!document.getElementById("audio-toggle").checked) return;
    try {
      audioCtx = audioCtx || new (window.AudioContext || window.webkitAudioContext)();
      const osc = audioCtx.createOscillator();
      const gain = audioCtx.createGain();
      osc.type = ev.kind === "error" ? "sawtooth" : "sine";
      osc.frequency.value = ev.freq_hz || 880;
      const now = audioCtx.currentTime;
      const dur = Math.max(0.03, (ev.duration_ms || 80) / 1000);
      gain.gain.setValueAtTime(0.001, now);
      gain.gain.exponentialRampToValueAtTime(0.14, now + 0.01);
      gain.gain.exponentialRampToValueAtTime(0.001, now + dur);
      osc.connect(gain);
      gain.connect(audioCtx.destination);
      osc.start(now);
      osc.stop(now + dur + 0.02);
    } catch {
      // Audio autoplay blocked until user gesture; ignore silently.
    }
  }

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
      ...opts,
    });
    if (!res.ok) {
      const txt = await res.text();
      throw new Error(`${res.status}: ${txt}`);
    }
    const ct = res.headers.get("content-type") || "";
    return ct.includes("application/json") ? res.json() : res.text();
  }

  async function sendGesture(gesture) {
    try {
      await api("/api/v1/gesture", {
        method: "POST",
        body: JSON.stringify({ gesture }),
      });
    } catch (err) {
      announce(`Gesture error: ${err.message}`);
    }
  }

  // WebSocket live stream (frames, status, logs, audio)
  let ws;
  function connectWs() {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    ws = new WebSocket(`${proto}//${location.host}/api/v1/ws`);
    ws.binaryType = "blob";

    ws.onopen = () => {
      connBadge.textContent = "Connected";
      connBadge.classList.add("ok");
    };
    ws.onclose = () => {
      connBadge.textContent = "Reconnecting…";
      connBadge.classList.remove("ok");
      setTimeout(connectWs, 1200);
    };
    ws.onmessage = async (event) => {
      if (event.data instanceof Blob) {
        const bmp = await createImageBitmap(event.data);
        ctx.drawImage(bmp, 0, 0, 640, 360);
        bmp.close();
        return;
      }
      try {
        const msg = JSON.parse(event.data);
        if (msg.type === "status") {
          updateStatus(msg.data);
        } else if (msg.type === "audio") {
          playAudioEvent(msg.data);
        } else if (msg.type === "log") {
          appendLog(msg.data);
        }
      } catch {
        // Ignore malformed messages.
      }
    };
  }

  function updateStatus(st) {
    document.getElementById("stat-view").textContent = `View: ${st.view}${st.display_on ? "" : " (SLEEP)"}`;
    document.getElementById("stat-fps").textContent = `FPS: ${st.target_fps}`;
    document.getElementById("stat-cpu").textContent = `CPU: ${st.telemetry.cpu_freq_mhz} MHz (${st.telemetry.temp_c.toFixed(1)}°C)`;
    document.getElementById("stat-bat").textContent = `Bat: ${st.telemetry.battery_pct}%${st.telemetry.charging ? " ⚡" : ""}`;
  }

  function appendLog(e) {
    const line = `[${String(e.level || "info").toUpperCase()}] (${e.source}) ${e.message}\n`;
    logOut.textContent += line;
    if (logOut.textContent.length > 18000) {
      logOut.textContent = logOut.textContent.slice(-12000);
    }
    logOut.scrollTop = logOut.scrollHeight;
  }

  // Fallback initial frame pull
  async function loadFrame() {
    const res = await fetch("/api/v1/frame.png?t=" + Date.now());
    if (!res.ok) return;
    const blob = await res.blob();
    const bmp = await createImageBitmap(blob);
    ctx.drawImage(bmp, 0, 0, 640, 360);
    bmp.close();
  }

  // AR Overlay toggle
  document.getElementById("ar-overlay-toggle").addEventListener("change", (e) => {
    prismFrame.classList.toggle("ar-on", e.target.checked);
  });

  document.getElementById("btn-screenshot").addEventListener("click", () => {
    const a = document.createElement("a");
    a.href = "/api/v1/frame.png";
    a.download = `prismos-${Date.now()}.png`;
    a.click();
  });

  // Virtual touchpad pointer handling
  const pad = document.getElementById("touchpad");
  let ptrDown = null;
  pad.addEventListener("pointerdown", (e) => {
    ptrDown = { x: e.clientX, y: e.clientY, t: Date.now() };
    pad.setPointerCapture(e.pointerId);
  });
  pad.addEventListener("pointerup", (e) => {
    if (!ptrDown) return;
    const dx = e.clientX - ptrDown.x;
    const dy = e.clientY - ptrDown.y;
    const dt = Date.now() - ptrDown.t;
    ptrDown = null;
    if (dy > 38 && Math.abs(dy) > Math.abs(dx)) {
      sendGesture("swipe_down");
    } else if (Math.abs(dx) > 40) {
      sendGesture(dx > 0 ? "swipe_forward" : "swipe_backward");
    } else if (dt >= 550) {
      sendGesture("long_press");
    } else {
      sendGesture("tap");
    }
  });
  pad.addEventListener("dblclick", () => sendGesture("double_tap"));
  pad.addEventListener("keydown", (e) => {
    const map = {
      ArrowRight: "swipe_forward",
      ArrowLeft: "swipe_backward",
      ArrowDown: "swipe_down",
      Enter: "tap",
      " ": "tap",
      Escape: "swipe_down",
      m: "two_finger_tap",
      c: "camera_press",
      p: "power_press",
    };
    if (map[e.key]) {
      e.preventDefault();
      sendGesture(map[e.key]);
    }
  });

  document.querySelectorAll("[data-gesture]").forEach((btn) => {
    btn.addEventListener("click", () => sendGesture(btn.dataset.gesture));
  });

  // Hardware mocks
  let envTimer = null;
  function pushEnv(extra = {}) {
    clearTimeout(envTimer);
    envTimer = setTimeout(async () => {
      const bat = Number(document.getElementById("sim-bat").value);
      const temp = Number(document.getElementById("sim-temp").value);
      const lux = Number(document.getElementById("sim-lux").value);
      const pitch = Number(document.getElementById("sim-pitch").value);
      const charging = document.getElementById("sim-charging").checked;
      const wifi = document.getElementById("sim-wifi").checked;
      document.getElementById("out-bat").textContent = `${bat}%`;
      document.getElementById("out-temp").textContent = `${temp.toFixed(1)}°C`;
      document.getElementById("out-lux").textContent = `${lux}`;
      document.getElementById("out-pitch").textContent = `${pitch}°`;
      try {
        await api("/api/v1/sim/env", {
          method: "POST",
          body: JSON.stringify({
            battery_pct: bat,
            charging,
            temp_c: temp,
            wifi_enabled: wifi,
            ambient_lux: lux,
            imu: { pitch_deg: pitch, roll_deg: 0, yaw_deg: 0, tilt_wake: Boolean(extra.tilt_wake) },
            wink: Boolean(extra.wink),
          }),
        });
      } catch {
        // Ignore in hardware mode.
      }
    }, 60);
  }
  ["sim-bat", "sim-temp", "sim-lux", "sim-pitch", "sim-charging", "sim-wifi"].forEach((id) => {
    document.getElementById(id).addEventListener("input", () => pushEnv());
    document.getElementById(id).addEventListener("change", () => pushEnv());
  });
  document.getElementById("btn-tilt-wake").addEventListener("click", () => pushEnv({ tilt_wake: true }));
  document.getElementById("btn-wink").addEventListener("click", () => pushEnv({ wink: true }));

  // Tabs
  const tabs = Array.from(document.querySelectorAll('[role="tab"]'));
  tabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      tabs.forEach((t) => {
        const selected = t === tab;
        t.setAttribute("aria-selected", String(selected));
        document.getElementById(t.getAttribute("aria-controls")).hidden = !selected;
      });
    });
  });

  // Apps & Lua editor
  const appSelect = document.getElementById("app-select");
  const healthBox = document.getElementById("app-health-box");
  let appsCache = [];

  async function refreshApps(selectId = null) {
    appsCache = await api("/api/v1/apps");
    const prev = selectId || appSelect.value;
    appSelect.innerHTML = "";
    for (const a of appsCache) {
      const opt = document.createElement("option");
      opt.value = a.id;
      opt.textContent = `${a.name} (${a.id}) [${a.health.state}]`;
      appSelect.appendChild(opt);
    }
    if (prev && appsCache.some((a) => a.id === prev)) {
      appSelect.value = prev;
    }
    if (appSelect.value) {
      await loadAppSource(appSelect.value);
    }
  }

  async function loadAppSource(id) {
    const src = await api(`/api/v1/apps/${encodeURIComponent(id)}/source`);
    document.getElementById("editor-manifest").value = src.manifest;
    document.getElementById("editor-lua").value = src.lua;
    const summary = appsCache.find((a) => a.id === id);
    if (summary) {
      if (summary.health.state === "ok") {
        healthBox.textContent = `Health: OK (${summary.source_path})`;
        healthBox.classList.remove("err");
      } else {
        healthBox.textContent = `Health: ${summary.health.state.toUpperCase()} — ${summary.health.message || ""}`;
        healthBox.classList.add("err");
      }
    }
  }

  appSelect.addEventListener("change", () => loadAppSource(appSelect.value));
  document.getElementById("btn-launch-app").addEventListener("click", async () => {
    if (!appSelect.value) return;
    await api(`/api/v1/apps/${encodeURIComponent(appSelect.value)}/launch`, { method: "POST" });
    announce(`Launched ${appSelect.value}`);
  });
  document.getElementById("btn-reload-app").addEventListener("click", async () => {
    const id = appSelect.value;
    if (!id) return;
    try {
      await api("/api/v1/apps/install", {
        method: "POST",
        body: JSON.stringify({
          id,
          manifest: document.getElementById("editor-manifest").value,
          lua: document.getElementById("editor-lua").value,
          launch: true,
        }),
      });
      await refreshApps(id);
      announce(`Saved and reloaded ${id}`);
    } catch (err) {
      healthBox.textContent = `Reload error: ${err.message}`;
      healthBox.classList.add("err");
    }
  });

  // New app native <dialog>
  const newAppDlg = document.getElementById("new-app-dialog");
  document.getElementById("btn-new-app").addEventListener("click", () => {
    newAppDlg.showModal();
  });
  newAppDlg.addEventListener("close", async () => {
    const action = newAppDlg.returnValue;
    newAppDlg.returnValue = "";
    if (action !== "create") return;
    const id = document.getElementById("new-app-id").value.trim();
    const name = document.getElementById("new-app-name").value.trim() || id;
    if (!id) return;
    const manifest = `id = "${id}"\nname = "${name}"\nversion = "0.1.0"\nentry = "main.lua"\nicon = "code"\nenabled = true\n`;
    const lua = `function on_render()\n  return prism.ui.card({\n    title = "${name}",\n    subtitle = "CUSTOM LUA APP",\n    body = "Edit me live in the PrismOS workbench!",\n    footer = "Tap or Swipe down: Home",\n    accent = "cyan",\n    icon = "code",\n  })\nend\n`;
    await api("/api/v1/apps/install", {
      method: "POST",
      body: JSON.stringify({ id, manifest, lua, launch: true }),
    });
    await refreshApps(id);
    announce(`Created app ${id}`);
  });

  // Cards / Notes / Notify forms
  document.getElementById("form-card").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/cards", {
      method: "POST",
      body: JSON.stringify({
        card_id: document.getElementById("card-id").value.trim(),
        title: document.getElementById("card-title").value.trim(),
        spec: {
          kind: "card",
          title: document.getElementById("card-title").value.trim(),
          body: document.getElementById("card-body").value.trim(),
          subtitle: "LIVE CARD",
          footer: "Swipe > Timeline • Down: Home",
          accent: document.getElementById("card-accent").value,
          icon: "code",
        },
      }),
    });
    announce("Live card pushed");
  });

  document.getElementById("form-note").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/apps/notes/message", {
      method: "POST",
      body: JSON.stringify({
        title: document.getElementById("note-title").value.trim(),
        body: document.getElementById("note-body").value.trim(),
      }),
    });
    announce("Note sent to Notes app");
  });

  document.getElementById("form-notify").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/notify", {
      method: "POST",
      body: JSON.stringify({
        title: document.getElementById("notif-title").value.trim(),
        body: document.getElementById("notif-body").value.trim(),
      }),
    });
    announce("Notification pushed");
  });

  // Wi-Fi & Pairing
  async function refreshWifi() {
    const list = document.getElementById("wifi-list");
    const profiles = await api("/api/v1/wifi/profiles");
    list.innerHTML = "";
    for (const p of profiles) {
      const li = document.createElement("li");
      const label = document.createElement("span");
      label.textContent = `${p.ssid} (P${p.priority})`;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn-sm";
      btn.textContent = "Remove";
      btn.setAttribute("aria-label", `Remove Wi-Fi network ${p.ssid}`);
      btn.onclick = async () => {
        await api(`/api/v1/wifi/profiles/${encodeURIComponent(p.ssid)}`, { method: "DELETE" });
        await refreshWifi();
      };
      li.append(label, btn);
      list.appendChild(li);
    }
  }

  document.getElementById("form-wifi").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/wifi/profiles", {
      method: "POST",
      body: JSON.stringify({
        ssid: document.getElementById("wifi-ssid").value.trim(),
        psk: document.getElementById("wifi-psk").value,
        priority: 50,
      }),
    });
    document.getElementById("wifi-ssid").value = "";
    document.getElementById("wifi-psk").value = "";
    await refreshWifi();
    announce("Wi-Fi profile saved");
  });

  document.getElementById("btn-start-pair").addEventListener("click", async () => {
    await api("/api/v1/auth/pair/start", {
      method: "POST",
      body: JSON.stringify({ label: "Demo Wi-Fi Browser" }),
    });
    announce("6-digit pairing PIN displayed on Glass prism");
  });

  document.getElementById("btn-clear-logs").addEventListener("click", () => {
    logOut.textContent = "";
  });

  // Boot
  (async () => {
    connectWs();
    await loadFrame().catch(() => {});
    await refreshApps().catch(() => {});
    await refreshWifi().catch(() => {});
    const recent = await api("/api/v1/logs").catch(() => []);
    for (const e of recent) appendLog(e);
  })();
})();
