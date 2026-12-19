import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import './updates.css'

const preference = 'dueting.checkUpdatesOnLaunch'

type Update =
  | { phase: 'idle' | 'checking' | 'current' | 'checkFailed' }
  | { phase: 'available' | 'downloading' | 'downloadFailed' | 'opened', tag: string }

function automaticCheck() {
  try {
    return localStorage.getItem(preference) === '1'
  } catch {
    return false
  }
}

export function Updates() {
  const [update, setUpdate] = useState<Update>({ phase: 'idle' })
  const [automatic, setAutomatic] = useState(automaticCheck)
  const [storageError, setStorageError] = useState(false)
  const [pageError, setPageError] = useState(false)
  const section = useRef<HTMLElement>(null)
  const reveal = useRef(false)
  const { phase } = update
  const tag = 'tag' in update ? update.tag : null
  const busy = phase === 'checking' || phase === 'downloading'

  function saveAutomatic(enabled: boolean) {
    try {
      localStorage.setItem(preference, enabled ? '1' : '0')
      setAutomatic(enabled)
      setStorageError(false)
    } catch {
      setStorageError(true)
    }
  }

  useLayoutEffect(() => {
    if (busy || !reveal.current) return
    reveal.current = false
    const panel = section.current
    if (panel?.closest('dialog[open]')) panel.scrollIntoView({ block: 'nearest' })
  }, [phase, busy])

  async function check(manual: boolean) {
    reveal.current = manual
    setUpdate({ phase: 'checking' })
    setPageError(false)
    try {
      const tag = await invoke<string | null>('check_update')
      setUpdate(tag ? { phase: 'available', tag } : { phase: 'current' })
    } catch {
      setUpdate({ phase: 'checkFailed' })
    }
  }

  useEffect(() => {
    if (automatic) void check(false)
  }, [])

  async function download(tag: string) {
    reveal.current = true
    setUpdate({ phase: 'downloading', tag })
    try {
      await invoke('download_update', { tag })
      setUpdate({ phase: 'opened', tag })
    } catch {
      setUpdate({ phase: 'downloadFailed', tag })
    }
  }

  async function openReleases() {
    setPageError(false)
    try {
      await invoke('open_releases')
    } catch {
      setPageError(true)
    }
  }

  return <section ref={section} id="updates" tabIndex={-1} aria-labelledby="updatesHeading" data-available={!!tag}>
    <div className="settingRow">
      <h3 id="updatesHeading"><span data-icon="down"></span>앱 업데이트</h3>
      <button className="small" onClick={openReleases}>릴리스 페이지 열기</button>
      <button className="small" disabled={busy} onClick={() => check(true)}>
        {phase === 'checking' ? '확인 중…' : '업데이트 확인'}
      </button>
    </div>
    <label className="inline">
      <input type="checkbox" checked={automatic} onChange={e => saveAutomatic(e.currentTarget.checked)} />
      앱을 시작할 때 자동으로 확인
    </label>
    <small>GitHub에서 미리보기 버전도 확인합니다. 녹음과 전사문은 보내지 않습니다.</small>
    {storageError && <small role="alert">자동 확인 설정을 저장하지 못했습니다.</small>}
    {pageError && <small role="alert">브라우저에서 릴리스 페이지를 열 수 없습니다.</small>}
    <div role="status">
      {phase === 'current' && <small>설치할 새 버전이 없습니다.</small>}
      {phase === 'checkFailed' && <small className="updateError">업데이트를 확인할 수 없습니다. 다시 시도하거나 릴리스 페이지를 열어 보세요.</small>}
      {tag && <div className="updateOffer">
        <div>
          <b>새 버전 {tag}</b>
          {phase === 'opened'
            ? <small>작업을 저장하고 Dueting을 종료한 뒤, 열린 DMG의 앱을 응용 프로그램 폴더에 복사해 교체하세요.</small>
            : <small>다운로드 후 SHA-256을 확인하고 설치용 DMG를 엽니다.</small>}
          {phase === 'downloadFailed' && <small className="updateError">설치 파일을 준비하지 못했습니다. 다시 시도하거나 릴리스 페이지를 확인하세요.</small>}
        </div>
        {phase !== 'opened' && <button className="small primary" disabled={busy} onClick={() => download(tag)}>
          {phase === 'downloading' ? '다운로드 및 확인 중…' : phase === 'downloadFailed' ? '다시 시도' : 'DMG 받기 및 열기'}
        </button>}
      </div>}
    </div>
  </section>
}
