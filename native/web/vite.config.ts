import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'

const shared = fileURLToPath(new URL('../../ui/', import.meta.url))
const controller = 'virtual:dueting-controller'

// The original document editor, recording view and comparison controller are
// classic scripts with shared bindings. Bundle them in a single lexical scope,
// injecting Tauri and the native model configurations instead of WebKit.
export default defineConfig({
  base: './',
  build: { target: 'safari16.4', modulePreload: false },
  server: { host: '127.0.0.1', port: 5173, strictPort: true, fs: { allow: ['.', shared, fileURLToPath(new URL('../src/glossary.json', import.meta.url)), fileURLToPath(new URL('../src/glossary/policy.json', import.meta.url))] } },
  plugins: [{
    name: 'dueting-controller',
    resolveId(id) {
      if (id === controller) return '\0' + id
    },
    load(id) {
      if (id !== '\0' + controller) return
      const read = (name: string) => {
        const path = shared + name
        this.addWatchFile(path)
        return readFileSync(path, 'utf8')
      }
      const app = read('app.js').replaceAll('\r\n', '\n')
      const bindings = /^const native=window\.webkit\?\.messageHandlers\?\.native;\nconst qualities=.*;$/m
      // Fail during the build if the shared controller changes these integration
      // points. A different default could change the user's settings.
      const adaptations: [string | RegExp, string][] = [
        [bindings, ''],
        ['Dueting/Models', '앱 데이터 폴더의 Models'],
        ['hidden=write;', "hidden=!['prepare','transcribe','suggestSpeakers','compareStyles','minutesDraft','minutesRevise'].includes(job);"],
        // React owns the model selector even when a background job finishes.
        ['#language, #model, #glossary', '#language, #glossary'],
        ["['language','model','glossary','baseURL']", "['language','glossary','baseURL']"],
      ]
      const controllerSource = adaptations.reduce((source, [pattern, replacement]) => {
        const updated = source.replace(pattern, replacement)
        if (updated === source) throw new Error('Check ui/app.js platform binding ' + pattern)
        return updated
      }, app)
      return `export function mount(native, qualities, ModelList, archived) {
        ${read('documents.js')}
        ${read('minutes-review.js')}
        ${read('publishing.js')}
        ${read('speakers.js')}
        ${read('governance.js')}
        ${read('history.js')}
        ${read('comparison.js')}
        ${read('transcription.js')}
        ${controllerSource}
      }`
    },
  }],
})
