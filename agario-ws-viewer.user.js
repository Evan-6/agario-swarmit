// ==UserScript==
// @name         Agar.io WS URL Viewer
// @namespace    local.agar-ws-url-viewer
// @version      1.0.3
// @description  View and copy Agar.io WebSocket URLs and connection status.
// @match        https://agar.io/*
// @match        https://www.agar.io/*
// @run-at       document-start
// @grant        unsafeWindow
// @grant        GM_addStyle
// @grant        GM_setClipboard
// ==/UserScript==

(() => {
  'use strict';

  const pageWindow = typeof unsafeWindow !== 'undefined' ? unsafeWindow : window;

  if (pageWindow.__wsUrlViewerInstalled) return;
  pageWindow.__wsUrlViewerInstalled = true;

  const OriginalWebSocket = pageWindow.WebSocket;
  if (!OriginalWebSocket) return;

  const MAX_ENTRIES = 50;
  const VALID_STATUSES = new Set(['CONNECTING', 'OPEN', 'CLOSED', 'ERROR']);
  const isTopFrame = pageWindow === pageWindow.top;
  const entries = new Map();
  let panel = null;
  let reopenButton = null;
  let listEl = null;
  let titleEl = null;
  let collapseButton = null;
  let collapsed = false;
  let dismissed = false;
  let styleInstalled = false;

  function flashTitle(text) {
    try {
      if (!titleEl) return;
      titleEl.textContent = text;
      setTimeout(() => render(), 900);
    } catch {
      // Monitoring UI must never break the page.
    }
  }

  async function copyText(text, successMessage) {
    try {
      if (typeof GM_setClipboard === 'function') {
        await GM_setClipboard(text, 'text');
        flashTitle(successMessage);
        return;
      }
      throw new Error('GM_setClipboard unavailable');
    } catch {
      // Fall through to the Clipboard API.
    }
    try {
      if (!navigator.clipboard?.writeText) {
        flashTitle('Clipboard unavailable');
        return;
      }
      await navigator.clipboard.writeText(text);
      flashTitle(successMessage);
    } catch {
      flashTitle('Copy failed');
    }
  }

  function statusColor(status) {
    if (status === 'OPEN') return '#4ade80';
    if (status === 'CONNECTING') return '#facc15';
    if (status === 'ERROR') return '#f87171';
    return '#9ca3af';
  }

  function validateEntry(entry) {
    if (!entry || typeof entry !== 'object') return null;
    if (typeof entry.id !== 'string' || entry.id.length === 0 || entry.id.length > 128) return null;
    if (typeof entry.url !== 'string' || entry.url.length === 0 || entry.url.length > 4096) return null;
    let parsed;
    try {
      parsed = new URL(entry.url);
    } catch {
      return null;
    }
    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') return null;
    if (!VALID_STATUSES.has(entry.status)) return null;

    const clean = {
      id: entry.id,
      url: entry.url,
      status: entry.status,
      time: typeof entry.time === 'string' && entry.time.length <= 64
        ? entry.time
        : new Date().toLocaleTimeString(),
    };
    if (Number.isInteger(entry.code) && entry.code >= 0 && entry.code <= 9999) {
      clean.code = entry.code;
    }
    if (typeof entry.reason === 'string' && entry.reason.length <= 256) {
      clean.reason = entry.reason;
    }
    if (typeof entry.wasClean === 'boolean') clean.wasClean = entry.wasClean;
    if (typeof entry.hadError === 'boolean') clean.hadError = entry.hadError;
    return clean;
  }

  function pruneEntries() {
    while (entries.size > MAX_ENTRIES) {
      let victim = null;
      for (const [id, entry] of entries) {
        if (entry.status === 'CLOSED') { victim = id; break; }
      }
      if (victim === null) {
        for (const [id, entry] of entries) {
          if (entry.status !== 'OPEN') { victim = id; break; }
        }
      }
      if (victim === null) victim = entries.keys().next().value;
      entries.delete(victim);
    }
  }

  function render() {
    try {
      if (!isTopFrame || dismissed) return;
      ensurePanel();
      if (!panel || !listEl || !titleEl) return;

      titleEl.textContent = `WebSockets (${entries.size})`;
      listEl.replaceChildren();

      if (entries.size === 0) {
        const empty = document.createElement('div');
        empty.textContent = 'No WebSocket connections detected';
        empty.style.opacity = '0.75';
        listEl.appendChild(empty);
        return;
      }

      for (const entry of [...entries.values()].reverse()) {
        const row = document.createElement('button');
        row.type = 'button';
        row.title = 'Click to copy the URL';
        row.setAttribute('aria-label', `Copy ${entry.status} WebSocket URL ${entry.url}`);
        row.style.cssText = [
          'display:block',
          'width:100%',
          'padding:6px 0',
          'border:0',
          'border-top:1px solid rgba(255,255,255,.14)',
          'background:transparent',
          'color:inherit',
          'font:inherit',
          'text-align:left',
          'cursor:pointer',
          'word-break:break-all',
        ].join(';');

        const main = document.createElement('span');
        main.style.display = 'block';
        const badge = document.createElement('span');
        badge.textContent = `[${entry.status}] `;
        badge.style.color = statusColor(entry.status);
        badge.style.fontWeight = '700';

        const url = document.createElement('span');
        url.textContent = entry.url;
        main.append(badge, url);

        const meta = document.createElement('span');
        const parts = [entry.time];
        if (entry.hadError && entry.status === 'OPEN') parts.push('error seen, still open');
        if (entry.code !== undefined) parts.push(`close code: ${entry.code}`);
        if (entry.reason) parts.push(`reason: ${entry.reason}`);
        if (entry.wasClean !== undefined) parts.push(`wasClean: ${entry.wasClean}`);
        meta.textContent = parts.join('  ');
        meta.style.cssText = 'display:block;opacity:.65;margin-top:2px;word-break:break-all';

        row.append(main, meta);
        row.addEventListener('click', () => {
          copyText(entry.url, 'URL copied');
        });
        listEl.appendChild(row);
      }
    } catch {
      // Monitoring UI must never break the page.
    }
  }

  function makeButton(label, onClick) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = label;
    button.setAttribute('aria-label', label);
    button.style.cssText = [
      'background:rgba(255,255,255,.12)',
      'color:#fff',
      'border:1px solid rgba(255,255,255,.25)',
      'border-radius:4px',
      'padding:2px 7px',
      'font:12px monospace',
      'cursor:pointer',
    ].join(';');
    button.addEventListener('click', onClick);
    return button;
  }

  function ensureReopenButton() {
    try {
      if (!isTopFrame || !dismissed || reopenButton?.isConnected) return;
      if (!document.documentElement) return;
      reopenButton = makeButton('WS URLs', () => {
        dismissed = false;
        reopenButton?.remove();
        reopenButton = null;
        ensurePanel();
        render();
      });
      reopenButton.style.cssText += ';position:fixed;bottom:10px;left:10px;z-index:2147483647;background:rgba(17,17,17,.94)';
      document.documentElement.appendChild(reopenButton);
    } catch {
      // Monitoring UI must never break the page.
    }
  }

  function ensurePanel() {
    try {
      if (!isTopFrame || dismissed || panel?.isConnected) return;
      if (!document.documentElement) return;

      if (!styleInstalled && typeof GM_addStyle === 'function') {
        GM_addStyle(`
          #ws-url-viewer-panel, #ws-url-viewer-panel * {
            box-sizing: border-box;
          }
        `);
        styleInstalled = true;
      }

      panel = document.createElement('div');
      panel.id = 'ws-url-viewer-panel';
      panel.setAttribute('role', 'region');
      panel.setAttribute('aria-label', 'Agar.io WebSocket URLs');
      panel.style.cssText = [
        'position:fixed',
        'bottom:10px',
        'left:10px',
        'z-index:2147483647',
        'width:min(560px,92vw)',
        'max-height:70vh',
        'overflow:auto',
        'background:rgba(17,17,17,.94)',
        'color:#fff',
        'border:1px solid rgba(255,255,255,.25)',
        'border-radius:8px',
        'box-shadow:0 8px 30px rgba(0,0,0,.35)',
        'padding:9px 11px',
        'font:12px/1.5 ui-monospace,SFMono-Regular,Consolas,monospace',
        'text-align:left',
      ].join(';');

      const header = document.createElement('div');
      header.style.cssText = 'display:flex;align-items:center;gap:6px;flex-wrap:wrap';

      titleEl = document.createElement('div');
      titleEl.textContent = 'WebSockets (0)';
      titleEl.style.cssText = 'font-weight:700;margin-right:auto';

      const copyOpenButton = makeButton('Copy OPEN', () => {
        const urls = [...new Set(
          [...entries.values()].filter((entry) => entry.status === 'OPEN').map((entry) => entry.url),
        )];
        if (urls.length === 0) {
          flashTitle('No OPEN URLs');
          return;
        }
        copyText(urls.join('\n'), 'OPEN URLs copied');
      });

      const clearButton = makeButton('Clear', () => {
        // Entries are only removed from the list. A CONNECTING socket that
        // later opens reports again and reappears. Already OPEN sockets
        // reappear on their next status change.
        entries.clear();
        render();
      });

      collapseButton = makeButton(collapsed ? 'Expand' : 'Collapse', () => {
        collapsed = !collapsed;
        if (listEl) listEl.style.display = collapsed ? 'none' : '';
        if (collapseButton) {
          collapseButton.textContent = collapsed ? 'Expand' : 'Collapse';
          collapseButton.setAttribute('aria-expanded', String(!collapsed));
        }
      });
      collapseButton.setAttribute('aria-expanded', String(!collapsed));

      const closeButton = makeButton('Close', () => {
        dismissed = true;
        panel?.remove();
        panel = null;
        listEl = null;
        titleEl = null;
        collapseButton = null;
        ensureReopenButton();
      });

      header.append(titleEl, copyOpenButton, clearButton, collapseButton, closeButton);

      listEl = document.createElement('div');
      listEl.style.marginTop = '4px';
      listEl.style.display = collapsed ? 'none' : '';

      panel.append(header, listEl);
      document.documentElement.appendChild(panel);
    } catch {
      // Monitoring UI must never break the page.
    }
  }

  function receive(rawEntry) {
    try {
      const entry = validateEntry(rawEntry);
      if (!entry) return;
      entries.delete(entry.id);
      entries.set(entry.id, entry);
      pruneEntries();
      render();
    } catch {
      // Monitoring must never break the page.
    }
  }

  function report(entry) {
    try {
      const snapshot = validateEntry({ ...entry });
      if (!snapshot) return;

      if (isTopFrame) {
        receive(snapshot);
        return;
      }

      pageWindow.top.postMessage(
        { __wsUrlViewer: true, entry: snapshot },
        pageWindow.location.origin,
      );
    } catch {
      // An inaccessible frame does not affect the socket.
    }
  }

  function isDescendantFrame(source) {
    try {
      if (!source || source === pageWindow) return false;
      let current = source;
      for (let depth = 0; depth < 20; depth += 1) {
        const parent = current.parent;
        if (parent === pageWindow) return true;
        if (!parent || parent === current) return false;
        current = parent;
      }
      return false;
    } catch {
      return false;
    }
  }

  if (isTopFrame) {
    pageWindow.addEventListener('message', (event) => {
      try {
        if (event.origin === pageWindow.location.origin
            && isDescendantFrame(event.source)
            && event.data?.__wsUrlViewer === true) {
          receive(event.data.entry);
        }
      } catch {
        // Ignore malformed frame messages.
      }
    });

    const startUi = () => {
      ensurePanel();
      render();
    };

    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', startUi, { once: true });
    } else {
      startUi();
    }

    setInterval(() => {
      try {
        if (dismissed) {
          ensureReopenButton();
        } else if (panel && !panel.isConnected) {
          panel = null;
          listEl = null;
          titleEl = null;
          collapseButton = null;
          ensurePanel();
          render();
        }
      } catch {
        // Monitoring UI must never break the page.
      }
    }, 1000);
  }

  function watchSocket(ws) {
    const entry = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2)}`,
      url: ws.url,
      status: 'CONNECTING',
      time: new Date().toLocaleTimeString(),
      hadError: false,
    };

    report(entry);

    ws.addEventListener('open', () => {
      entry.status = 'OPEN';
      entry.hadError = false;
      entry.time = new Date().toLocaleTimeString();
      report(entry);
    });
    ws.addEventListener('error', () => {
      entry.hadError = true;
      if (ws.readyState === OriginalWebSocket.OPEN) {
        entry.status = 'OPEN';
      } else if (ws.readyState === OriginalWebSocket.CONNECTING) {
        entry.status = 'CONNECTING';
      } else {
        entry.status = 'ERROR';
      }
      entry.time = new Date().toLocaleTimeString();
      report(entry);
    });

    ws.addEventListener('close', (event) => {
      entry.status = 'CLOSED';
      entry.code = event.code;
      entry.reason = typeof event.reason === 'string' ? event.reason.slice(0, 256) : '';
      entry.wasClean = event.wasClean === true;
      entry.time = new Date().toLocaleTimeString();
      report(entry);
    });
  }

  pageWindow.WebSocket = new Proxy(OriginalWebSocket, {
    construct(target, args, newTarget) {
      const socket = Reflect.construct(target, args, newTarget);
      try {
        watchSocket(socket);
      } catch {
        // Monitoring failure must not fail socket construction.
      }
      return socket;
    },
  });
})();
