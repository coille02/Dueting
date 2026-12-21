'use strict';

const Speakers = (() => {
  let enabled = false, version = '', editor = null;
  const pageSize = 20;

  function tools() {
    if (!enabled || doc.demo || !doc.rows?.length) return '';
    const count = doc.rows.filter(r => r.speaker).length;
    const overlaps = doc.rows.filter(r => r.speakerOverlap).length;
    return `<div class="toolRow speakerTools"><button class="small" data-go="speakers">화자 구분</button>
      <small>${count ? '화자 지정 ' + count + '구간' : '이 Mac에서 목소리별 후보 찾기'}${overlaps ? ' · 동시 발화 ' + overlaps + '구간' : ''}</small></div>`;
  }

  function badge(row) {
    const label = [row.speaker, row.speakerOverlap ? '동시 발화' : ''].filter(Boolean).join(' · ');
    return label ? `<span class="speakerBadge" title="${esc(label)}">${esc(label)}</span>` : '';
  }

  function open() {
    if (!enabled || doc.demo || !doc.rows?.length || editor) return;
    const {id, rows} = doc;
    const sourceVersion = version;
    const labels = rows.map(r => ({id:r.id, speaker:r.speaker || '', overlap:!!r.speakerOverlap}));
    let candidates = [], offset = 0, saving = false;
    const dialog = document.createElement('dialog');
    dialog.id = 'speakerDialog';
    dialog.setAttribute('aria-labelledby', 'speakerTitle');
    dialog.innerHTML = `
      <div class="modalBody">
        <h2 id="speakerTitle">화자 구분</h2>
        <p>구간을 듣고 화자를 직접 지정하거나, 목소리 높이와 음색이 비슷한 구간을 묶어 보세요. 후보는 실험 기능으로 같은 사람도 다르게 분류될 수 있습니다.</p>
        <div class="inline speakerOptions">
          <select aria-label="발언 인원">${[2,3,4,5,6].map(n => `<option value="${n}">${n}명</option>`).join('')}</select>
          <button id="speakerAnalyze">로컬 후보 찾기</button>
          <button id="speakerImport">RTTM 불러오기</button>
          <input type="file" hidden accept=".rttm,.txt">
        </div>
        <small>같은 녹음의 RTTM 화자 구간 파일을 사용하면 동시 발화도 확인할 수 있습니다. 후보만으로 이름을 저장하지 않습니다.</small>
        <div id="speakerStatus" role="status"></div>
        <div id="speakerMap"></div>
        <div id="speakerSummary"></div>
        <details id="speakerRename">
          <summary>같은 화자의 이름 한 번에 바꾸기</summary>
          <div class="inline speakerOptions">
            <select aria-label="기존 화자"></select>
            <input aria-label="새 화자명" placeholder="새 화자명" maxlength="40">
            <button class="small">이름 변경</button>
          </div>
        </details>
        <datalist id="speakerNames"></datalist>
        <div id="speakerRows"></div>
        <div class="inline speakerOptions">
          <button id="speakerPrev" class="small">이전</button>
          <small id="speakerPage"></small>
          <button id="speakerNext" class="small">다음</button>
        </div>
      </div>
      <div class="footer"><small>저장한 이름은 최종 전사문 내보내기와 전사문 게시에 포함됩니다.</small>
        <button id="speakerCancel">취소</button><button id="speakerSave" class="primary">화자 저장</button>
      </div>`;
    document.body.append(dialog);
    const el = selector => dialog.querySelector(selector);
    const status = message => { el('#speakerStatus').textContent = message; };
    const close = () => {
      if (editor !== current) return;
      editor = null;
      dialog.close();
      dialog.remove();
    };

    function summary() {
      const durations = new Map();
      labels.forEach(({speaker},i) => {
        const name = speaker.trim();
        if (name) durations.set(name, (durations.get(name) || 0) + rows[i].end - rows[i].start);
      });
      const parts = [...durations].map(([name,duration]) => name + ' ' + time(duration));
      el('#speakerSummary').textContent = parts.length ? '지정한 구간 합계 · ' + parts.join(' / ') : '화자 미지정';
      el('#speakerNames').innerHTML = [...durations.keys()].map(name => `<option value="${esc(name)}"></option>`).join('');
      el('#speakerRename').hidden = !durations.size;
      const selected = el('#speakerRename select'), old = selected.value;
      selected.innerHTML = '<option value="">화자 선택</option>' +
        [...durations.keys()].map(name => `<option value="${esc(name)}">${esc(name)}</option>`).join('');
      if (durations.has(old)) selected.value = old;
      el('#speakerSave').disabled = saving || !labels.some(({speaker,overlap},i) =>
        speaker.trim() !== (rows[i].speaker || '') || overlap !== !!rows[i].speakerOverlap);
    }

    function render() {
      const end = Math.min(rows.length, offset + pageSize);
      el('#speakerPrev').disabled = !offset;
      el('#speakerNext').disabled = end >= rows.length;
      el('#speakerPage').textContent = `${offset+1}–${end} / ${rows.length}`;
      el('#speakerRows').innerHTML = rows.slice(offset,end).map((r,j) => {
        const i = offset + j, c = candidates[i], entry = labels[i];
        const hint = c?.overlap ? '동시 발화 후보' : c?.mixed ? '여러 화자' :
          c?.group ? '후보 · ' + c.group : c ? '후보 없음' : '';
        return `<div class="speakerLine" data-index="${i}">
          <button class="time" aria-label="${i+1}번 구간 재생">▶ ${time(r.start)}</button>
          <div>${esc(r.text || '인식 결과 없음')}<small>${esc(hint)}</small></div>
          <input type="text" aria-label="${i+1}번 화자" placeholder="화자명" list="speakerNames" maxlength="40" value="${esc(entry.speaker)}">
          <label><input type="checkbox"${entry.overlap ? ' checked' : ''}>동시 발화</label>
        </div>`;
      }).join('');
      summary();
    }

    const current = editor = {
      id, sourceVersion, close,
      error(message) { saving = false; summary(); status(message); },
      receive(data) {
        if (!Array.isArray(data) || data.length !== rows.length) return;
        candidates = data;
        const groups = [...new Set(data.map(c => c.group).filter(Boolean))];
        const overlap = data.filter(c => c.overlap).length;
        el('#speakerMap').innerHTML = groups.map((g,i) =>
          `<label>${esc(g)}<input maxlength="40" placeholder="화자명" value="화자 ${i+1}"></label>`
        ).join('') + (groups.length || overlap ? '<button class="small">빈칸에 후보 적용</button>' : '');
        status(`화자 후보 ${groups.length}개 · 동시 발화 후보 ${overlap}구간. 원음과 비교하세요.`);
        const apply = el('#speakerMap button');
        if (apply) apply.onclick = () => {
          const fields = dialog.querySelectorAll('#speakerMap input');
          const names = new Map(groups.map((g,i) => [g, fields[i].value.trim()]));
          data.forEach((c,i) => {
            if (c.overlap) labels[i].overlap = true;
            if (!labels[i].speaker.trim() && c.group) labels[i].speaker = names.get(c.group);
          });
          status('저장 전 각 구간의 이름과 동시 발화 여부를 확인하세요.');
          render();
        };
        render();
      }
    };
    dialog.onclick = e => {
      e.stopPropagation();
      const index = e.target.closest('.speakerLine')?.dataset.index;
      if (e.target.matches('.speakerLine button')) {
        const {start, end} = rows[index];
        post('play', {start, end});
      }
    };
    el('#speakerRows').oninput = e => {
      const entry = labels[e.target.closest('.speakerLine').dataset.index];
      if (e.target.type === 'checkbox') entry.overlap = e.target.checked;
      else entry.speaker = e.target.value;
      summary();
    };
    el('#speakerRename button').onclick = () => {
      const old = el('#speakerRename select').value, next = el('#speakerRename input');
      if (!old || !next.value.trim()) return status('기존 화자를 선택하고 새 이름을 입력하세요.');
      for (const label of labels) if (label.speaker.trim() === old) label.speaker = next.value.trim();
      next.value = '';
      status('이름을 변경했습니다. 내용을 확인한 뒤 저장하세요.');
      render();
    };
    el('#speakerPrev').onclick = () => { offset -= pageSize; render(); el('#speakerRows').scrollIntoView(); };
    el('#speakerNext').onclick = () => { offset += pageSize; render(); el('#speakerRows').scrollIntoView(); };
    el('#speakerAnalyze').onclick = () => post('suggestSpeakers',{id,sourceVersion,count:Number(el('select').value)});
    const input = el('input[type=file]');
    el('#speakerImport').onclick = () => input.click();
    input.onchange = async () => {
      const file = input.files[0];
      if (!file) return;
      input.value = '';
      if (file.size > 1048576) return status('RTTM 파일은 1MB까지 불러올 수 있습니다.');
      try {
        const rttm = await file.text();
        if (editor === current) post('suggestSpeakers',{id,sourceVersion,rttm});
      } catch { status('RTTM 파일을 읽지 못했습니다.'); }
    };
    el('#speakerSave').onclick = () => {
      saving = true;
      summary();
      post('saveSpeakers',{id,sourceVersion,labels});
    };
    el('#speakerCancel').onclick = close;
    dialog.oncancel = e => { e.preventDefault(); close(); };
    render();
    dialog.showModal();
  }

  function event(e) {
    if (e.type === 'prefs') enabled = !!e.speakerSupport;
    if (e.type === 'state' || (e.type === 'saved' && e.sessionId === doc.id) || (e.type === 'minutesSaved' && e.id === doc.id)) {
      version = e.sourceVersion || '';
      if (editor && (version !== editor.sourceVersion || (e.session && e.session.id !== editor.id))) editor.close();
    }
    if (e.type === 'speakerSuggestions' && editor && e.id === editor.id && e.sourceVersion === editor.sourceVersion) {
      editor.receive(e.candidates);
    }
    if (e.type === 'warning' || e.type === 'error') editor?.error(e.message);
  }
  return {tools, badge, open, event};
})();
