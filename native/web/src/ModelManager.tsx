import { useEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent } from 'react'
import { postMessage, settings } from './bridge'
import { limit, modelHint, searchModels, validModel } from './settings'

function ServerModels({ ids }: { ids: string[] }) {
  const { active, selected, busy } = useSyncExternalStore(settings.subscribe, settings.snapshot)
  const [query, setQuery] = useState('')
  const [picked, setPicked] = useState('')
  const matches = searchModels(ids, query)
  const choice = matches.includes(picked) ? picked : matches[0] || ''
  const registered = new Set(active)
  const full = !registered.has(choice) && active.length >= limit
  const current = choice === selected
  const hint = modelHint(choice)

  function apply() {
    const command = settings.chooseCandidate(choice)
    if (command) postMessage(command)
  }

  function onEnter(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.repeat && !e.nativeEvent.isComposing) {
      e.preventDefault()
      apply()
    }
  }

  return <div id="modelResults">
    <div className="inline">
      <input id="modelSearch" type="search" aria-label="서버 모델 검색" placeholder="모델 ID 검색"
             aria-controls="modelPicker" aria-describedby="modelMatches" autoComplete="off"
             autoCapitalize="none" spellCheck={false} disabled={busy} value={query}
             onChange={e => { setQuery(e.target.value); setPicked('') }} onKeyDown={onEnter} />
      <small id="modelMatches" role="status">{matches.length} / {ids.length}개</small>
    </div>
    <select id="modelPicker" aria-label="서버에서 조회한 모델" size={4} value={choice}
            disabled={busy || !choice} title={choice} hidden={!choice}
            onChange={e => setPicked(e.target.value)} onKeyDown={onEnter}>
      {matches.map(id => <option key={id} value={id}>
        {id === selected ? '사용 중' : registered.has(id) ? '등록됨' : '신규'} · {id}{modelHint(id) && ` (${modelHint(id)})`}
      </option>)}
    </select>
    {hint && <small role="status">이름에 {hint} 표시가 있습니다. 회의록 작성은 대화형 모델을 권장합니다.</small>}
    {!choice ? <small>일치하는 모델이 없습니다. 다른 검색어를 입력하세요.</small>
      : <div className="inline">
        <small>{full ? '등록 한도에 도달했습니다. 목록에서 모델을 먼저 삭제하세요.' : choice}</small>
        <button id="modelPick" className="small primary" disabled={busy || current || full}
                onClick={apply}>{current ? '사용 중' : registered.has(choice) ? '선택' : '추가하고 선택'}</button>
      </div>}
  </div>
}

export function ModelManager() {
  const { active, selected, busy, candidates, canQuery, minutesFallback } =
    useSyncExternalStore(settings.subscribe, settings.snapshot)
  const [input, setInput] = useState('')
  const [feedback, setFeedback] = useState('')
  const details = useRef<HTMLDetailsElement>(null)
  const status = !canQuery ? '조회하려면 사내 API 주소와 키를 등록하세요.'
    : !candidates ? '사내 API에서 사용 가능한 모델을 조회합니다.'
    : !candidates.length ? '조회된 모델이 없습니다. ID를 직접 입력하세요.'
    : '검색어는 이 Mac에서만 처리합니다.'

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
      <label className="inline">
        <input id="minutesFallback" type="checkbox" checked={minutesFallback}
               aria-describedby="minutesFallbackHint" disabled={busy || (!minutesFallback && (!canQuery || active.length < 2))}
               onChange={event => {
                 event.stopPropagation()
                 postMessage({ action: 'opt', key: 'minutesFallback', value: event.currentTarget.checked })
               }} />
        회의록 초안 작성 시 모델 자동 전환
      </label>
      <small id="minutesFallbackHint">재시도 후에도 시간 초과나 혼잡이 계속되면 같은 서버의 등록 모델에 실패한 구간만 보냅니다. 선택 모델 포함 최대 4개까지 시도하며 DeepSeek 사용 시 GLM을 우선합니다.</small>
      <div className="inline">
        <button className="small" id="modelsFetch" disabled={busy || !canQuery}
                onClick={() => postMessage({ action: 'modelsFetch' })}>
          {candidates ? '서버 목록 새로고침' : '서버 모델 조회'}
        </button>
        <small id="modelStatus" role="status">{status}</small>
      </div>
      {candidates && candidates.length > 0 && <ServerModels ids={candidates} />}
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
      </details>
    </div>
  </>
}
