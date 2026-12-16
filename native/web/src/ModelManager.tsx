import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { postMessage, settings } from './bridge'
import { limit, validModel } from './settings'

export function ModelManager() {
  const { active, selected, busy, candidates, canQuery } =
    useSyncExternalStore(settings.subscribe, settings.snapshot)
  const [input, setInput] = useState('')
  const [feedback, setFeedback] = useState('')
  const [picked, setPicked] = useState('')
  const details = useRef<HTMLDetailsElement>(null)
  const available = (candidates || []).filter(id => !active.includes(id))
  const choice = available.includes(picked) ? picked : available[0] || ''
  const status = !canQuery ? '조회하려면 사내 API 주소와 키를 등록하세요.'
    : !candidates ? '목록에서 필요한 모델만 골라 추가합니다.'
    : !candidates.length ? '조회된 모델이 없습니다. ID를 직접 입력하세요.'
    : available.length ? `추가할 수 있는 모델 ${available.length}개`
    : '조회한 모델이 모두 목록에 있습니다.'

  useEffect(() => {
    if (!active.length && details.current) details.current.open = true
  }, [active])

  function add(id: string) {
    if (busy) return
    if (!validModel(id)) {
      setFeedback('영문이나 숫자로 시작해 200자 이내로 입력하세요. 기호는 . _ : / + @ - 를 쓸 수 있습니다.')
    } else if (active.includes(id)) {
      setFeedback('이미 목록에 있는 모델입니다.')
    } else if (active.length >= limit) {
      setFeedback('모델은 500개까지 등록할 수 있습니다. 기존 모델을 먼저 삭제하세요.')
    } else {
      setFeedback('')
      if (input.trim() === id) setInput('')
      postMessage({ action: 'modelAdd', value: id })
    }
  }

  return <>
    <div className="settingRow">
      <label htmlFor="model">대조 · 회의록 모델</label>
      <select id="model" value={selected} disabled={busy || !active.length} title={selected}
              onChange={event => {
                // The document-level listener handles the other settings.
                event.stopPropagation()
                postMessage({ action: 'opt', key: 'model', value: event.currentTarget.value })
              }}>
        {active.length ? active.map(id => <option key={id}>{id}</option>)
          : <option disabled value="">모델을 추가하세요</option>}
      </select>
    </div>
    <div id="modelManager">
      <details ref={details}>
        <summary>모델 목록 관리 <span id="modelCount">· {active.length}개</span></summary>
        <div className="inline">
          <button id="modelRemove" className="small danger" disabled={busy || !active.length}
                  onClick={() => postMessage({ action: 'modelRemove', value: selected })}>
            선택한 모델 삭제
          </button>
          <button id="modelReset" className="small" disabled={busy}
                  onClick={() => postMessage({ action: 'modelReset' })}>기본 목록 복원</button>
        </div>
        <small>목록을 변경해도 서버에는 영향이 없습니다.</small>
        <div className="inline">
          <input type="text" id="modelInput" aria-label="추가할 모델 ID" placeholder="모델 ID 직접 입력"
                 autoComplete="off" autoCapitalize="none" spellCheck={false} disabled={busy} value={input}
                 onChange={e => { setInput(e.target.value); setFeedback('') }}
                 onKeyDown={e => {
                   if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                     e.preventDefault()
                     add(input.trim())
                   }
                 }} />
          <button id="modelAdd" className="small primary" disabled={busy}
                  onClick={() => add(input.trim())}>추가</button>
        </div>
        <small id="modelFeedback" role="status">{feedback}</small>
        <div className="inline">
          <button className="small" id="modelsFetch" disabled={busy || !canQuery}
                  onClick={() => postMessage({ action: 'modelsFetch' })}>서버 목록 조회</button>
          <small id="modelStatus" role="status">{status}</small>
        </div>
        <div className="inline" id="modelResults" hidden={!available.length}>
          <select id="modelPicker" aria-label="서버에서 조회한 모델" disabled={busy}
                  value={choice} title={choice} onChange={e => setPicked(e.target.value)}>
            {available.map(id => <option key={id}>{id}</option>)}
          </select>
          <button id="modelPick" className="small primary" disabled={busy || !choice}
                  onClick={() => add(choice)}>선택 추가</button>
        </div>
      </details>
    </div>
  </>
}
