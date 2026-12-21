import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import { start } from './bridge'
import '../../../ui/app.css'
import '../../../ui/publishing.css'
import './native.css'
import '../../../ui/speakers.css'
import '../../../ui/governance.css'
import './transcription.css'
import './comparison.css'

const root = createRoot(document.getElementById('app')!)
flushSync(() => root.render(<App />))

start().catch(() => {
  root.render(
    <main className="startup" role="alert">
      <h1>Dueting을 시작할 수 없습니다</h1>
      <p>앱과 연결하지 못했습니다. 설치한 Mac 앱에서 다시 열어 주세요.</p>
      <button className="primary" onClick={() => location.reload()}>다시 시도</button>
    </main>,
  )
})
