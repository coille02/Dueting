import assert from 'node:assert/strict'
import test from 'node:test'
import { decodeGlossary, parseGlossary, previewAliases, retainedTrust, summarizeGlossary } from '../src/glossaryImport.ts'

test('BOM, Korean header, mixed plain text, quoted CSV and TSV round trip', async () => {
  const txt = await decodeGlossary(new Blob(['\ufeff표기\r\n영문\r\n']))
  const rows = [
    ...parseGlossary(txt),
    ...parseGlossary('용어,발음,분야\n"DemoPay","데모페이|데모 페이","결제"'),
    ...parseGlossary('term\taliases\tdomain\ndemopay\t데모패이\t결제\nTool\t\t인프라'),
  ]
  const result = summarizeGlossary(rows)
  assert.equal(result.merged, 1)
  assert.equal(result.custom, '표기\n영문\nDemoPay\t데모페이|데모 페이|데모패이\t결제\nTool\t\t인프라')
  assert.deepEqual(parseGlossary(result.custom), result.items)
})

test('cross-domain entries remain distinct and collisions with default aliases are visible', () => {
  const rows = parseGlossary('PG\t피지\t결제\nPG\t피지\t스토리지\nDemo\t피 지')
  const builtin = parseGlossary('Other\t데모')
  rows[2].aliases.push('데모')
  const result = summarizeGlossary(rows, builtin)
  assert.equal(result.items.length, 3)
  assert.deepEqual(result.conflicts, ['피 지', '데모'])
})

test('decomposed Hangul is stored in the same form used by the conflict preview', () => {
  const line = 'Other\t에프디에스\t보안'
  const result = summarizeGlossary(parseGlossary(line.normalize('NFD')), parseGlossary('FDS\t에프디에스'))
  assert.deepEqual(result.conflicts, ['에프디에스'])
  assert.equal(result.custom, line)
})

function preview(custom, builtin = '') {
  const base = parseGlossary(builtin)
  return previewAliases(summarizeGlossary(parseGlossary(custom), base), base)
}

test('each custom spelling requires an explicit, exact pronunciation grant', () => {
  const id = 'DemoPay\t데모페이'
  const pairs = preview(id + '|데모패이\t서비스\n' + id + '\t장비\nExample')
  assert.deepEqual(pairs.map(p => p.policy), ['eligible', 'eligible', 'reference'])
  assert.equal(retainedTrust(pairs, undefined).size, 0)
  assert.equal(retainedTrust(pairs, id).size, 0)
  assert.deepEqual([...retainedTrust(pairs, [id, id, 'Example\t', 'Unknown\t새로운말'])], [id])
  for (const changed of ['DemoPay\t데모 페이', 'DEMOpay\t데모페이', 'Other\t데모페이', '']) {
    assert.equal(retainedTrust(preview(changed), [id]).size, 0)
  }
})

test('space variants in a single row keep separate approvals without duplicating exact aliases', () => {
  const pairs = preview('DemoPay\t데모페이|데모 페이|데모페이\t결제')
  const ids = ['DemoPay\t데모페이', 'DemoPay\t데모 페이']
  assert.deepEqual(pairs.map(p => p.id), ids)
  assert.deepEqual([...retainedTrust(pairs, ids)], ids)
  assert.deepEqual([...retainedTrust(pairs, [ids[0]])], [ids[0]])
})

test('ordinary nouns, quantities, decisions and unsupported pronunciations cannot be approved', () => {
  const pairs = preview([
    'Sample\t구름|도구|메가|수수료|십기가|스물다섯 건|한 시간|삼 천 원|못합니다|승인을|이미완료|내용삭제',
    'Money\t오백 원만|오백 원씩|스무 명씩|삼십 달러로|세 건씩은|오백 원까지는',
    'Money\t오백 원에만|삼십 달러라도|오백 원씩이나|두 건씩만으로도',
    'Terms\t담당자가|관리자도|개인정보만|비밀번호로|부결됐습니다|하지 마|미배포|불일치',
    'Terms\t담당자에게도|담당자들|담당자들한테만|개인정보까지도|담당자한테',
    'Terms\t두 건당|오백 원뿐|담당자께서|보내지 말 것|보내지 마십시오',
    'Status\t하지 맙시다|하지 말기|하지 말고|통과시키지 마|보내지 마요|넘기지 마라|열지 말죠|미반영|미사용|미실행',
    'KG\t킬로그램', 'Demo\tABC|3개|컵', '한글표기\t데모페이',
  ].join('\n'))
  for (const p of pairs) assert.equal(p.policy, 'blocked', p.id)
  assert.equal(retainedTrust(pairs, pairs.map(p => p.id)).size, 0)
})

test('product names resembling protected endings keep their approvals', () => {
  const pairs = preview('Gmarket\t지마켓\nWoowa\t우아한형제들\nFigma\t피그마')
  assert.deepEqual(pairs.map(p => p.policy), ['eligible', 'eligible', 'eligible'])
})

test('short forms, particles and digit-bearing product names stay suggestion-only', () => {
  const pairs = preview('Demo\t데모|데모앱에서|데모앱은\nChart3\t차트쓰리')
  assert.deepEqual(pairs.map(p => p.policy), Array(4).fill('suggest'))
  assert.equal(retainedTrust(pairs, pairs.map(p => p.id)).size, 0)
})

test('a collision invalidates both pairs, including active bundled and cross-domain aliases', () => {
  const id = 'DemoApp\t데모앱'
  const pairs = preview(id + '\t도메인A\nOther\t데모 앱\t도메인B')
  assert.deepEqual(pairs.map(p => p.policy), ['blocked', 'blocked'])
  const bundled = preview(id, 'Other\t데모 앱')
  assert.equal(bundled[0].policy, 'blocked')
  const shared = preview(id, 'DemoApp\t데모앱')
  assert.equal(shared[0].policy, 'bundled')
  for (const p of [pairs, bundled, shared]) assert.equal(retainedTrust(p, [id]).size, 0)
  const alternateCase = preview(id + '\tA\ndemoapp\t데모앱\tB')
  assert.deepEqual([...retainedTrust(alternateCase, alternateCase.map(p => p.id))], [id])
  const differentSpelling = preview(id + '\nDemo App\t데모앱')
  assert.deepEqual(differentSpelling.map(p => p.policy), ['blocked', 'blocked'])
})

test('large lists preview each distinct pair once without granting any approvals', () => {
  const rows = Array.from({ length: 5000 }, (_, i) => 'Demo' + i + '\t샘플' + String.fromCodePoint(0xac00 + i))
  const pairs = preview(rows.join('\n'))
  assert.equal(pairs.length, 5000)
  assert.equal(retainedTrust(pairs, []).size, 0)
})

test('invalid rows fail atomically without echoing their contents', async () => {
  for (const line of ['not,a,header', 'a\tb\tc\td', '\talias', '"unterminated',
    'term,aliases,domain\n"one,two",,', 'https://invalid.test', 'user@example.net',
    '=formula', 'A\tgood|+formula', 'token=secret', '010-1234-5678', 'a@b', 'field=value', 'AB123X123X123', 'a'.repeat(38), 'Test\tA||B', '😀'.repeat(51),
    'A\t' + 'abc|'.repeat(21)]) {
    assert.throws(() => parseGlossary(line))
  }
  assert.throws(() => parseGlossary('name\n'.repeat(5001)))
  assert.throws(() => summarizeGlossary(Array.from({ length: 5000 }, (_, i) =>
    ({ term: String(i), aliases: ['가'.repeat(100)], domain: '' }))))
  await assert.rejects(decodeGlossary(new Blob([new Uint8Array([255])])), /UTF-8/)
  await assert.rejects(decodeGlossary(new Blob(['x'.repeat(2_000_001)])), /2MB/)
})
