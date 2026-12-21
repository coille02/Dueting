import policy from '../../src/glossary/policy.json' with { type: 'json' }

export type Entry = { term: string; aliases: string[]; domain: string }

const LIMIT = 500_000
const key = (s: string) => s.normalize('NFC').toLowerCase().replace(/\s/g, '')
const sensitive = /:\/\/|www\.|\b[\w.+-]+@[\w.-]+|(?:\d[\s-]*){9}|(?:key|token|password|secret|암호|비밀번호)\s*[:=]|bearer\s+|(?:sk-|gh[pousr]_|github_pat_|AKIA)[\w-]{8,}/i

function fields(line: string, separator: string, row: number) {
  // Quotes may enclose individual cells. The on-disk format deliberately
  // excludes embedded tabs, quotes, commas and newlines in a single value.
  return line.split(separator).map(cell => {
    const v = cell.trim()
    if (!v.includes('"')) return v
    if (!/^"[^"]*"$/.test(v)) throw Error(row + '행의 따옴표나 구분자를 확인하세요.')
    return v.slice(1, -1).trim()
  })
}

export async function decodeGlossary(file: Blob) {
  if (file.size > 2_000_000) throw Error('2MB 이하 파일을 선택하세요.')
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
  } catch {
    throw Error('파일을 읽지 못했습니다. UTF-8로 저장한 파일을 선택하세요.')
  }
}

export function parseGlossary(text: string): Entry[] {
  // Store the same Hangul composition the conflict preview matched.
  const lines = text.normalize('NFC').replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').split('\n')
  const start = lines.findIndex(row => row.trim())
  if (start < 0) return []
  const separator = lines[start].includes('\t') ? '\t' : ','
  const header = fields(lines[start], separator, start + 1).join(',').toLowerCase()
  const table = header === 'term,aliases,domain' || header === '용어,발음,분야'
  const result: Entry[] = []
  for (let i = start + Number(table); i < lines.length; i++) {
    const line = lines[i]
    if (!line.trim()) continue
    const parts = fields(line, table ? separator : '\t', i + 1)
    const [term, pronunciations = '', domain = ''] = parts
    const aliases = pronunciations ? pronunciations.split('|').map(x => x.trim()) : []
    const fail = (reason: string) => { throw Error((i + 1) + '행 · ' + reason) }
    if (!term || parts.length > 3 || (table && parts.length !== 3)) fail('용어와 열 수를 확인하세요.')
    if (aliases.some(x => !x)) fail('비어 있는 발음이나 | 구분자를 확인하세요.')
    if (aliases.length > 20 || [term, domain, ...aliases].some(x => x.length > 100))
      fail('항목당 100자, 발음은 20개까지 입력하세요.')
    for (const value of [term, domain, ...aliases]) {
      const s = value.normalize('NFKC')
      if (/^[=+@-]|[|,;<>"\u0000-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/u.test(s))
        fail('특수 문자나 구분자를 확인하세요. CSV의 첫 행에는 term,aliases,domain이 필요합니다.')
      if (sensitive.test(s) || /[@=]|[a-zA-Z0-9]{38}|github_pat_|gh[po]_|-----begin /i.test(s)
          || s.replace(/[^0-9]/g, '').length >= 9) fail('주소·인증 정보·개인 식별값으로 보이는 내용을 제거하세요.')
    }
    result.push({ term, aliases, domain })
    if (result.length > 5000) throw Error('목록은 5,000행까지 불러올 수 있습니다.')
  }
  return result
}

export function summarizeGlossary(rows: Entry[], builtins: Entry[] = []) {
  const entries = new Map<string, Entry>()
  const owners = new Map<string, string>()
  const conflicts = new Set<string>()
  const register = ({ term, aliases }: Entry) => {
    for (const word of [term, ...aliases]) {
      const match = owners.get(key(word))
      if (!match) owners.set(key(word), term)
      else if (match.toLowerCase() !== term.toLowerCase()) conflicts.add(word)
    }
  }
  builtins.forEach(register)
  for (const { term, domain, aliases } of rows) {
    // The native matcher folds whitespace while finding a pronunciation,
    // but considers two canonical spellings with different spaces distinct.
    const id = term.toLowerCase() + '\t' + key(domain)
    const entry = entries.get(id) || { term, domain, aliases: [] as string[] }
    entry.aliases = [...new Set([...entry.aliases, ...aliases])]
    if (entry.aliases.length > 20) throw Error('합친 발음이 20개를 넘는 용어가 있습니다.')
    entries.set(id, entry)
  }
  if (entries.size > 5000) throw Error('저장할 수 있는 용어는 최대 5,000행입니다.')
  const items = Array.from(entries.values())
  items.forEach(register)
  const custom = items.map(({ term, aliases, domain }) =>
    [term, aliases.join('|'), domain].join('\t').trimEnd()).join('\n')
  if (custom.length > LIMIT) throw Error('저장할 목록을 50만 자 이내로 줄여 주세요.')
  return { custom, items, merged: rows.length - items.length, conflicts: [...conflicts], owners }
}

// The UI previews the Rust policy; the native controller independently checks
// the saved pairs, then checks the spoken context before each replacement.
function quantity(alias: string) {
  const suffix = policy.quantitySuffixes.find(s => alias.length > s.length && alias.endsWith(s))
  const number = suffix ? alias.slice(0, -suffix.length) : alias
  if (/^[공영일이삼사오육륙칠팔구십백천만억조경점]+$/.test(number)) return true
  return /^(열|스물|스무|서른|마흔|쉰|예순|일흔|여든|아흔)?(하나|한|둘|두|셋|세|넷|네|다섯|여섯|일곱|여덟|아홉|한두|두세)?$/.test(number)
}

type Policy = 'eligible' | 'suggest' | 'blocked' | 'reference' | 'bundled'
export type AliasPreview = { id: string; term: string; alias: string; policy: Policy; reason: string }

const stemEndings = [...policy.particleEndings, ...policy.protectedStemEndings]

function stemProtection(alias: string, remaining: number): string | undefined {
  if (policy.protectedWords.includes(alias)) return '일반어 또는 단위 보호'
  if (quantity(alias)) return '수량 보호'
  if (remaining === 0) return
  for (const end of stemEndings) {
    if (alias.length <= end.length || !alias.endsWith(end)) continue
    const reason = stemProtection(alias.slice(0, -end.length), remaining - 1)
    if (reason) return reason
  }
}

function classify(term: string, alias: string, conflict: boolean, bundled: boolean): [Policy, string] {
  if (!alias) return ['reference', '발음 없음']
  if (conflict) return ['blocked', '다른 표기와 발음이 겹침']
  if (bundled) return ['bundled', '기본 용어집 규칙 적용']
  if (policy.protectedTerms.includes(term.toUpperCase())) return ['blocked', '일반어 또는 단위 보호']
  if (/\d/.test(alias)) return ['blocked', '수량 보호']
  const protection = stemProtection(alias, 4)
  if (protection) return ['blocked', protection]
  if (alias.startsWith('안') || policy.protectedParts.some(part => alias.includes(part))
      || policy.protectedDecisionEndings.some(end => alias.endsWith(end)))
    return ['blocked', '금액·단위·판단 표현 보호']
  if (!/^[가-힣]{2,}$/.test(alias) || !/^[a-zA-Z0-9 _+-]+$/.test(term) || !/[a-zA-Z]/.test(term))
    return ['blocked', '한글 발음과 영문 표기 필요']
  if (policy.particleEndings.some(end => alias.endsWith(end))) return ['suggest', '조사·어미 확인']
  if (alias.length < 3) return ['suggest', '짧은 발음']
  if (/\d/.test(term)) return ['suggest', '숫자 포함 표기']
  return ['eligible', '']
}

export function previewAliases(data: ReturnType<typeof summarizeGlossary>, builtins: Entry[] = []) {
  const conflicts = new Set(data.conflicts.map(key))
  const bundled = new Set(builtins.flatMap(row =>
    row.aliases.map(alias => row.term.toLowerCase() + '\t' + key(alias))))
  const pairs = new Map<string, AliasPreview>()
  for (const { term, aliases } of data.items) {
    for (const alias of aliases.length ? aliases : ['']) {
      // Permissions cover only this exact pair, across domains. A related
      // pronunciation imported later must not inherit another pair's grant.
      const id = term + '\t' + alias
      if (pairs.has(id)) continue
      const folded = key(alias)
      const builtin = bundled.has(term.toLowerCase() + '\t' + folded)
      // Across domains, the native index retains the first spelling of a
      // case-insensitively identical target. Only that spelling can be trusted.
      const conflict = conflicts.has(folded) || (!builtin && data.owners.get(folded) !== term)
      const [policy, reason] = classify(term, folded, conflict, builtin)
      pairs.set(id, { id, term, alias, policy, reason })
    }
  }
  return [...pairs.values()]
}

export function retainedTrust(pairs: AliasPreview[], trusted: unknown) {
  const saved = new Set(Array.isArray(trusted) ? trusted : [])
  return new Set(pairs.filter(p => p.policy === 'eligible' && saved.has(p.id)).map(p => p.id))
}
