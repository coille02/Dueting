import { useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { postMessage, settings, watchGlossary } from './bridge'
import { decodeGlossary, parseGlossary, previewAliases, retainedTrust, summarizeGlossary,
  type AliasPreview } from './glossaryImport'
import builtins from '../../src/glossary.json'
import './glossary.css'

const initial = { custom: '', enabled: false, usePublic: true, share: false, allowedHints: '', trustedAliases: [] as string[] }
type Draft = typeof initial

function preview(custom: string, usePublic: boolean) {
  try {
    const base = usePublic ? builtins : []
    const data = summarizeGlossary(parseGlossary(custom), base)
    return { data: { ...data, pairs: previewAliases(data, base) } }
  } catch (err) {
    return { error: err instanceof Error ? err.message : '목록을 확인하세요.' }
  }
}

const pageSize = 6
const labels = { auto: '자동 교정', suggest: '제안만', blocked: '교정 제외', reference: '참고용', bundled: '기본 규칙' }

function AliasList({ pairs, trusted, onChange }: {
  pairs: AliasPreview[]; trusted: Set<string>; onChange(ids: string[]): void
}) {
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState('')
  const [page, setPage] = useState(0)
  const kind = (p: AliasPreview) => p.policy === 'eligible' ? (trusted.has(p.id) ? 'auto' : 'suggest') : p.policy
  const blocked = pairs.filter(p => p.policy === 'blocked').length
  const suggestions = pairs.filter(p => kind(p) === 'suggest').length
  const search = query.toLowerCase().trim()
  const matches = pairs.filter(p => (!filter || kind(p) === filter) && (!search || p.id.toLowerCase().includes(search)))
  const last = Math.max(0, Math.ceil(matches.length / pageSize) - 1)
  const start = Math.min(page, last) * pageSize
  function toggle(id: string, checked: boolean) {
    const next = new Set(trusted)
    if (checked) next.add(id)
    else next.delete(id)
    onChange([...next])
  }
  return <section id="aliasPreview" aria-label="표기 교정 미리보기">
    <b>표기 교정 미리보기</b>
    <small>확실한 발음에만 자동 교정을 켜세요. 문맥에 따라 원문을 유지할 수 있습니다.</small>
    {blocked > 0 && <small className="glossaryCaution" role="status">
      일반어·단위·발음 충돌 등으로 {blocked}개를 교정에서 제외합니다.</small>}
    {pairs.length > pageSize && <div className="inline">
      <input type="search" placeholder="표기 또는 발음 검색" aria-label="표기 또는 발음 검색"
        value={query} autoComplete="off" spellCheck={false} onChange={e => { setQuery(e.target.value); setPage(0) }} />
      <select aria-label="교정 방식 필터" value={filter} onChange={e => { setFilter(e.target.value); setPage(0) }}>
        <option value="">전체</option>
        {Object.entries(labels).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
      </select>
    </div>}
    <div className="aliasSummary" aria-live="polite">
      <span>제안만 {suggestions}개 · 자동 교정 {trusted.size}개</span>
      <span>{matches.length ? (start + 1) + '–' + Math.min(start + pageSize, matches.length) + ' / ' + matches.length : '검색 결과 없음'}</span>
      {last > 0 && <>
        <button className="small" disabled={!start} onClick={() => setPage(start / pageSize - 1)}>이전</button>
        <button className="small" disabled={start / pageSize >= last} onClick={() => setPage(start / pageSize + 1)}>다음</button>
      </>}
    </div>
    {matches.slice(start, start + pageSize).map(p => {
      const title = p.alias ? p.alias + ' → ' + p.term : p.term
      const mode = kind(p)
      return <div key={p.id} className="aliasRow" data-kind={mode}>
        <div>{title}{p.reason && <small>{p.reason}</small>}</div>
        {p.policy === 'eligible'
          ? <label><input type="checkbox" aria-label={title + ' 자동 교정'} checked={trusted.has(p.id)}
            onChange={e => toggle(p.id, e.target.checked)} />자동 교정</label>
          : <span>{labels[mode]}</span>}
      </div>
    })}
  </section>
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
  const { custom, enabled, usePublic, share, allowedHints } = current
  const { data, error } = useMemo(() => preview(custom, usePublic), [custom, usePublic])
  const trusted = useMemo(() => retainedTrust(data?.pairs ?? [], current.trustedAliases),
    [data, current.trustedAliases])

  useLayoutEffect(() => watchGlossary(event => {
    if (event.type === 'prefs' && event.opts) {
      const opts = event.opts as Record<string, unknown>
      const server = String(opts.baseURL || '')
      const changed = endpoint.current !== server
      endpoint.current = server
      // Unrelated preferences can update while a local draft is being edited.
      if (changed) setDraft(old => old && { ...old, share: false, allowedHints: '' })
      setSaved({
        custom: String(opts.customGlossary || ''), enabled: opts.localGlossary === true,
        usePublic: opts.publicGlossary !== false, share: Boolean(server) && opts.shareGlossary === true,
        allowedHints: opts.shareGlossary === true ? String(opts.allowedHints || '') : '',
        trustedAliases: Array.isArray(opts.trustedAliases) ? opts.trustedAliases : [],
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
    // Drop permissions for removed or conflicting pairs before a later import
    // can revive them. An unfinished, unparsable edit can't be saved.
    setDraft(old => ({ ...(old ?? saved), ...(data && { trustedAliases: [...trusted] }), ...change,
      ...(change.share === false && { allowedHints: '' }) }))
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

  const listed = new Set(data?.pairs.map(pair => pair.term))
  const selected = allowedHints.split('\n').map(t => t.trim()).filter(Boolean)
  const invalidSelection = share && (!selected.length || selected.some(term => !listed.has(term)))

  function save() {
    if (!draft || !data || invalidSelection || saving.current || (share && !endpoint.current)) return
    setPending(true)
    saving.current = true
    postMessage({ action: 'saveGlossary', custom: data.custom, enabled, usePublic, share, trustedAliases: [...trusted],
      ...(share ? { destination: endpoint.current, allowedHints: [...new Set(selected)].join('\n') } : {}) })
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
        <button className="small danger" disabled={!custom} onClick={() => update({ custom: '', share: false, trustedAliases: [] })}>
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
      {data && data.pairs.length > 0 && <AliasList key={String(data.pairs.length > pageSize)}
        pairs={data.pairs} trusted={trusted} onChange={trustedAliases => update({ trustedAliases, share: false })} />}
      <label><input id="shareGlossary" type="checkbox" checked={share} disabled={!endpoint.current}
        onChange={e => update({ share: e.target.checked })} />AI 대조 시 허용한 표기만 참고 용어로 전송</label>
      {share && <>
        <label htmlFor="allowedHints">허용할 표기 · 한 줄에 하나씩, 대소문자 구분</label>
        <textarea id="allowedHints" rows={3} value={allowedHints} spellCheck={false} autoComplete="off"
          autoCorrect="off" autoCapitalize="none" placeholder={'DemoPay\nKubernetes'}
          onChange={e => update({ allowedHints: e.target.value })} />
        {invalidSelection && <small className="glossaryCaution">목록에 있는 표기를 정확히 입력하세요.</small>}
        <small>대조할 구간에서 찾은 표기만 추가합니다. 전사 본문과 직접 입력한 AI 참고 용어에는 이 제한이 적용되지 않습니다.</small>
      </>}
      <small>{endpoint.current
        ? '전송 대상 ' + endpoint.current + ' · 발음과 분야는 제외합니다. 목록이나 자동 교정 선택을 바꾸면 공유가 해제됩니다.'
        : 'AI 대조에 사용하려면 아래에서 사내 API 주소를 설정하세요.'}</small>
      <div className="inline">
        <button id="saveGlossary" className="small primary" onClick={save} disabled={!data || !draft || invalidSelection}>
          {pending ? '저장 중' : '용어집 저장'}</button>
        <button className="small" disabled={!draft} onClick={() => { setDraft(null); setFeedback('') }}>
          변경 취소</button>
      </div>
      <small id="glossaryFeedback" role="status" className={error ? 'glossaryCaution' : ''}>
        {error || feedback || (draft ? '저장한 뒤부터 적용됩니다.' : '')}</small>
    </fieldset>
  </details>
}
