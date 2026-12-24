import { fileURLToPath } from 'node:url'

export default defineNuxtConfig({
  compatibilityDate: '2026-01-01',
  devtools: { enabled: false },
  // Leave Nuxt's standard Node deployment unchanged unless building for Fetch.
  nitro: process.env.OFFSCRIPT_FETCH === '1' ? {
    preset: 'base-worker',
    entry: fileURLToPath(new URL('./offscript.mjs', import.meta.url)),
    serveStatic: 'inline',
    minify: false,
    rollupConfig: { output: { format: 'esm' } }
  } : {}
})
