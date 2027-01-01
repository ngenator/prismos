(() => {
  const TOKEN_KEY = "prismos_bearer_token";
  const canvas = document.getElementById("mirror-canvas");
  const ctx = canvas.getContext("2d");
  const announcer = document.getElementById("c-announcer");
  const pairDlg = document.getElementById("pair-dialog");

  const announce = (msg) => {
    announcer.textContent = "";
    requestAnimationFrame(() => { announcer.textContent = msg; });
  };

  function authHeaders() {
    const t = localStorage.getItem(TOKEN_KEY);
    return t ? { Authorization: `Bearer ${t}` } : {};
  }

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      ...opts,
      headers: {
        "Content-Type": "application/json",
        ...authHeaders(),
        ...(opts.headers || {}),
      },
    });
    if (res.status === 401) {
      document.getElementById("auth-state").textContent = "Pairing required";
      if (!pairDlg.open) pairDlg.showModal();
      throw new Error("401 Pairing required");
    }
    if (!res.ok) throw new Error(`${res.status}: ${await res.text()}`);
    const ct = res.headers.get("content-type") || "";
    return ct.includes("application/json") ? res.json() : res.text();
  }

  async function refresh() {
    const st = await api("/api/v1/status");
    document.getElementById("auth-state").textContent = st.mode === "sim" ? "Trusted (Sim)" : "Connected";
    const sleepNote = st.display_on ? "" : " (SLEEP — click Tap to wake)";
    document.getElementById("device-summary").textContent =
      `View: ${st.view}${sleepNote} • Battery: ${st.telemetry.battery_pct}% • CPU: ${st.telemetry.cpu_freq_mhz} MHz (${st.telemetry.temp_c.toFixed(1)}°C) • Wi-Fi: ${st.wifi.ip || "offline"}`;
    document.getElementById("c-bright").value = st.brightness;
    document.getElementById("c-bright-out").textContent = `${st.brightness}%`;
    document.getElementById("c-byo").value = st.settings.byo_endpoint || "";

    const frameRes = await fetch("/api/v1/frame.png?t=" + Date.now(), { headers: authHeaders() });
    if (frameRes.ok) {
      const bmp = await createImageBitmap(await frameRes.blob());
      ctx.drawImage(bmp, 0, 0, 640, 360);
      bmp.close();
    }

    const profiles = await api("/api/v1/wifi/profiles");
    const wifiList = document.getElementById("c-wifi-list");
    wifiList.innerHTML = "";
    for (const p of profiles) {
      const li = document.createElement("li");
      const s = document.createElement("span");
      s.textContent = p.ssid;
      const b = document.createElement("button");
      b.type = "button";
      b.className = "btn-sm";
      b.textContent = "Remove";
      b.onclick = async () => {
        await api(`/api/v1/wifi/profiles/${encodeURIComponent(p.ssid)}`, { method: "DELETE" });
        refresh();
      };
      li.append(s, b);
      wifiList.appendChild(li);
    }

    const apps = await api("/api/v1/apps");
    const appsList = document.getElementById("c-apps-list");
    appsList.innerHTML = "";
    for (const a of apps) {
      const li = document.createElement("li");
      const s = document.createElement("span");
      s.textContent = `${a.name} (${a.health.state})`;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn-sm";
      btn.textContent = "Reload";
      btn.onclick = async () => {
        await api(`/api/v1/apps/${encodeURIComponent(a.id)}/reload`, { method: "POST" });
        announce(`Reloaded ${a.name}`);
        refresh();
      };
      li.append(s, btn);
      appsList.appendChild(li);
    }
  }

  document.querySelectorAll("[data-gesture]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      await api("/api/v1/gesture", {
        method: "POST",
        body: JSON.stringify({ gesture: btn.dataset.gesture }),
      });
      setTimeout(refresh, 120);
    });
  });

  document.getElementById("wifi-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/wifi/profiles", {
      method: "POST",
      body: JSON.stringify({
        ssid: document.getElementById("c-ssid").value.trim(),
        psk: document.getElementById("c-psk").value,
        priority: 50,
      }),
    });
    document.getElementById("c-ssid").value = "";
    document.getElementById("c-psk").value = "";
    announce("Wi-Fi saved");
    refresh();
  });

  document.getElementById("card-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/cards", {
      method: "POST",
      body: JSON.stringify({
        card_id: "companion",
        title: document.getElementById("c-card-title").value.trim(),
        spec: {
          kind: "card",
          title: document.getElementById("c-card-title").value.trim(),
          body: document.getElementById("c-card-body").value.trim(),
          subtitle: "COMPANION PORTAL",
          accent: "cyan",
          icon: "code",
        },
      }),
    });
    announce("Live card pushed");
    refresh();
  });

  document.getElementById("note-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/apps/notes/message", {
      method: "POST",
      body: JSON.stringify({
        title: document.getElementById("c-note-title").value.trim(),
        body: document.getElementById("c-note-body").value.trim(),
      }),
    });
    announce("Note sent");
  });

  document.getElementById("c-bright").addEventListener("input", (e) => {
    document.getElementById("c-bright-out").textContent = `${e.target.value}%`;
  });

  document.getElementById("settings-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    await api("/api/v1/settings", {
      method: "POST",
      body: JSON.stringify({
        brightness: Number(document.getElementById("c-bright").value),
        byo_endpoint: document.getElementById("c-byo").value.trim(),
      }),
    });
    announce("Settings saved");
    refresh();
  });

  document.getElementById("btn-pair-open").addEventListener("click", () => pairDlg.showModal());
  document.getElementById("btn-request-pin").addEventListener("click", async () => {
    await fetch("/api/v1/auth/pair/start", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ label: "Companion Browser" }),
    });
    announce("6-digit PIN shown on Glass");
  });
  pairDlg.addEventListener("close", async () => {
    const action = pairDlg.returnValue;
    pairDlg.returnValue = "";
    if (action !== "verify") return;
    const pin = document.getElementById("pair-pin").value.trim();
    const res = await fetch("/api/v1/auth/pair/verify", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ pin, label: "Companion Browser" }),
    });
    if (res.ok) {
      const data = await res.json();
      localStorage.setItem(TOKEN_KEY, data.token);
      announce("Paired successfully");
      refresh();
    } else {
      announce("Invalid or expired PIN");
    }
  });

  refresh().catch(() => {});
  setInterval(() => refresh().catch(() => {}), 2000);
})();
