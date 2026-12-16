// For notifications only: it shows the page's system notifications with their buttons (the browser needs a service
// worker for those) and nothing else. It caches nothing and handles no requests, so the page loads and updates exactly
// as it would without it. A click (on a notification or one of its buttons) focuses the page that posted it (each
// page asked: "yours?") and tells it which.

self.addEventListener('install', () => self.skipWaiting());

const ask = (c, token) =>
  new Promise((done) => {
    const ch = new MessageChannel();
    const t = setTimeout(() => done(false), 500);
    ch.port1.onmessage = (e) => (clearTimeout(t), done(e.data === true));
    c.postMessage({ type: 'hl2trx-notify-yours', token }, [ch.port2]);
  });

self.addEventListener('notificationclick', (e) => {
  const n = e.notification;
  const data = n.data || {};
  n.close();
  e.waitUntil(
    (async () => {
      const all = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      let page = null;
      for (const c of all) if (await ask(c, data.token)) page = c;
      if (!page) {
        if (all[0]) await all[0].focus().catch(() => {});
        else await self.clients.openWindow('/');
        return;
      }
      await page.focus().catch(() => {});
      page.postMessage({ type: 'hl2trx-notify-click', token: data.token, id: data.id, action: e.action === '' ? -1 : Number(e.action) });
    })(),
  );
});
