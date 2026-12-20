import { useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { postMessage, settings, watchGlossary } from './bridge'
import { decodeGlossary, parseGlossary, summarizeGlossary } from './glossaryImport'
import builtins from '../../src/glossary.json'
import './glossary.css'

const initial = { custom: '', enabled: false, usePublic: true, share: false }
type Draft = typeof initial

function preview(custom: string, usePublic: boolean) {
  try {
    return { data: summarizeGlossary(parseGlossary(custom), usePublic ? builtins : []) }
  } catch (err) {
    return { error: err instanceof Error ? err.message : '목록을 확인하세요.' }
  }
}

export function Glossary() {
  const { busy } = useSyncExternalStore(settings.subscribe, settings.snapshot)
  const [saved, setSaved] = useState(initial)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [feedback, setFeedback] = useState('')
  const [pending, setPending] = useState(false)
  const [loading, setLoading] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  const endpoint = useRef('')
  const saving = useRef(false)
  const current = draft ?? saved
  const { custom, enabled, usePublic, share } = current
  const { data, error } = useMemo(() => preview(custom, usePublic), [custom, usePublic])

  useLayoutEffect(() => watchGlossary(event => {
    if (event.type === 'prefs' && event.opts) {
      const opts = event.opts as Record<string, unknown>
      const server = String(opts.baseURL || '')
      const changed = endpoint.current !== server
      endpoint.current = server
      // Unrelated preferences can update while a local draft is being edited.
      if (changed) setDraft(old => old && { ...old, share: false })
      setSaved({
        custom: String(opts.customGlossary || ''), enabled: opts.localGlossary === true,
        usePublic: opts.publicGlossary !== false, share: Boolean(server) && opts.shareGlossary === true,
      })
    } else if (event.type === 'glossarySaved') {
      saving.current = false
      setPending(false)
      setDraft(null)
      setFeedback('이 Mac에 용어집을 저장했습니다.')
    } else if (saving.current && (event.type === 'error' || event.type === 'warning')) {
      saving.current = false
      setPending(false)
      setFeedback('저장 여부를 확인할 수 없습니다. 입력과 연결 설정을 확인하세요.')
    }
  }), [])

  function update(change: Partial<Draft>) {
    setDraft(old => ({ ...(old ?? saved), ...change }))
    setFeedback('')
  }

  async function load(input: HTMLInputElement) {
    const chosen = input.files?.[0]
    input.value = ''
    if (!chosen || !data) return
    setLoading(true)
    try {
      const rows = parseGlossary(await decodeGlossary(chosen))
      if (!rows.length) throw Error('불러올 용어가 없습니다.')
      const merged = summarizeGlossary([...data.items, ...rows])
      update({ custom: merged.custom, share: false })
      setFeedback('파일을 합쳤습니다. 중복 ' + merged.merged + '건을 정리했습니다. 저장 전에 확인하세요.')
    } catch (err) {
      setFeedback(err instanceof Error ? err.message : '파일을 다시 확인하세요.')
    } finally {
      setLoading(false)
    }
  }

  function save() {
    if (!draft || !data || saving.current || (share && !endpoint.current)) return
    setPending(true)
    saving.current = true
    postMessage({ action: 'saveGlossary', custom: data.custom, enabled, usePublic, share,
      ...(share ? { destination: endpoint.current } : {}) })
  }

  return <details id="localGlossaryPanel">
    <summary>로컬 용어집 · {saved.enabled ? '사용 중' : '끔'}{draft ? ' · 저장 전' : ''}</summary>
    <fieldset disabled={busy || pending || loading}>
      <label><input id="localGlossary" type="checkbox" checked={enabled}
        onChange={e => update({ enabled: e.target.checked })} />전사 직후 이 Mac에서 표기 교정</label>
      <small>모델 원문을 보존합니다. 같은 발음이 여러 표기에 해당하면 원문을 유지합니다.</small>
      <label><input id="publicGlossary" type="checkbox" checked={usePublic}
        onChange={e => update({ usePublic: e.target.checked, share: false })} />기본 금융·보안·인프라 용어 {builtins.length}개 포함</label>
      <div className="inline">
        <b>내 용어</b>
        <input id="glossaryFile" ref={file} hidden type="file" accept=".txt,.csv,.tsv"
          onChange={e => void load(e.currentTarget)} />
        <button id="addGlossaryFile" className="small" disabled={!data} onClick={() => file.current?.click()}>
          파일 합치기</button>
        <button className="small danger" disabled={!custom} onClick={() => update({ custom: '', share: false })}>
          내 목록 비우기</button>
      </div>
      <small>한 줄에 한 용어씩 붙여넣거나 UTF-8 TXT·CSV·TSV 파일을 합치세요. 최대 5,000행입니다.</small>
      <small>표의 첫 행은 term,aliases,domain 또는 용어,발음,분야입니다. 발음은 | 기호로 구분하세요.</small>
      <small>한글 발음이 등록된 영문 표기만 교정합니다. 발음이 없는 표기는 AI 참고용으로 쓸 수 있습니다.</small>
      <textarea id="customGlossary" aria-label="내 용어 목록" rows={4} spellCheck={false}
        autoComplete="off" autoCorrect="off" autoCapitalize="none" value={custom}
        placeholder={'term,aliases,domain\nDemoPay,데모페이|데모패이,결제'}
        onChange={e => update({ custom: e.target.value, share: false })} />
      {data && <small>저장할 목록 {data.items.length.toLocaleString('ko-KR')}행 · 중복 {data.merged}행 병합
        {data.items.length > 0 && ' · ' + data.items.slice(0, 3).map(r => r.term).join(', ')}</small>}
      {data && data.conflicts.length > 0 && <small className="glossaryCaution">
        표기가 겹치는 발음 {data.conflicts.length}개 · {data.conflicts.slice(0, 4).join(', ')}</small>}
      <label><input id="shareGlossary" type="checkbox" checked={share} disabled={!endpoint.current}
        onChange={e => update({ share: e.target.checked })} />AI 대조 시 회의에서 찾은 용어 표기도 전송</label>
      <small>{endpoint.current
        ? '전송 대상 ' + endpoint.current + ' · 발음과 분야는 제외합니다. 내 목록을 수정하면 이 선택이 해제됩니다.'
        : 'AI 대조에 사용하려면 아래에서 사내 API 주소를 설정하세요.'}</small>
      <div className="inline">
        <button id="saveGlossary" className="small primary" onClick={save} disabled={!data || !draft}>
          {pending ? '저장 중' : '용어집 저장'}</button>
        <button className="small" disabled={!draft} onClick={() => { setDraft(null); setFeedback('') }}>
          변경 취소</button>
      </div>
      <small id="glossaryFeedback" role="status" className={error ? 'glossaryCaution' : ''}>
        {error || feedback || (draft ? '저장한 뒤부터 적용됩니다.' : '')}</small>
    </fieldset>
  </details>
}
