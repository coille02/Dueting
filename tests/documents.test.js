// Run from the project root with node --test tests/documents.test.js.
const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const {render, minutesTemplate, template, partitionTasks} = require('../ui/documents.js');

const session = {
  title: '운영 회의',
  minutes: '## 논의 내용\n- 다음 주 일정\n\n### 후속 작업\n내용 검토',
  rows: [
    {start: 1.25, a: '원문 하나', b: '원문 둘', text: '수정 문장', status: 'manual'},
    {start: 3599.9999, a: '', b: '일정', text: '예정', status: 'suggested'},
    {start: 3665, a: '끝', b: '끝', text: '끝', status: 'match'}
  ]
};

test('the browser and CommonJS entry points work without a DOM', () => {
  const window = {};
  vm.runInNewContext(fs.readFileSync(require.resolve('../ui/documents.js'), 'utf8'), {window});
  assert.equal(window.DuetingDocs.minutesTemplate, minutesTemplate);
  assert.equal(window.DuetingDocs.template(session), minutesTemplate);
  assert.equal(window.DuetingDocs.render(session, 'a', 'md'), render(session, 'a', 'md'));
});

test('final Markdown follows native timestamps, review flags and chosen sentences', () => {
  assert.equal(render(session, 'final', 'md'),
    '# 운영 회의\n\n**00:00:01**  \n수정 문장\n\n**01:00:00 · 재확인**  \n예정\n\n**01:01:05**  \n끝\n');
  assert.equal(render(session, 'final', 'jira'),
    'h1. 운영 회의\n\n*00:00:01*\n수정 문장\n\n*01:00:00 · 재확인*\n예정\n\n*01:01:05*\n끝\n');
});

test('raw exports isolate the selected recognizer and never fill in missing words', () => {
  for (const format of ['md', 'jira']) {
    const a = render(session, 'a', format);
    const b = render(session, 'b', format);
    assert.match(a, /전사 원문 A[\s\S]+원문 하나[\s\S]+01:00:00[\s\S]+인식 결과 없음/);
    assert.match(b, /전사 원문 B[\s\S]+원문 둘[\s\S]+01:00:00[\s\S]+일정/);
    assert.doesNotMatch(a, /원문 둘|일정|수정 문장|예정|후속 작업|재확인/);
    assert.doesNotMatch(b, /원문 하나|수정 문장|예정|후속 작업|재확인/);
  }
});

test('intentional Cohere-only output is distinct from unanswered Qwen segments', () => {
  const mixed = { rows: [
    {start: 0, a:'단독', b:'', text:'단독', status:'solo', bSkipped:true},
    {start: 8, a:'확인', b:'', text:'확인', status:'single'},
    {start: 15, a:'대조', b:'대조', text:'대조', status:'match'}
  ] };
  for (const format of ['md', 'jira']) {
    const final = render(mixed, 'final', format);
    assert.doesNotMatch(final, /00:00:00 · 재확인/);
    assert.match(final, /00:00:08 · 재확인/);
    const second = render(mixed, 'b', format);
    assert.doesNotMatch(second, /00:00:00|단독/);
    assert.match(second, /00:00:08[\s\S]+인식 결과 없음[\s\S]+00:00:15/);
    assert.equal(render({rows: mixed.rows.slice(0, 1)}, 'b', format), '');
  }
});

test('local Markdown keeps the user’s own formatting, whitespace and tabs', () => {
  assert.equal(render(session, 'minutes', 'md'), '# 회의록 · 운영 회의\n\n' + session.minutes + '\n');
  const minutes = '  **직접 작성**  \n\n- [문서](회의.md)\n\t- 상세\n\n';
  assert.equal(render({...session, minutes}, 'minutes', 'md'), '# 회의록 · 운영 회의\n\n' + minutes);
});

test('the editable template contains blank inputs, not inferred meeting details', () => {
  assert.equal(template({...session, created: 1700000000}),
    '## 회의 개요\n- 일시: \n- 참석자: \n\n## 안건\n\n## 논의 내용\n\n## 결정 사항\n\n## 후속 작업\n');
});

test('Jira minutes always have structured sections, with missing facts left unspecified', () => {
  assert.equal(render(session, 'minutes', 'jira'),
    'h1. 회의록 · 운영 회의\n\nh2. 회의 개요\n||항목||내용||\n|일시|미기재|\n|참석자|미기재|\n\n' +
    'h2. 안건\n미기재\n\nh2. 논의 내용\n* 다음 주 일정\n\nh2. 결정 사항\n미기재\n\n' +
    'h2. 후속 작업\n||작업||담당자||기한||\n|내용 검토|미기재|미기재|\n');
  const wiki = render({minutes:'첫째 항목\r\n두 번째 항목\n# 결과\r\n- SYS-123 확인?\n* 임의 목록\nh2. 직접 입력'}, 'minutes', 'jira');
  assert.ok(wiki.includes('h2. 논의 내용\n첫째 항목\n두 번째 항목\n'));
  assert.ok(wiki.includes('||작업||담당자||기한||\n|미기재|미기재|미기재|\n'));
  assert.ok(wiki.endsWith('h2. 결과\n* SYS-123 확인?\n\\* 임의 목록\nh2\\. 직접 입력\n'));
});

test('overview and action tables retain entered facts and escape wiki syntax in each cell', () => {
  const minutes = '## 회의 개요\n- 일시: 6월 1일 오후 4시\n- 참석자: [~Kim] | Lee\n- 장소: 별관\n\n' +
    '## 안건\n- 정기 점검\n\n## 논의 내용\n점검 일정\n\n## 결정 사항\n- 보류\n\n' +
    '## 후속 작업\n- {code} \\| !a! | [~Lee] | 내일\n- 재검토 | | 다음 주\n- 1 | 2 | 3 | 4';
  const wiki = render({...session, minutes}, 'minutes', 'jira');
  assert.ok(wiki.includes('|일시|6월 1일 오후 4시|\n|참석자|\\[\\~Kim\\] \\| Lee|\n\n* 장소: 별관\n'));
  assert.ok(wiki.includes('h2. 안건\n* 정기 점검\n\nh2. 논의 내용\n점검 일정\n\nh2. 결정 사항\n* 보류\n'));
  assert.ok(wiki.endsWith('|\\{code\\} \\| \\!a\\!|\\[\\~Lee\\]|내일|\n|재검토|미기재|다음 주|\n|1 \\| 2 \\| 3 \\| 4|미기재|미기재|\n'));
  assert.doesNotMatch(wiki, /원문 하나|원문 둘|수정 문장/);
});

test('wiki syntax in titles, body lines, headings and list items stays literal', () => {
  const badText = '{noformat} [~somebody] [^a.txt] !img.png! |셀| {panel}';
  const escaped = '\\{noformat\\} \\[\\~somebody\\] \\[\\^a.txt\\] \\!img.png\\! \\|셀\\| \\{panel\\}';
  const malicious = {
    title: '제목\r\n' + badText, rows: [{text: badText, status: 'check'}],
    minutes: '## ' + badText + '\n- ' + badText + '\nh1. 제목\n   bq. 인용\n----\n#목록'
  };
  const notes = render(malicious, 'minutes', 'jira');
  assert.ok(notes.startsWith('h1. 회의록 · 제목 ' + escaped + '\n'));
  assert.ok(notes.includes('h2. ' + escaped + '\n* ' + escaped));
  assert.ok(notes.endsWith('h1\\. 제목\n   bq\\. 인용\n\\-\\-\\-\\-\n\\#목록\n'));
  assert.ok(render(malicious, 'final', 'jira').endsWith('*00:00:00 · 재확인*\n' + escaped + '\n'));
});

test('control characters, line breaks and literal slashes cannot reopen markup', () => {
  const doc = {title: '\u0000제목\u2028다음', minutes: '본문\r\n\t\\{code}\u202e\u2029[~a]\u007f'};
  const wiki = render(doc, 'minutes', 'jira');
  assert.ok(wiki.startsWith('h1. 회의록 · 제목 다음\n'));
  assert.ok(wiki.includes('h2. 논의 내용\n본문\n \\\\\\{code\\}\n\\[\\~a\\]\n'));
  const text = '<img src="x">\n![원격](url)\n# 제목';
  assert.ok(render({rows: [{text}]}, 'final', 'md').endsWith('\\<img src="x">\n!\\[원격](url)\n\\# 제목\n'));
});

test('empty documents do not produce a publishable title or template', () => {
  for (const format of ['md', 'jira']) {
    for (const minutes of [undefined, '', ' \t', minutesTemplate, '\n' + minutesTemplate]) {
      assert.equal(render({...session, minutes}, 'minutes', format), '');
    }
    assert.equal(render({rows: []}, 'final', format), '');
    assert.equal(render({}, 'a', format), '');
  }
  assert.throws(() => render(session, '__proto__', 'jira'), TypeError);
  assert.throws(() => render(session, 'a', 'html'), TypeError);
});

test('an unapproved local glossary suggestion flags the final text only', () => {
  for (const status of ['solo', 'match']) {
    const doc = {title:'테스트', rows:[{
      start:0, a:'데모페이', text:'데모페이', status, glossarySuggestion:'DemoPay'
    }]};
    for (const kind of ['md', 'jira']) {
      const selected = render(doc, 'final', kind);
      assert.match(selected, /재확인/);
      assert.match(selected, /데모페이/);
      assert.doesNotMatch(selected, /DemoPay/);
      assert.doesNotMatch(render(doc, 'a', kind), /재확인|DemoPay/);
    }
  }
});

test('exports identify incomplete sources and include confirmed speaker labels only on the final transcript', () => {
  const doc = {...session, state:'partial', recordingInterrupted:true,
    rows:[{...session.rows[0],speaker:'실명 [팀]',speakerOverlap:true,bSkipped:true},session.rows[1]]};
  for (const format of ['md', 'jira']) {
    for (const kind of ['a','b','final','minutes']) {
      const output = render(doc,kind,format);
      assert.match(output,/녹음 중단/);
      assert.match(output,/일부 전사/);
      assert.equal(output.includes('실명'),kind==='final');
      assert.equal(output.includes('동시 발화'),kind==='final');
      assert.equal(output.includes('일부 구간'),kind==='b');
    }
  }
});

test('a named absentee has a separate optional row in the Jira overview', () => {
  const minutes = '## 회의 개요\n- 참석자: 수진, 지호\n- 불참자: 민준\n\n## 안건\n- 인프라';
  const wiki = render({...session, minutes}, 'minutes', 'jira');
  assert.match(wiki, /\|참석자\|수진, 지호\|\n\|불참자\|민준\|/);
  assert.doesNotMatch(render(session, 'minutes', 'jira'), /불참자/);
});

test('pending commitments stay in local minutes and never become Jira extras or tasks', () => {
  const local = '## 후속 작업 (확인 필요)\n- 자료 전달 〔근거 00:11:10〕 | 미기재 | 차주\n';
  const complete = '## 후속 작업\n- 복구 안내 〔근거 00:54:49〕 | 운영팀 | 내일\n';
  for (const content of [local + complete, complete + local, (local + complete).replaceAll('\n', '\r\n')]) {
    const doc = {minutes:content};
    assert.match(render(doc, 'minutes', 'md'), /자료 전달/);
    const wiki = render(doc, 'minutes', 'jira');
    assert.doesNotMatch(wiki, /확인 필요|자료 전달|차주|00:11:10/);
    assert.match(wiki, /\|복구 안내 〔근거 00:54:49〕\|운영팀\|내일\|/);
  }
  assert.equal(render({minutes:local}, 'minutes','jira'), '');
});

test('a local heading keeps its child headings private until a sibling or parent', () => {
  for (const heading of [
    '## 후속 작업 (확인 필요)\n### 담당 미정', '##\t후속 작업 (확인 필요)',
    '  ## 후속 작업 (확인 필요) ##', '### 후속 작업 (확인 필요)'
  ]) {
    const local = heading + '\n- 내부 자료 | 미기재 | 차주\n';
    const doc = {minutes:local + '## 후속 작업\n- 공개 자료 | 운영팀 | 내일\n'};
    assert.equal(partitionTasks(doc.minutes).hidden, true);
    assert.ok(render(doc, 'minutes', 'md').includes(local));
    assert.doesNotMatch(render(doc, 'minutes', 'jira'), /내부 자료|차주|확인 필요/);
    assert.match(render(doc, 'minutes', 'jira'), /\|공개 자료\|운영팀\|내일\|/);
    assert.equal(render({minutes:local}, 'minutes', 'jira'), '');
  }
});
