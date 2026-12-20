import assert from 'node:assert/strict'
import test from 'node:test'
import { decodeGlossary, parseGlossary, summarizeGlossary } from '../src/glossaryImport.ts'

test('BOM, Korean header, mixed plain text, quoted CSV and TSV round trip', async () => {
  const txt = await decodeGlossary(new Blob(['\ufeff표기\r\n영문\r\n']))
  const rows = [
    ...parseGlossary(txt),
    ...parseGlossary('용어,발음,분야\n"DemoPay","데모페이|데모 페이","결제"'),
    ...parseGlossary('term\taliases\tdomain\ndemopay\t데모패이\t결제\nTool\t\t인프라'),
  ]
  const result = summarizeGlossary(rows)
  assert.equal(result.merged, 1)
  assert.equal(result.custom, '표기\n영문\nDemoPay\t데모페이|데모패이\t결제\nTool\t\t인프라')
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
