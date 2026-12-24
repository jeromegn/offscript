// Nitro 2's worker entry points load these polyfills before creating the app.
import '#nitro-internal-pollyfills'
import { useNitroApp } from 'nitropack/runtime'

const app = useNitroApp()

export default {
  async fetch(request) {
    const url = new URL(request.url)
    const { method, headers } = request
    return app.localFetch(url.pathname + url.search, {
      host: url.host,
      protocol: url.protocol,
      method,
      headers,
      body: method === 'GET' || method === 'HEAD' ? undefined : await request.arrayBuffer(),
      redirect: 'manual'
    })
  }
}
