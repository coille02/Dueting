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
      if (match && key(match) !== key(term)) conflicts.add(word)
      else owners.set(key(word), term)
    }
  }
  builtins.forEach(register)
  for (const { term, domain, aliases } of rows) {
    const id = key(term) + '\t' + key(domain)
    const entry = entries.get(id) || { term, domain, aliases: [] as string[] }
    const known = new Set(entry.aliases.map(key))
    for (const alias of aliases) {
      if (!known.has(key(alias))) entry.aliases.push(alias)
      known.add(key(alias))
    }
    if (entry.aliases.length > 20) throw Error('합친 발음이 20개를 넘는 용어가 있습니다.')
    entries.set(id, entry)
  }
  if (entries.size > 5000) throw Error('저장할 수 있는 용어는 최대 5,000행입니다.')
  const items = Array.from(entries.values())
  items.forEach(register)
  const custom = items.map(({ term, aliases, domain }) =>
    [term, aliases.join('|'), domain].join('\t').trimEnd()).join('\n')
  if (custom.length > LIMIT) throw Error('저장할 목록을 50만 자 이내로 줄여 주세요.')
  return { custom, items, merged: rows.length - items.length, conflicts: [...conflicts] }
}
