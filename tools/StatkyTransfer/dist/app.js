const tauriInvoke = window.__TAURI__ && window.__TAURI__.core ? window.__TAURI__.core.invoke : null;

let snapshot = null;
let busy = false;
let portEdited = false;
let lastFilesSig = "";
let lastLogsSig = "";
let toastTimer = null;

const $ = (id) => document.getElementById(id);

const icons = {
  play: '<svg viewBox="0 0 24 24" fill="none"><path d="M8 5.5v13l10-6.5-10-6.5Z" fill="currentColor"/></svg>',
  stop: '<svg viewBox="0 0 24 24" fill="none"><rect x="6.5" y="6.5" width="11" height="11" rx="2" fill="currentColor"/></svg>',
  copy: '<svg viewBox="0 0 24 24" fill="none"><rect x="8" y="8" width="11" height="11" rx="2" stroke="currentColor" stroke-width="1.8"/><path d="M16 8V6.5A1.5 1.5 0 0 0 14.5 5h-8A1.5 1.5 0 0 0 5 6.5v8A1.5 1.5 0 0 0 6.5 16H8" stroke="currentColor" stroke-width="1.8"/></svg>',
  emptyFiles: '<svg viewBox="0 0 24 24" fill="none"><path d="M4 7a2 2 0 0 1 2-2h3.6l2 2H18a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7Z" stroke="currentColor" stroke-width="1.6"/></svg>',
  emptyLogs: '<svg viewBox="0 0 24 24" fill="none"><path d="M12 7v5l3 2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/><circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="1.6"/></svg>',
};

function escapeHtml(text) {
  return String(text)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function formatSize(bytes) {
  const n = Number(bytes) || 0;
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(2)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function formatTime(ms) {
  try {
    return new Date(ms).toLocaleTimeString("zh-CN", { hour12: false });
  } catch (_) {
    return "--:--:--";
  }
}

function showToast(message, isError = false) {
  const el = $("toast");
  el.textContent = message;
  el.className = "toast show" + (isError ? " error" : "");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    el.className = "toast";
  }, 2400);
}

async function invoke(cmd, args = {}) {
  if (!tauriInvoke) throw new Error("Tauri 接口不可用");
  return await tauriInvoke(cmd, args);
}

function renderStatus(snap) {
  const pill = $("statusPill");
  pill.className = "status-pill " + (snap.running ? "running" : "stopped");
  $("statusText").textContent = snap.running ? "服务运行中" : "服务已停止";
  $("version").textContent = "v" + snap.version;

  const toggle = $("btnToggle");
  toggle.className = "btn primary" + (snap.running ? " stop" : "");
  toggle.disabled = busy;
  $("toggleText").textContent = snap.running ? "停止服务" : "启动服务";
  $("toggleIcon").innerHTML = snap.running ? icons.stop : icons.play;

  $("folderText").textContent = snap.folder || "尚未选择文件夹";
  $("folderPath").title = snap.folder || "";
  $("portInput").disabled = snap.running || busy;
  if (document.activeElement !== $("portInput") && !portEdited) {
    $("portInput").value = snap.port;
  }

  const hintBox = $("hintBox");
  const portHint = $("portHint");
  if (snap.port === 8765) {
    hintBox.classList.remove("warn");
    portHint.textContent = "支持 VMware NAT 与桥接网络；也可以把文件夹直接拖进窗口";
  } else {
    hintBox.classList.add("warn");
    portHint.textContent = "当前端口不是 8765，StatkyOS 内置传输工具默认只连接 8765";
  }

  $("vmAddr").textContent = snap.vmUrl;
  $("vmAddr").parentElement.classList.toggle("off", !snap.running);

  const lanList = $("lanList");
  if (!snap.running || !snap.lanUrls || snap.lanUrls.length === 0) {
    lanList.innerHTML = '<span class="lan-empty">' +
      (snap.running ? "未检测到局域网地址，可使用虚拟机地址" : "服务启动后显示") +
      "</span>";
  } else {
    const sig = snap.lanUrls.join("|");
    if (lanList.dataset.sig !== sig) {
      lanList.dataset.sig = sig;
      lanList.innerHTML = snap.lanUrls
        .map(
          (url) =>
            `<div class="lan-chip"><span title="${escapeHtml(url)}">${escapeHtml(url)}</span>` +
            `<button class="icon-mini" data-copy="${escapeHtml(url)}" title="复制地址">${icons.copy}</button></div>`
        )
        .join("");
    }
  }
}

function badgeClass(ext) {
  const e = (ext || "").toLowerCase();
  if (["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "svg"].includes(e)) return "img";
  if (["txt", "md", "pdf", "doc", "docx", "rtf", "log"].includes(e)) return "doc";
  if (["exe", "dll", "msi", "app"].includes(e)) return "exe";
  if (["zip", "rar", "7z", "tar", "gz"].includes(e)) return "zip";
  if (["js", "ts", "py", "c", "h", "rs", "css", "html", "json", "bat", "ps1"].includes(e)) return "code";
  return "";
}

function renderFiles(snap) {
  const list = $("fileList");
  $("fileCount").textContent = `${snap.files.length} 个文件`;
  $("totalSize").textContent = formatSize(snap.totalSize);
  const sig = JSON.stringify(snap.files);
  if (sig === lastFilesSig) return;
  lastFilesSig = sig;

  if (snap.files.length === 0) {
    list.innerHTML =
      `<div class="empty">${icons.emptyFiles}<span>这个文件夹里还没有可发送的文件</span>` +
      `<span style="font-size:11.5px">可以把文件放进共享文件夹，或拖入其它文件夹到窗口</span></div>`;
    return;
  }
  list.innerHTML = snap.files
    .map((f) => {
      const label = (f.ext || "FILE").slice(0, 4);
      const cls = badgeClass(f.ext);
      return (
        `<div class="file-row">` +
        `<div class="file-badge ${cls}">${escapeHtml(label)}</div>` +
        `<div class="file-info"><div class="file-name" title="${escapeHtml(f.name)}">${escapeHtml(f.name)}</div>` +
        `<div class="file-sub">文件编号 #${f.id}</div></div>` +
        `<div class="file-size">${formatSize(f.size)}</div>` +
        `</div>`
      );
    })
    .join("");
}

function renderLogs(snap) {
  const list = $("logList");
  $("reqCount").textContent = `${snap.requests} 次请求`;
  $("sentBytes").textContent = formatSize(snap.bytesSent);
  const sig = JSON.stringify(snap.logs);
  if (sig === lastLogsSig) return;
  lastLogsSig = sig;

  if (!snap.logs || snap.logs.length === 0) {
    list.innerHTML =
      `<div class="empty">${icons.emptyLogs}<span>等待 StatkyOS 连接…</span>` +
      `<span style="font-size:11.5px">连接成功后，文件列表和下载进度会显示在这里</span></div>`;
    return;
  }
  list.innerHTML = snap.logs
    .map((log) => {
      const ok = log.status === 200;
      const cls = !ok ? "err" : log.action === "下载" ? "dl" : "";
      const statusLabel = log.status === 200 ? "" : ` · HTTP ${log.status}`;
      const bytesLabel = log.bytes > 0 ? ` · ${formatSize(log.bytes)}` : "";
      return (
        `<div class="log-row">` +
        `<span class="log-time">${escapeHtml(formatTime(log.timeMs))}</span>` +
        `<div class="log-body">` +
        `<div class="log-line1"><span class="log-action ${cls}">${escapeHtml(log.action)}</span>` +
        `<span class="log-detail" title="${escapeHtml(log.detail)}">${escapeHtml(log.detail)}</span></div>` +
        `<div class="log-meta">${escapeHtml(log.client)}${bytesLabel}${statusLabel}</div>` +
        `</div></div>`
      );
    })
    .join("");
}

function render(snap) {
  snapshot = snap;
  renderStatus(snap);
  renderFiles(snap);
  renderLogs(snap);
}

async function refresh() {
  try {
    const snap = await invoke("get_state");
    render(snap);
  } catch (err) {
    console.error(err);
  }
}

async function loop() {
  await refresh();
  setTimeout(loop, 750);
}

async function withBusy(fn) {
  if (busy) return;
  busy = true;
  try {
    await fn();
  } catch (err) {
    showToast(String(err && err.message ? err.message : err), true);
  } finally {
    busy = false;
    await refresh();
  }
}

function readPort() {
  const n = Number($("portInput").value);
  if (!Number.isInteger(n) || n < 1024 || n > 65535) {
    showToast("端口需在 1024 - 65535 之间", true);
    return null;
  }
  return n;
}

$("btnChoose").addEventListener("click", () =>
  withBusy(async () => {
    const snap = await invoke("choose_folder");
    if (!snap.running) {
      const port = readPort();
      if (port === null) return;
      const started = await invoke("start_server", { port });
      render(started);
      showToast("已切换文件夹并启动服务");
    } else {
      render(snap);
      showToast("已切换共享文件夹");
    }
  })
);

$("btnOpen").addEventListener("click", () =>
  withBusy(async () => {
    await invoke("open_folder");
  })
);

$("btnToggle").addEventListener("click", () =>
  withBusy(async () => {
    if (!snapshot) return;
    if (snapshot.running) {
      const snap = await invoke("stop_server");
      render(snap);
      showToast("传输服务已停止");
    } else {
      const port = readPort();
      if (port === null) return;
      const snap = await invoke("start_server", { port });
      portEdited = false;
      render(snap);
      showToast("传输服务已启动");
    }
  })
);

$("portInput").addEventListener("input", () => {
  portEdited = true;
});

$("copyVm").addEventListener("click", async () => {
  if (!snapshot) return;
  await copyText(snapshot.vmUrl);
});

$("lanList").addEventListener("click", async (event) => {
  const btn = event.target.closest("[data-copy]");
  if (!btn) return;
  await copyText(btn.dataset.copy);
});

async function copyText(text) {
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
    } else {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    showToast("地址已复制：" + text);
  } catch (_) {
    showToast("复制失败，请手动选择复制", true);
  }
}

let dragHideTimer = null;
window.addEventListener("dragenter", (e) => {
  e.preventDefault();
  clearTimeout(dragHideTimer);
  document.body.classList.add("dragging");
});
window.addEventListener("dragover", (e) => e.preventDefault());
window.addEventListener("dragleave", () => {
  dragHideTimer = setTimeout(() => document.body.classList.remove("dragging"), 120);
});
window.addEventListener("drop", (e) => {
  e.preventDefault();
  document.body.classList.remove("dragging");
});

loop();
