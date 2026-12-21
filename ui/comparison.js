// Compare raw KoASR readings without entering the row editor or changing the document.
const StyleComparison = (() => {
  let version = '', pending = null, dialog = null;
  const labels = {clean:'정리본 (Clean)', verbatim:'발화 그대로 (Verbatim)'};

  function available() {
    const status = doc.asrStats?.models?.[0]?.status;
    return version && doc.id && !doc.demo && doc.state === 'done' &&
      historyList.find(item => item.id === doc.id)?.hasAudio !== false &&
      ['koasr', 'koasr_balanced', 'koasr_high'].includes(doc.quality) &&
      ['ko', 'en', 'auto'].includes(doc.language) &&
      [undefined, 'clean', 'verbatim'].includes(doc.transcriptMode) &&
      (status === undefined || status === 'ok') &&
      doc.rows?.some(r => /[\p{L}\p{N}]/u.test(r.a || ''));
  }

  function tools() {
    return available() ? '<button class="small" data-go="compareStyles" title="같은 녹음을 KoASR로 한 번 더 전사합니다. 기존 전사문은 유지됩니다.">정리본과 발화 그대로 비교</button>' : '';
  }

  function open() {
    if (!available() || job || pending || dialog) return;
    pending = {id:doc.id, sourceVersion:version};
    post('compareStyles', pending);
  }

  function show({mode, elapsedMs, lines}) {
    const rows = doc.rows;
    if (!Array.isArray(lines) || rows.length !== lines.length ||
        rows.some((r, i) => typeof r.a !== 'string' || typeof lines[i] !== 'string')) {
      warning('비교 결과와 저장된 전사 구간이 일치하지 않습니다.');
      return;
    }
    const all = rows.map((_, i) => i);
    const changed = all.filter(i => rows[i].a !== lines[i]);
    const pageSize = 20;
    let start = 0;
    const d = document.createElement('dialog');
    dialog = d;
    d.id = 'comparisonDialog';
    d.setAttribute('aria-labelledby', 'comparisonTitle');
    d.innerHTML = `<div class="modalTitle">
      <div><h3 id="comparisonTitle">KoASR 전사 방식 비교</h3>
        <small>${labels[mode]} 재전사 · ${(elapsedMs / 1000).toFixed(1)}초 · ${rows.length}개 중 ${changed.length}개 구간이 다릅니다.</small>
        <small>수정 전 인식 결과를 비교합니다. 기존 전사문은 바뀌지 않습니다.</small>
      </div><button class="icon" aria-label="비교 닫기">${icon('x')}</button></div>
      <div class="modalBody"></div>
      <div class="footer">
        <label class="inline"><input type="checkbox">달라진 구간만</label>
        <div class="inline"><button class="small" id="comparisonPrev">이전</button>
          <span aria-live="polite"></span><button class="small" id="comparisonNext">다음</button></div>
      </div>`;
    const body = d.querySelector('.modalBody');
    const filter = d.querySelector('input');
    const prev = d.querySelector('#comparisonPrev'), next = d.querySelector('#comparisonNext');
    filter.checked = changed.length > 0;
    filter.disabled = !changed.length;
    function render() {
      const indexes = filter.checked ? changed : all;
      const slice = indexes.slice(start, start + pageSize);
      prev.parentElement.hidden = indexes.length <= pageSize;
      prev.disabled = start === 0;
      next.disabled = start + pageSize >= indexes.length;
      d.querySelector('[aria-live]').textContent = `${start + 1}–${start + slice.length} / ${indexes.length}`;
      body.innerHTML = slice.map(i => {
        const row = rows[i];
        const cell = (kind, a, b) => `<div class="candidate"><b>${labels[kind]} · ${kind === mode ? '재전사' : '기존'}</b><span>${diff(a,b) || '<small>인식 결과 없음</small>'}</span></div>`;
        const [clean, verbatim] = mode === 'clean' ? [lines[i], row.a] : [row.a, lines[i]];
        return `<div class="segment"><button class="time" data-play="${i}" aria-label="${time(row.start)} 원음 재생">${icon('play')}${time(row.start)}</button>
          <div class="candidates">${cell('clean',clean,verbatim)}${cell('verbatim',verbatim,clean)}</div></div>`;
      }).join('');
      body.scrollTop = 0;
    }
    filter.onchange = () => { start = 0; render(); };
    prev.onclick = () => { start -= pageSize; render(); };
    next.onclick = () => { start += pageSize; render(); };
    d.querySelector('.icon').onclick = () => d.close();
    d.onclick = e => {
      e.stopPropagation();
      const play = e.target.closest('button[data-play]');
      if (play) {
        const {start, end} = rows[play.dataset.play];
        post('play', {start, end});
      }
    };
    d.onclose = () => {
      if (playing) post('stop');
      d.remove();
      dialog = null;
    };
    document.body.append(d);
    render();
    d.showModal();
  }

  function event(e) {
    if (e.type === 'state' || (e.type === 'saved' && e.sessionId === doc.id) ||
        (e.type === 'minutesSaved' && e.id === doc.id)) {
      const next = e.sourceVersion || '';
      if (next !== version || (e.session && e.session.id !== doc.id)) {
        pending = null;
        dialog?.close();
      }
      version = next;
    }
    if (e.type === 'styleComparison' && pending && e.id === pending.id && doc.id === e.id &&
        e.sourceVersion === pending.sourceVersion && e.mode === (doc.transcriptMode === 'verbatim' ? 'clean' : 'verbatim')) {
      pending = null;
      show(e);
    }
    if ((e.type === 'busy' && !e.job) || (e.type === 'warning' && !job) || e.type === 'error') pending = null;
  }
  return {tools, open, event};
})();
