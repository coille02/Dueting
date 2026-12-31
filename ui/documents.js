(function () {
  'use strict';

  const minutesTemplate = '## 회의 개요\n- 일시: \n- 참석자: \n\n## 안건\n\n## 논의 내용\n\n## 결정 사항\n\n## 후속 작업\n';
  const labels = {final: '', a: ' · 전사 원문 A', b: ' · 전사 원문 B', minutes: ''};

  // A session's creation date might be its import date, not the meeting date.
  function template(_session) {
    return minutesTemplate;
  }

  function clean(value) {
    if (typeof value !== 'string') return '';
    return value.replace(/\r\n?|[\u2028\u2029]/g, '\n').replace(/\t/g, ' ')
      .replace(/[\x00-\x09\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/g, '');
  }

  // Escape source lines individually before adding our own wiki syntax. In
  // particular, a line from a recording must never become a macro or mention.
  function wikiLine(line) {
    return line.replace(/[\\{}[\]!|*^~#<>]|(?<![\p{L}\p{N}])[_+-]|[_+-](?![\p{L}\p{N}])|\?(?=\?)/gu, '\\$&')
      .replace(/^(\s*(?:h[1-6]|bq))\./i, '$1\\.');
  }

  function markdownLine(line) {
    return line.replace(/[\\`*_<\[~|]/g, '\\$&')
      .replace(/^(\s*)([#>+-])/, '$1\\$2')
      .replace(/^(\s*\d+)([.)])(?=\s)/, '$1\\$2');
  }

  function taskRow(line) {
    const text = line.trim().replace(/^- +/, '');
    // Keep malformed rows in the task column instead of guessing the assignee.
    const parts = text.split(/(?<!\\)\|/);
    const fields = parts.length <= 3 ? parts : [text];
    const cells = [0, 1, 2].map(i => wikiLine((fields[i] || '').trim().replace(/\\\|/g, '|')) || '미기재');
    return '|' + cells.join('|') + '|';
  }

  function wikiBody(lines) {
    return lines.map(line => {
      const bullet = /^\s*- +(.+)$/.exec(line);
      return bullet ? '* ' + wikiLine(bullet[1]) : wikiLine(line);
    }).join('\n').trim();
  }

  // Match dueting_ai::partition_tasks. Nested headings belong to the
  // enclosing private section until a sibling or parent heading appears.
  function partitionTasks(notes) {
    let depth = 0, hidden = false;
    const lines = clean(notes).split('\n').filter(line => {
      const heading = /^(#{1,6})\s+(.+)$/.exec(line.trim());
      if (heading && (!depth || heading[1].length <= depth)) {
        const local = /^후속\s*작업\s*\(\s*확인\s*필요\s*\)(?:\s+#+)?$/.test(heading[2]);
        depth = local ? heading[1].length : 0;
        if (local) hidden = true;
      }
      return !depth;
    });
    return {lines, hidden};
  }

  function minutesDocument(session, title, jira) {
    const raw = typeof session.minutes === 'string' ? session.minutes : '';
    const lines = jira ? partitionTasks(raw).lines : clean(raw).split('\n');
    const sections = new Map(['회의 개요', '안건', '논의 내용', '결정 사항', '후속 작업'].map(k => [k, []]));
    const info = {일시: [], 참석자: [], 불참자: []};
    const extras = [];
    // Before the first heading, unstructured text belongs to the discussion.
    let current = sections.get('논의 내용');
    let inPreamble = true;
    for (const line of lines) {
      const heading = /^#{1,3} +(.+)$/.exec(line.trim());
      if (heading) {
        inPreamble = false;
        const name = heading[1].trim();
        current = sections.get(name);
        if (!current) {
          current = [];
          extras.push({name, lines: current});
        }
        continue;
      }
      const field = /^(?:- +)?(일시|참석자|불참자) *[:：] *(.*)$/.exec(line.trim());
      if (field && (inPreamble || current === sections.get('회의 개요'))) {
        if (field[2]) info[field[1]].push(field[2]);
      } else current.push(line);
    }
    const hasContent = extras.length || Object.values(info).some(values=>values.length) ||
      Array.from(sections.values()).some(lines => lines.some(line => line.trim()));
    if (!hasContent) return '';
    if (!jira) return '# 회의록 · ' + markdownLine(title) + '\n\n' + raw + (raw.endsWith('\n') ? '' : '\n');

    const parts = ['h1. 회의록 · ' + wikiLine(title)];
    const fields = Object.entries(info).filter(([label,values])=>label!=='불참자'||values.length).map(([label, values]) =>
      '|' + label + '|' + (wikiLine(values.join(', ')) || '미기재') + '|');
    parts.push('h2. 회의 개요\n||항목||내용||\n' + fields.join('\n'));
    const more = wikiBody(sections.get('회의 개요'));
    if (more) parts.push(more);
    for (const name of ['안건', '논의 내용', '결정 사항']) {
      parts.push('h2. ' + name + '\n' + (wikiBody(sections.get(name)) || '미기재'));
    }
    const tasks = sections.get('후속 작업').filter(line => line.trim()).map(taskRow);
    parts.push('h2. 후속 작업\n||작업||담당자||기한||\n' + (tasks.join('\n') || '|미기재|미기재|미기재|'));
    for (const extra of extras) parts.push('h2. ' + wikiLine(extra.name) + '\n' + wikiBody(extra.lines));
    return parts.join('\n\n') + '\n';
  }

  // The native Markdown exporter rounds to milliseconds, then drops fractions.
  function clock(start) {
    const ms = Math.round(start * 1000);
    const t = Number.isSafeInteger(ms) && ms > 0 ? Math.floor(ms / 1000) : 0;
    return [Math.floor(t / 3600), Math.floor(t / 60) % 60, t % 60]
      .map(n => String(n).padStart(2, '0')).join(':');
  }

  function coverage(session, kind) {
    const warnings = [];
    if (session.recordingInterrupted) warnings.push('녹음 중단');
    if (session.state === 'partial') warnings.push('일부 전사');
    if (kind === 'minutes' && session.minutesStale) warnings.push('회의록 원문 재확인');
    if (kind === 'b' && session.rows?.some(r => r.bSkipped || !r.b?.trim())) warnings.push('일부 구간만 수록');
    return warnings.join(' · ');
  }

  function render(session, kind, format) {
    if (!Object.hasOwn(labels, kind) || !['md', 'jira'].includes(format)) {
      throw new TypeError('지원하지 않는 문서 종류 또는 형식입니다.');
    }
    const jira = format === 'jira';
    const literal = jira ? wikiLine : markdownLine;
    const heading = (depth, text) => (jira ? 'h' + depth + '. ' : '#'.repeat(depth) + ' ') + literal(text);
    const warning = coverage(session,kind);
    const title = (clean(session.title).replace(/\n+/g, ' ').trim() || '회의 기록') + (warning ? ' · ' + warning : '');
    if (kind === 'minutes') return minutesDocument(session, title, jira);
    const blocks = [heading(1, title + labels[kind])];
    if (!Array.isArray(session.rows) || !session.rows.length) return '';
    const selected = kind === 'final';
    for (const row of session.rows) {
      if (kind === 'b' && row.bSkipped) continue;
      const proposal = row.status !== 'manual' && typeof row.glossarySuggestion === 'string'
        && row.glossarySuggestion && row.glossarySuggestion !== row.text;
      const flag = selected && (proposal || !['match', 'manual', 'solo'].includes(row.status)) ? ' · 재확인' : '';
      const speaker = selected && clean(row.speaker).replace(/\n+/g,' ').trim();
      const tag = clock(row.start) + flag + (speaker ? ' · ' + literal(speaker) : '')
        + (selected && row.speakerOverlap ? ' · 동시 발화' : '');
      const text = clean(row[selected ? 'text' : kind]).trim();
      const empty = jira ? '(인식 결과 없음)' : '[인식 결과 없음]';
      const body = text ? text.split('\n').map(literal).join('\n') : empty;
      blocks.push((jira ? '*' + tag + '*\n' : '**' + tag + '**  \n') + body);
    }
    return blocks.length === 1 ? '' : blocks.join('\n\n') + '\n';
  }

  const docs = Object.freeze({minutesTemplate, template, render, coverage, partitionTasks});
  if (typeof window !== 'undefined') window.DuetingDocs = docs;
  if (typeof module !== 'undefined') module.exports = docs;
})();
