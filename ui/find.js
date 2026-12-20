// Find in page (Ctrl+F). Uses the CSS Custom Highlight API to mark every match.
(() => {
  if (window.__rbFind) return;
  let host = null, input = null, countEl = null;
  let ranges = [], idx = -1, isOpen = false, timer = 0;
  const hasHl = typeof Highlight !== 'undefined' && window.CSS && CSS.highlights;

  function clearHl() {
    if (hasHl) { CSS.highlights.delete('rb-find'); CSS.highlights.delete('rb-cur'); }
  }

  function ensureStyle() {
    if (document.getElementById('__rb_find_style')) return;
    const st = document.createElement('style');
    st.id = '__rb_find_style';
    st.textContent = '::highlight(rb-find){background-color:rgba(255,213,74,.55);color:inherit}' +
                     '::highlight(rb-cur){background-color:#ff9800;color:#000}';
    (document.head || document.documentElement).appendChild(st);
  }

  function build() {
    host = document.createElement('div');
    host.style.cssText = 'all:initial;position:fixed;top:12px;right:18px;z-index:2147483647;';
    const sh = host.attachShadow({ mode: 'closed' });
    sh.innerHTML =
      '<style>' +
      '.bar{display:flex;align-items:center;gap:6px;padding:6px 8px;border-radius:12px;font:13px system-ui,sans-serif;' +
      'background:#1c1c21;color:#ececef;box-shadow:0 8px 30px rgba(0,0,0,.35);border:1px solid rgba(255,255,255,.1)}' +
      '@media (prefers-color-scheme:light){.bar{background:#fff;color:#1b1b20;border-color:rgba(0,0,0,.12)}}' +
      'input{width:190px;height:28px;border:0;outline:0;border-radius:8px;padding:0 10px;font:inherit;color:inherit;' +
      'background:rgba(127,127,127,.18)}' +
      'input:focus{box-shadow:0 0 0 1.5px #8b7cf6}' +
      '.cnt{min-width:42px;text-align:center;font-size:12px;opacity:.65}' +
      'button{width:26px;height:26px;border:0;border-radius:7px;background:transparent;color:inherit;font-size:14px;cursor:pointer}' +
      'button:hover{background:rgba(127,127,127,.22)}' +
      '</style>' +
      '<div class="bar"><input placeholder="Найти на странице" spellcheck="false">' +
      '<span class="cnt"></span><button class="p" title="Назад">↑</button><button class="n" title="Дальше">↓</button>' +
      '<button class="x" title="Закрыть">×</button></div>';
    input = sh.querySelector('input');
    countEl = sh.querySelector('.cnt');
    sh.querySelector('.p').onclick = () => step(-1);
    sh.querySelector('.n').onclick = () => step(1);
    sh.querySelector('.x').onclick = close;
    input.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(() => run(input.value), 120); });
    input.addEventListener('keydown', e => {
      if (e.key === 'Enter') { e.preventDefault(); step(e.shiftKey ? -1 : 1); }
      else if (e.key === 'Escape') { e.preventDefault(); close(); }
    });
  }

  function run(q) {
    ranges = []; idx = -1; clearHl();
    if (q && hasHl) {
      const lq = q.toLowerCase();
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, {
        acceptNode: n => {
          const p = n.parentElement;
          if (!p || /^(SCRIPT|STYLE|NOSCRIPT|TEXTAREA)$/.test(p.tagName) || !n.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
          return NodeFilter.FILTER_ACCEPT;
        }
      });
      let node;
      while ((node = walker.nextNode()) && ranges.length < 3000) {
        const text = node.nodeValue.toLowerCase();
        let i = 0;
        while ((i = text.indexOf(lq, i)) > -1) {
          const r = new Range();
          r.setStart(node, i);
          r.setEnd(node, i + q.length);
          if (r.getClientRects().length) ranges.push(r);
          i += q.length;
        }
      }
      if (ranges.length) { CSS.highlights.set('rb-find', new Highlight(...ranges)); idx = 0; }
    }
    show();
  }

  function show() {
    if (!hasHl) { countEl.textContent = ''; return; }
    countEl.textContent = input.value ? (ranges.length ? (idx + 1) + '/' + ranges.length : '0/0') : '';
    if (idx >= 0) {
      CSS.highlights.set('rb-cur', new Highlight(ranges[idx]));
      const el = ranges[idx].startContainer.parentElement;
      if (el && el.scrollIntoView) el.scrollIntoView({ block: 'center', behavior: 'smooth' });
    } else if (hasHl) {
      CSS.highlights.delete('rb-cur');
    }
  }

  function step(d) {
    if (!hasHl) { if (input.value) window.find(input.value, false, d < 0, true); return; }
    if (!ranges.length) return;
    idx = (idx + d + ranges.length) % ranges.length;
    show();
  }

  function close() {
    isOpen = false; clearHl(); ranges = []; idx = -1;
    if (host) host.style.display = 'none';
  }

  function open() {
    ensureStyle();
    if (!host) build();
    if (!host.isConnected) document.documentElement.appendChild(host);
    host.style.display = '';
    isOpen = true;
    input.focus(); input.select();
    if (input.value) run(input.value);
  }

  window.__rbFind = () => { if (isOpen) { input.focus(); input.select(); } else open(); };
})();
