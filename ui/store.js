// «Добавить в Oxide» on Chrome Web Store extension pages.
(() => {
  if (window.top !== window || location.hostname !== 'chromewebstore.google.com') return;
  const idNow = () => (location.pathname.match(/\/detail\/(?:[^/]+\/)?([a-p]{32})(?:\/|$)/) || [])[1];
  const button = document.createElement('button');
  let armed = null;
  const reset = () => { armed = null; button.textContent = 'Добавить в Oxide'; };
  button.style.cssText = 'position:fixed;right:24px;bottom:24px;z-index:2147483647;border:0;border-radius:999px;' +
    'padding:14px 22px;font:600 15px system-ui,sans-serif;color:#fff;background:#0a84ff;cursor:pointer;' +
    'box-shadow:0 8px 24px rgba(0,0,0,.3)';
  button.addEventListener('click', (event) => {
    const id = idNow();
    if (!event.isTrusted || !id) return;
    if (armed !== id) {
      armed = id;
      button.textContent = 'Точно установить? Нажмите ещё раз';
      setTimeout(reset, 4000);
      return;
    }
    reset();
    window.ipc.postMessage('store:' + id);
  });
  reset();
  // The store switches pages without reloading, so the address is checked regularly.
  setInterval(() => {
    if (!document.body) return;
    if (!idNow()) button.remove();
    else if (!button.isConnected) document.body.appendChild(button);
  }, 500);
})();
