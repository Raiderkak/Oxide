
// Reports sound and video playback for the island in the title bar.
(() => {
  if (window.top !== window) return;
  let current = null;
  const report = () => {
    if (!current) return;
    const meta = navigator.mediaSession && navigator.mediaSession.metadata;
    const title = meta && meta.title ? [meta.title, meta.artist].filter(Boolean).join(' · ') : document.title;
    const state = current.ended ? 'x' : current.paused ? '0' : '1';
    window.ipc.postMessage('med:' + state + ':' + title.slice(0, 120));
  };
  for (const type of ['play', 'pause', 'ended']) {
    document.addEventListener(type, (e) => {
      const m = e.target;
      // Muted and very short clips are page decoration, not something to control.
      if (!(m instanceof HTMLMediaElement) || (type === 'play' && (m.muted || m.duration < 5))) return;
      if (type !== 'play' && m !== current) return;
      current = m;
      report();
    }, true);
  }
  window.__oxMedia = () => { if (current) current.paused ? current.play() : current.pause(); };
})();
