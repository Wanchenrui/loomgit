const scope = self.registration.scope
const prefix = `loomgit-shell:${new URL(scope).pathname}:`
const cacheName = `${prefix}__LOOMGIT_ASSET_VERSION__`
const resolve = (file) => new URL(file, scope).href
const html = scope

self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const response = await fetch(resolve('offline-assets.json'), { cache: 'reload' })
    if (!response.ok) throw new Error('Could not load the offline asset list')
    const assets = await response.json()
    const cache = await caches.open(cacheName)
    await cache.addAll([...new Set(['./', 'manifest.webmanifest', 'icons/icon-192.png', 'icons/icon-512.png', ...assets])]
      .map((asset) => new Request(resolve(asset), { cache: 'reload' })))
    await self.skipWaiting()
  })())
})

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    const names = await caches.keys()
    await Promise.all(names.filter((name) => name.startsWith(prefix) && name !== cacheName).map((name) => caches.delete(name)))
    await self.clients.claim()
  })())
})

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET' || !event.request.url.startsWith(scope)) return
  event.respondWith((async () => {
    const cache = await caches.open(cacheName)
    if (event.request.mode !== 'navigate') return await cache.match(event.request.url) ?? fetch(event.request)
    try {
      const response = await fetch(event.request)
      if (!response.ok) return await cache.match(html) ?? response
      return response
    } catch {
      return await cache.match(html) ?? Response.error()
    }
  })())
})
