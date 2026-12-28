// Helper condivisi della UI (core e estensioni): escape, colori, ANSI, toast, modal, API.
// Le traduzioni sono in i18n.js (UI.t e UI.fmt rimandano lì).
window.UI = (() => {
  // ---- UTILS ----
  function esc(t) {
    return String(t ?? '').replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;').replace(/'/g,'&#39;');
  }

  // Argomento stringa per un handler inline (onclick="Ext.code.fn(${js(x)})"): esc() da solo
  // non basta, il browser decodifica &#39; in ' prima di eseguire il JS
  function js(v) {
    return esc(JSON.stringify(String(v ?? '')));
  }

  // Colore sicuro da usare in style="" (i valori arrivano da config importabili)
  function cssColor(c) {
    return /^#[0-9a-f]{3,8}$/i.test(c || '') ? c : '#6b7280';
  }

  // Colore di un'estensione: quello del manifest, a meno che il tema attivo non definisca --ext-<code>
  function extColor(code, c) {
    return /^[a-z0-9][a-z0-9-]{0,39}$/.test(code || '') ? `var(--ext-${code}, ${cssColor(c)})` : cssColor(c);
  }

  // ---- ANSI → HTML ----
  // Stato dei colori che continua tra un pezzo di output e il successivo (state.pending:
  // sequenza di escape spezzata a fine pezzo). Solo le sequenze SGR (…m) cambiano lo stile;
  // le altre (cursore, cancella riga, titoli OSC) vengono tolte senza toccare il testo.
  const ANSI_COLORS = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'];
  const ansiState = () => ({ fg: null, bg: null, bold: false, dim: false, italic: false, underline: false, pending: '' });

  // colore della palette a 256 (38;5;n): 0-15 come classi, il resto come rgb
  function color256(n) {
    if (n < 8) return { cls: ANSI_COLORS[n] };
    if (n < 16) return { cls: 'bright-' + ANSI_COLORS[n - 8] };
    if (n >= 232) { const v = 8 + (n - 232) * 10; return { rgb: `rgb(${v},${v},${v})` }; }
    const k = n - 16, f = x => (x ? 55 + x * 40 : 0);
    return { rgb: `rgb(${f(Math.floor(k / 36))},${f(Math.floor(k / 6) % 6)},${f(k % 6)})` };
  }

  function applySgr(st, params) {
    const codes = params === '' ? [0] : params.split(';').map(x => (x === '' ? 0 : Number(x)));
    for (let i = 0; i < codes.length; i++) {
      const c = codes[i];
      if (c === 0) Object.assign(st, { fg: null, bg: null, bold: false, dim: false, italic: false, underline: false });
      else if (c === 1) st.bold = true;
      else if (c === 2) st.dim = true;
      else if (c === 3) st.italic = true;
      else if (c === 4) st.underline = true;
      else if (c === 22) st.bold = st.dim = false;
      else if (c === 23) st.italic = false;
      else if (c === 24) st.underline = false;
      else if (c >= 30 && c <= 37) st.fg = { cls: ANSI_COLORS[c - 30] };
      else if (c >= 90 && c <= 97) st.fg = { cls: 'bright-' + ANSI_COLORS[c - 90] };
      else if (c === 39) st.fg = null;
      else if (c >= 40 && c <= 47) st.bg = { cls: ANSI_COLORS[c - 40] };
      else if (c >= 100 && c <= 107) st.bg = { cls: ANSI_COLORS[c - 100] };
      else if (c === 49) st.bg = null;
      else if (c === 38 || c === 48) { // colori estesi: 5;n oppure 2;r;g;b
        let col = null;
        if (codes[i + 1] === 5) { col = color256(codes[i + 2] ?? 0); i += 2; }
        else if (codes[i + 1] === 2) { col = { rgb: `rgb(${codes[i + 2] ?? 0},${codes[i + 3] ?? 0},${codes[i + 4] ?? 0})` }; i += 4; }
        if (c === 38) st.fg = col; else st.bg = col;
      }
    }
  }

  // Apertura e chiusura dello <span> dello stile attuale ('' se testo semplice)
  function styleTags(st) {
    const cls = [], css = [];
    if (st.bold) cls.push('ansi-bold');
    if (st.dim) cls.push('ansi-dim');
    if (st.italic) cls.push('ansi-italic');
    if (st.underline) cls.push('ansi-underline');
    if (st.fg?.cls) cls.push('ansi-' + st.fg.cls); else if (st.fg?.rgb) css.push(`color:${st.fg.rgb}`);
    if (st.bg?.cls) cls.push('ansi-bg-' + st.bg.cls); else if (st.bg?.rgb) css.push(`background:${st.bg.rgb}`);
    if (!cls.length && !css.length) return ['', ''];
    return [`<span${cls.length ? ` class="${cls.join(' ')}"` : ''}${css.length ? ` style="${css.join(';')}"` : ''}>`, '</span>'];
  }
  const escText = text => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

  // Indirizzi http/https nel testo (senza colori): [inizio, fine, url]; la punteggiatura finale
  // ("…su http://localhost:5001/." o tra parentesi) resta fuori
  const URL_RE = /\bhttps?:\/\/[^\s<>"'`\u0000-\u001f]+/g;
  function findUrls(text) {
    const out = [];
    let m;
    URL_RE.lastIndex = 0;
    while ((m = URL_RE.exec(text))) {
      let url = m[0];
      const balanced = u => (u.match(/\(/g) || []).length >= (u.match(/\)/g) || []).length;
      while (/[.,;:!?'")\]}>]$/.test(url) && !(url.endsWith(')') && balanced(url))) url = url.slice(0, -1);
      if (/^https?:\/\/[^/\s]+/.test(url)) out.push([m.index, m.index + url.length, url]);
    }
    return out;
  }

  // ansiToHtml(text) per un testo isolato; ansiToHtml(text, state) per un flusso a pezzi.
  // Gli indirizzi http/https diventano link (nuova tab), anche quando sono colorati a pezzi
  // (es. "http://localhost:" normale e la porta in grassetto)
  function ansiToHtml(input, state = ansiState()) {
    const text = state.pending + String(input ?? '');
    state.pending = '';
    // CSI (ESC [ … lettera), OSC (ESC ] … BEL/ST), altri ESC di due caratteri
    const re = /\x1b(?:\[([0-9;?]*)([ -\/]*)([@-~])|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])/g;
    const parts = []; // [testo, [apertura, chiusura] dello stile], in ordine
    let last = 0, m;
    while ((m = re.exec(text))) {
      if (m.index > last) parts.push([text.slice(last, m.index), styleTags(state)]);
      if (m[3] === 'm' && !m[2]) applySgr(state, (m[1] || '').replace(/^\?/, ''));
      last = re.lastIndex;
    }
    let rest = text.slice(last);
    // sequenza incompleta alla fine: si completa con il prossimo pezzo
    const cut = rest.lastIndexOf('\x1b');
    if (cut !== -1 && /^\x1b(\[[0-9;?]*[ -\/]*|\][^\x07]*)?$/.test(rest.slice(cut))) { state.pending = rest.slice(cut); rest = rest.slice(0, cut); }
    rest = rest.replace(/\x1b/g, '');
    if (rest) parts.push([rest, styleTags(state)]);
    const urls = findUrls(parts.map(p => p[0]).join(''));
    let out = '', pos = 0;
    for (const [chunk, [open, close]] of parts) {
      const end = pos + chunk.length;
      const slice = (from, to) => escText(chunk.slice(from - pos, to - pos));
      let i = pos, html = '';
      for (const [a, b, url] of urls) {
        if (b <= i || a >= end) continue;
        const from = Math.max(a, i), to = Math.min(b, end);
        html += `${slice(i, from)}<a class="ansi-link" href="${escText(url)}" target="_blank" rel="noopener noreferrer">${slice(from, to)}</a>`;
        i = to;
      }
      html += slice(i, end);
      if (html) out += open + html + close;
      pos = end;
    }
    return out;
  }

  // ---- TOAST ----
  function toast(msg, type='info') {
    const el = document.createElement('div');
    el.className = `toast ${type}`;
    el.textContent = msg;
    document.getElementById('toasts').appendChild(el);
    requestAnimationFrame(() => el.classList.add('show'));
    setTimeout(() => { el.classList.remove('show'); setTimeout(() => el.remove(), 300); }, 3000);
  }

  // ---- MODAL ----
  // Due tipi: quelli del core (export, import, estensioni, vault…) coprono tutta l'app; quelli di
  // un'estensione (opts.owner, dato da ctx.ui.openModal) coprono solo l'area della sezione mostrata,
  // così tab e sidebar restano cliccabili. Il dialog è uno solo (gli id modal, modalBody… restano):
  // cambiando sezione quello dell'estensione si mette da parte, con il suo contenuto, e torna al
  // ritorno; un modale del core lo copre e alla chiusura lo restituisce.
  // L'evento ui:modal ({ open, ext, scope }) segnala apertura e chiusura, non gli spostamenti.
  let modalScope = null;   // sezione mostrata (codice dell'estensione), da setModalScope
  let shownModal = null;   // { scope, owner } del dialog aperto; scope null = del core
  const parkedModals = new Map(); // sezione → { owner, cls, title, body, footer } (frammenti)
  const modalEls = () => ({
    overlay: document.getElementById('modalOverlay'), modal: document.getElementById('modal'),
    title: document.getElementById('modalTitle'), body: document.getElementById('modalBody'), footer: document.getElementById('modalFooter'),
  });
  const modalEvent = (open, m) => document.dispatchEvent(new CustomEvent('ui:modal', { detail: { open, ext: m?.owner ?? null, scope: m?.scope ?? null } }));
  // Mette l'overlay sopra la sezione (dentro .main) o sopra tutta l'app
  function placeOverlay(scoped) {
    const { overlay } = modalEls();
    const host = scoped ? document.querySelector('.main') || document.body : document.body;
    if (overlay.parentElement !== host) host.appendChild(overlay);
    overlay.classList.toggle('modal-overlay-scoped', !!scoped && host !== document.body);
  }
  const moveChildren = (from, to) => { while (from.firstChild) to.appendChild(from.firstChild); return to; };
  // Il dialog dell'estensione aperto va da parte (nodi spostati: valori e ascoltatori restano)
  function parkShown() {
    if (!shownModal || shownModal.scope === null) return;
    const el = modalEls();
    parkedModals.set(shownModal.scope, {
      owner: shownModal.owner, cls: el.modal.className, title: el.title.textContent,
      body: moveChildren(el.body, document.createDocumentFragment()), footer: moveChildren(el.footer, document.createDocumentFragment()),
    });
    el.overlay.classList.remove('open');
    shownModal = null;
  }
  // Riprende il dialog messo da parte della sezione mostrata, se c'è e nessun altro è aperto
  function restoreParked() {
    const saved = modalScope !== null && !shownModal && parkedModals.get(modalScope);
    if (!saved) return;
    parkedModals.delete(modalScope);
    const el = modalEls();
    el.modal.className = saved.cls;
    el.title.textContent = saved.title;
    el.body.replaceChildren(saved.body);
    el.footer.replaceChildren(saved.footer);
    placeOverlay(true);
    el.overlay.classList.add('open');
    shownModal = { scope: modalScope, owner: saved.owner };
  }
  function openModal(title, bodyHtml, footerHtml, opts = {}) {
    const owner = opts.owner ?? null;
    const scope = owner === null ? null : modalScope;
    if (scope !== null && shownModal?.scope === null) {
      // un modale del core è aperto: questo aspetta dietro, nella sua sezione
      const tpl = document.createElement('template');
      const frag = html => { tpl.innerHTML = html; return tpl.content.cloneNode(true); };
      const prev = parkedModals.get(scope);
      parkedModals.set(scope, { owner, cls: 'modal', title, body: frag(bodyHtml), footer: frag(footerHtml) });
      if (prev) modalEvent(false, { owner: prev.owner, scope });
      return;
    }
    if (scope === null) parkShown(); // il core copre quello dell'estensione, che poi torna
    else if (parkedModals.has(scope)) { const prev = parkedModals.get(scope); parkedModals.delete(scope); modalEvent(false, { owner: prev.owner, scope }); }
    const el = modalEls();
    el.modal.className = 'modal'; // classi extra (es. modal-wide) solo per il dialog che le aggiunge
    el.title.textContent = title;
    el.body.innerHTML = bodyHtml;
    el.footer.innerHTML = footerHtml;
    placeOverlay(scope !== null);
    el.overlay.classList.add('open');
    shownModal = { scope, owner };
    modalEvent(true, shownModal);
  }
  // Senza opts (UI.closeModal(), pulsanti ✕ e Annulla): chiude il dialog visibile.
  // Con opts.owner (ctx.ui.closeModal): solo quello dell'estensione, anche se messo da parte
  function closeModal(opts = {}) {
    const owner = opts.owner ?? null;
    if (owner !== null && shownModal?.owner !== owner) {
      for (const [scope, saved] of parkedModals) {
        if (saved.owner !== owner) continue;
        parkedModals.delete(scope);
        modalEvent(false, { owner, scope });
        return;
      }
      return;
    }
    const closed = shownModal;
    modalEls().overlay.classList.remove('open');
    shownModal = null;
    modalEvent(false, closed);
    restoreParked();
  }
  // Sezione mostrata (shell): il dialog dell'estensione lasciata va da parte, quello di questa torna
  function setModalScope(code) {
    if (code === modalScope) return;
    if (shownModal && shownModal.scope !== null) parkShown();
    modalScope = code ?? null;
    restoreParked();
  }
  // Funzioni del dialog per un'estensione (ctx.ui): aprono nell'area della sezione mostrata
  const modalFor = owner => ({
    openModal: (title, bodyHtml, footerHtml) => openModal(title, bodyHtml, footerHtml, { owner }),
    closeModal: () => closeModal({ owner }),
  });

  // Aggiornamento di un contenitore che si ridisegna da solo (polling, blur, change): niente se
  // l'HTML è lo stesso dell'ultima volta; rimandato a dopo il clic se il mouse è premuto dentro il
  // contenitore, perché sostituire il pulsante fra mousedown e click farebbe perdere il clic
  let pressed = null;
  const deferred = new Map();
  document.addEventListener('pointerdown', e => { pressed = e.target; }, true);
  const release = () => {
    pressed = null;
    // dopo i gestori del click (stesso task di pointerup)
    setTimeout(() => { for (const [el, html] of [...deferred]) { deferred.delete(el); patch(el, html); } }, 0);
  };
  document.addEventListener('pointerup', release, true);
  document.addEventListener('pointercancel', release, true);
  // Attesa dopo un clic: le richieste al server (/api/…) partite entro poco da un clic su un
  // pulsante lo mettono in attesa (spinner, niente altri clic) e il cursore in "occupato" fino
  // alla risposta. Senza questo un'azione lenta (clone git, master password, connessione a un
  // database) sembra un clic andato a vuoto, e i clic ripetuti vengono ignorati dall'azione in corso.
  const CLICK_WINDOW_MS = 400;  // richieste considerate partite dal clic
  const BUSY_DELAY_MS = 150;    // le risposte rapide non fanno lampeggiare nulla
  let lastClick = null;
  const busyCount = new Map();  // elemento → richieste in corso
  let pendingTotal = 0;
  document.addEventListener('click', e => {
    const el = e.target?.closest?.('button, .btn, .pill, .sb-item, .ctx-item, [role="button"], a[onclick]');
    lastClick = el ? { el, at: Date.now() } : null;
  }, true);
  function busyStart(el) {
    busyCount.set(el, (busyCount.get(el) || 0) + 1);
    pendingTotal++;
    setTimeout(() => {
      if (busyCount.get(el)) el.classList.add('ui-busy');
      if (pendingTotal) document.body.classList.add('ui-loading');
    }, BUSY_DELAY_MS);
  }
  function busyEnd(el) {
    const n = (busyCount.get(el) || 1) - 1;
    if (n) busyCount.set(el, n); else { busyCount.delete(el); el.classList.remove('ui-busy'); }
    if (--pendingTotal <= 0) { pendingTotal = 0; document.body.classList.remove('ui-loading'); }
  }
  if (typeof window.fetch === 'function') {
    const nativeFetch = window.fetch.bind(window);
    window.fetch = (input, init) => {
      const url = typeof input === 'string' ? input : input?.url || '';
      const api = /^\/api\//.test(url) || url.startsWith(`${location.origin}/api/`);
      const el = api && lastClick && Date.now() - lastClick.at < CLICK_WINDOW_MS ? lastClick.el : null;
      if (!el) return nativeFetch(input, init);
      busyStart(el);
      const p = nativeFetch(input, init);
      // fine dell'attesa all'arrivo della risposta (le risposte in streaming hanno la loro UI)
      p.then(() => busyEnd(el), () => busyEnd(el));
      return p;
    };
  }

  let normalizer = null; // <template>: HTML serializzato come lo fa il browser (creato al primo uso)
  function patch(el, html) {
    if (!el) return;
    html = html ?? '';
    if (pressed && el.contains(pressed)) { deferred.set(el, html); return; }
    deferred.delete(el);
    normalizer ??= document.createElement('template');
    normalizer.innerHTML = html;
    if (normalizer.innerHTML === el.innerHTML) return;
    el.innerHTML = html;
  }

  // Client JSON per un prefisso di API (es. '/api/ext/git'); gli errori diventano Error con il messaggio del server
  function apiClient(base = '') {
    const parse = async r => {
      const text = await r.text();
      let data = null;
      try { data = text ? JSON.parse(text) : null; } catch {}
      // messaggio tradotto dal codice dell'errore; status, code e corpo restano sull'Error
      if (!r.ok) throw Object.assign(new Error(I18n.errorText(data, text || `HTTP ${r.status}`)), { status: r.status, code: data?.code, data });
      return data;
    };
    const send = (method, p, body) => fetch(base + p, {
      method,
      headers: body !== undefined ? { 'Content-Type': 'application/json' } : {},
      body: body !== undefined ? JSON.stringify(body) : undefined,
    }).then(parse);
    return {
      get: p => send('GET', p),
      post: (p, b = {}) => send('POST', p, b),
      put: (p, b = {}) => send('PUT', p, b),
      del: p => send('DELETE', p),
      url: p => base + p,
    };
  }

  // Tempo trascorso da una data ISO, nella lingua attiva ("42 s", "5 min 3 s", "2 h 10 min")
  function formatUptime(startedAt) {
    if (!startedAt) return '—';
    return I18n.fmt.duration((Date.now() - new Date(startedAt)) / 1000);
  }

  // Gli elementi con data-uptime="<ISO>" si aggiornano da soli ogni secondo
  setInterval(() => {
    document.querySelectorAll('[data-uptime]').forEach(el => { el.textContent = formatUptime(el.dataset.uptime); });
  }, 1000);

  // Avviso per uno strumento esterno mancante; recheck è l'handler inline del pulsante (es. "Ext.pm2.recheck()")
  function toolNotice(message, installCmd, recheck) {
    return `<div class="tool-notice">
      <span>${icon('triangle-alert')} ${esc(message)}</span>
      ${installCmd ? `<code>${esc(installCmd)}</code>` : ''}
      ${recheck ? `<button class="btn btn-ghost btn-sm" onclick="${esc(recheck)}">${esc(I18n.t('core.tools.recheck'))}</button>` : ''}
    </div>`;
  }

  // Menu contestuale alle coordinate x,y. items: [{ label, icon?, action, danger?, disabled? } | 'separator']
  let menuEl = null;
  function closeContextMenu() { menuEl?.remove(); menuEl = null; }
  function contextMenu(x, y, items) {
    closeContextMenu();
    menuEl = document.createElement('div');
    menuEl.className = 'ctx-menu';
    menuEl.setAttribute('role', 'menu');
    for (const it of items) {
      if (it === 'separator') { menuEl.appendChild(Object.assign(document.createElement('div'), { className: 'ctx-sep' })); continue; }
      const b = document.createElement('button');
      b.className = 'ctx-item' + (it.danger ? ' danger' : '');
      b.disabled = !!it.disabled;
      b.setAttribute('role', 'menuitem');
      b.innerHTML = `<span class="ctx-icon">${it.icon ? iconOrText(it.icon) : ''}</span>${esc(it.label)}`;
      b.addEventListener('click', () => { closeContextMenu(); it.action(); });
      menuEl.appendChild(b);
    }
    document.body.appendChild(menuEl);
    // dentro la finestra
    const r = menuEl.getBoundingClientRect();
    menuEl.style.left = Math.min(x, window.innerWidth - r.width - 8) + 'px';
    menuEl.style.top = Math.min(y, window.innerHeight - r.height - 8) + 'px';
    menuEl.querySelector('.ctx-item:not(:disabled)')?.focus();
  }
  document.addEventListener('mousedown', e => { if (menuEl && !menuEl.contains(e.target)) closeContextMenu(); });
  document.addEventListener('keydown', e => { if (e.key === 'Escape') closeContextMenu(); });
  window.addEventListener('blur', closeContextMenu);

  // ---- icone (Lucide, https://lucide.dev, ISC): sprite del core in /core/vendor/lucide ----
  // icon('database') → <svg> che prende il colore e la dimensione del testo intorno.
  // Nell'HTML statico (o generato) basta <i data-icon="database"></i>: viene riempito da solo.
  // Le icone delle estensioni nel manifest possono essere un nome Lucide o, come prima, un'emoji.
  const ICON_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
  const SPRITE = '/core/vendor/lucide/sprite.svg';
  const isIconName = v => typeof v === 'string' && ICON_RE.test(v);
  // I simboli usati vengono copiati una volta nella pagina (id "i-<nome>") e le icone li
  // richiamano con un riferimento locale: WebKit, con i riferimenti allo sprite esterno, a volte
  // perde le icone delle parti ridisegnate spesso (fino a ricaricare la pagina)
  let spriteDoc = null, spriteDefs = null;
  const wanted = new Set(), placed = new Set();
  function placeIcons() {
    if (!spriteDoc || !document.body) return;
    if (!spriteDefs) {
      const box = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      box.setAttribute('aria-hidden', 'true');
      box.style.cssText = 'position:absolute;width:0;height:0;overflow:hidden';
      spriteDefs = document.createElementNS('http://www.w3.org/2000/svg', 'defs');
      box.appendChild(spriteDefs);
      document.body.prepend(box);
    }
    for (const name of wanted) {
      if (placed.has(name)) continue;
      placed.add(name);
      const sym = spriteDoc.getElementById(name);
      if (!sym) continue;
      const copy = document.importNode(sym, true);
      copy.id = `i-${name}`;
      spriteDefs.appendChild(copy);
    }
  }
  if (typeof fetch === 'function' && typeof DOMParser === 'function') {
    fetch(SPRITE).then(r => (r.ok ? r.text() : Promise.reject(new Error(String(r.status))))).then(text => {
      spriteDoc = new DOMParser().parseFromString(text, 'image/svg+xml');
      if (document.body) placeIcons(); else document.addEventListener('DOMContentLoaded', placeIcons, { once: true });
    }).catch(() => {});
  }
  function icon(name, { cls = '', title = '' } = {}) {
    if (!isIconName(name)) return '';
    if (!placed.has(name)) { wanted.add(name); placeIcons(); }
    // Finché lo sprite non è caricato (o se non si carica) resta il riferimento esterno
    const ref = spriteDefs && spriteDoc.getElementById(name) ? `#i-${name}` : `${SPRITE}#${name}`;
    return `<svg class="i${cls ? ` ${esc(cls)}` : ''}" aria-hidden="${title ? 'false' : 'true'}"${title ? ` role="img" aria-label="${esc(title)}"` : ''} focusable="false"><use href="${ref}"/></svg>`;
  }
  // Contenuto di un badge: testo, oppure { icon, text } (icona Lucide prima del testo)
  function badgeHtml(value) {
    if (value === null || value === undefined || value === '') return '';
    if (typeof value === 'object') return `${value.icon ? icon(value.icon) : ''}${value.text != null && value.text !== '' ? `<span>${esc(String(value.text))}</span>` : ''}`;
    return esc(String(value));
  }
  // Icona del manifest: nome Lucide → svg, altrimenti il testo (emoji) escapato
  const iconOrText = (v, fallback = 'box') => (isIconName(v) ? icon(v) : v ? esc(v) : icon(fallback));
  function hydrateIcons(root) {
    const list = root.matches?.('i[data-icon]') ? [root] : root.querySelectorAll ? root.querySelectorAll('i[data-icon]') : [];
    for (const el of list) {
      const name = el.dataset.icon;
      if (el.dataset.iconDone === name) continue;
      el.dataset.iconDone = name;
      el.innerHTML = icon(name);
      el.classList.add('i-wrap');
    }
  }
  hydrateIcons(document);
  if (typeof MutationObserver === 'function' && document.documentElement) new MutationObserver(records => {
    for (const r of records) {
      if (r.type === 'attributes') { hydrateIcons(r.target); continue; }
      for (const n of r.addedNodes) if (n.nodeType === 1) hydrateIcons(n);
    }
  }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-icon'] });

  // click fuori dal modal lo chiude
  document.getElementById('modalOverlay').addEventListener('click', e => { if (e.target === e.currentTarget) closeModal(); });

  return { t: I18n.t, fmt: I18n.fmt, errorText: I18n.errorText, esc, js, cssColor, extColor, ansiToHtml, ansiState, toast, openModal, closeModal, setModalScope, modalFor, patch, apiClient, formatUptime, toolNotice, contextMenu, closeContextMenu, icon, iconOrText, isIconName, badgeHtml };
})();
