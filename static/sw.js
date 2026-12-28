const SHELL = 'app-shell-v4';
// Attribut présent dans la seule page de l'application (jamais dans la page de connexion).
const MARK = 'data-app-shell';
self.addEventListener('install', event => event.waitUntil((async () => {
  const cache = await caches.open(SHELL);
  const shell = await fetch('/',{cache:'no-store',redirect:'error'});
  if (!shell.ok || !(shell.headers.get('content-type') || '').includes('text/html')) throw new Error('Offline app shell unavailable');
  const html = await shell.clone().text();
  if (!html.includes(MARK)) throw new Error('Unexpected offline app shell');
  await cache.put('/',shell);
  for (const [path,type] of [['/offline.js','javascript'], ['/ui.js','javascript'], ['/ui.css','css'], ['/logo.png','image/'], ['/logo-petit.png','image/'], ['/manifest.json','json'], ['/polices/titre.woff2','font'], ['/polices/texte.woff2','font']]) {
    const response = await fetch(path,{cache:'no-store',redirect:'error'});
    if (!response.ok || !(response.headers.get('content-type') || '').includes(type)) throw new Error('Offline shell unavailable');
    await cache.put(path,response);
  }
  await self.skipWaiting();
})()));
self.addEventListener('activate', event => event.waitUntil((async () => {
  for (const name of await caches.keys()) if (name.startsWith('app-shell-') && name !== SHELL) await caches.delete(name);
  await self.clients.claim();
})()));
self.addEventListener('fetch', event => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || event.request.method !== 'GET' || url.pathname.startsWith('/api/')) return;
  if (event.request.mode === 'navigate') {
    event.respondWith((async () => {
      try {
        const response = await fetch(event.request,{cache:'no-store'});
        if (response.ok && !response.redirected && url.pathname === '/' && (response.headers.get('content-type') || '').includes('text/html')) {
          const html = await response.clone().text();
          if (html.includes(MARK)) {
            const cache = await caches.open(SHELL); await cache.put('/',response.clone());
          }
        }
        return response;
      } catch {
        return (await (await caches.open(SHELL)).match('/')) || Response.error();
      }
    })());
  } else if (['/offline.js','/ui.js','/ui.css','/logo.png','/logo-petit.png','/manifest.json','/polices/titre.woff2','/polices/texte.woff2'].includes(url.pathname)) {
    event.respondWith((async () => {
      try { return await fetch(event.request); }
      catch { return (await (await caches.open(SHELL)).match(url.pathname)) || Response.error(); }
    })());
  }
});
