// Picture-in-picture: a small button over any hovered video, and Ctrl+Shift+P for the main video.
(() => {
  if (window.__rbPip) return;
  window.__rbPip = true;
  if (!('requestPictureInPicture' in HTMLVideoElement.prototype)) return;

  let btn = null, current = null, hideTimer = 0;

  const toggle = v => {
    if (!v) return;
    try {
      if (document.pictureInPictureElement === v) { document.exitPictureInPicture(); return; }
      v.disablePictureInPicture = false;
      v.requestPictureInPicture().catch(() => {});
    } catch (e) {}
  };

  const build = () => {
    btn = document.createElement('button');
    btn.title = 'Картинка в картинке (Ctrl+Shift+P)';
    btn.style.cssText = 'all:initial;position:fixed;z-index:2147483647;display:none;width:34px;height:34px;' +
      'border-radius:10px;background:rgba(20,20,24,.78);cursor:pointer;box-shadow:0 4px 14px rgba(0,0,0,.4);' +
      'backdrop-filter:blur(8px);transition:transform .25s cubic-bezier(.34,1.56,.64,1)';
    btn.innerHTML = '<svg viewBox="0 0 24 24" width="18" height="18" style="display:block;margin:8px" fill="none" ' +
      'stroke="#fff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
      '<rect x="3" y="5" width="18" height="14" rx="3"/><rect x="12" y="11" width="7" height="5" rx="1.5" fill="#fff"/></svg>';
    btn.addEventListener('mouseenter', () => { btn.style.transform = 'scale(1.12)'; clearTimeout(hideTimer); });
    btn.addEventListener('mouseleave', () => { btn.style.transform = ''; });
    btn.addEventListener('click', e => { e.preventDefault(); e.stopPropagation(); toggle(current); });
    document.documentElement.appendChild(btn);
  };

  const place = v => {
    const r = v.getBoundingClientRect();
    if (r.width < 200 || r.height < 120) return;
    if (!btn) build();
    current = v;
    btn.style.left = Math.max(8, r.right - 46) + 'px';
    btn.style.top = Math.max(8, r.top + 10) + 'px';
    btn.style.display = 'block';
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { if (btn) btn.style.display = 'none'; }, 2600);
  };

  document.addEventListener('mousemove', e => {
    const v = document.elementsFromPoint(e.clientX, e.clientY).find(el => el.tagName === 'VIDEO');
    if (v) place(v);
  }, true);

  window.addEventListener('keydown', e => {
    if (!(e.ctrlKey && e.shiftKey) || e.key.toLowerCase() !== 'p') return;
    const vids = [...document.querySelectorAll('video')];
    const v = vids.find(x => !x.paused) || vids.sort((a, b) => b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight)[0];
    if (v) { e.preventDefault(); toggle(v); }
  }, true);
})();
