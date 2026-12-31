// Tauri controls. Track selection is temporary and never changes the ASR input.
const AsrPanel = (() => {
  const styles = {clean:'정리본 (Clean)', verbatim:'발화 그대로 (Verbatim)'};
  const sourceLabels = {mixed:'전체', microphone:'마이크', system:'Mac 소리'};
  let tracks = [], track = 'mixed';

  function options(compact = false) {
    if (!['koasr','koasr_balanced','koasr_high'].includes(opts.quality)) return '';
    const style = opts.transcriptMode === 'verbatim' ? 'verbatim' : 'clean';
    const choice = `<select data-opt="transcriptMode" aria-label="KoASR 전사 방식" title="다음 전사에 적용">
      ${Object.entries(styles).map(([k,v]) => `<option value="${k}" ${style === k ? 'selected':''}>${v}</option>`).join('')}</select>`;
    if (compact) return choice;
    const review = opts.quality === 'koasr_balanced'
      ? `<label title="용어가 자주 등장하면 대조 시간이 늘어날 수 있습니다. 자동 교정은 별도 설정입니다."><input type="checkbox" data-opt="reviewGlossary" ${opts.reviewGlossary === false ? '' : 'checked'}> 용어집 일치 구간도 Qwen으로 대조</label>` : '';
    return `<div class="asrOptions"><label>KoASR ${choice}</label>${review}</div>`;
  }

  function state(e) {
    const available = Array.isArray(e.tracks) ? e.tracks : [];
    tracks = e.session.separateTracks ? ['microphone','system'].filter(t => available.includes(t)) : [];
    if (e.session.id !== doc.id || !tracks.includes(track)) track = 'mixed';
  }

  function listen(value) {
    track = tracks.includes(value) ? value : 'mixed';
    if (playing) post('stop');
  }

  function play(data) {
    return track === 'mixed' || !doc.separateTracks || !tracks.includes(track)
      ? data : {...data, id:doc.id, track};
  }

  function sourcePicker() {
    if (!doc.separateTracks || doc.demo) return '';
    const options = ['mixed',...tracks].map(t =>
      `<option value="${t}" ${t === track ? 'selected' : ''}>${sourceLabels[t]}</option>`).join('');
    return `<div class="asrOptions">
      <label>재생 <select id="listenTrack" ${!tracks.length ? 'disabled' : ''}>${options}</select></label>
      <small>${tracks.length < 2 ? '일부 분리 파일을 열 수 없습니다. ' : ''}파형과 전사는 전체 소리를 사용합니다.</small>
      <button class="small" data-go="reveal">녹음 폴더</button></div>`;
  }

  function selectionReport(model) {
    const counts = model?.selectionReasons;
    if (!counts || doc.quality !== 'koasr_balanced') return '';
    const {selected, skipped, attempted} = model;
    if (![selected, skipped, attempted].every(n => Number.isSafeInteger(n) && n >= 0)
        || attempted > selected || selected + skipped === 0) return '';
    const total = selected + skipped;
    const reasons = {
      action: '동작·결정·담당', number: '수치·단위', term: '용어·약어', glossary: '용어집 추가',
      noSpeech: '빈 전사', sparse: '짧거나 깨진 전사', repeat: '반복', fallback: '주 모델 중단·미실행'
    };
    const labels = Object.entries(reasons)
      .filter(([key]) => Number.isSafeInteger(counts[key]) && counts[key] > 0)
      .map(([key, label]) => `${label} ${counts[key]}`);
    const ratio = (100 * attempted / total).toFixed(1);
    return `<p><b>Qwen 처리 ${attempted}/${total}구간 (${ratio}%)</b> · 대조 대상 ${selected}구간</p>
      ${labels.length ? `<p>선정 사유 (구간당 1개) · ${labels.join(' · ')}</p>` : ''}
      ${Number.isSafeInteger(counts.glossary) && counts.glossary > 0 ? '<small>용어집 추가는 다른 사유 없이 용어집 일치로 선정한 구간입니다.</small>' : ''}`;
  }

  function header(legacy, raw) {
    const stats = doc.asrStats;
    const sources = raw ? '' : sourcePicker();
    if (!Array.isArray(stats?.models) || !stats.models.length) return legacy + sources;
    const number = (n, format = String) => Number.isFinite(n) && n >= 0 ? format(n) : '—';
    const duration = n => number(n, ms => (ms / 1000).toFixed(1) + '초');
    const status = new Map([['ok','완료'],['skipped','건너뜀'],['failed','실패'],['unavailable','미설치']]);
    const models = stats.models.filter(Boolean).map(m =>
      `<tr><th scope="row">${esc(m.label)} <small>${status.get(m.status) || '—'}</small></th>
       <td>${duration(m.elapsedMs)}</td><td>${number(m.peakRssBytes, n => Math.round(n/1048576)+' MiB')}</td>
       <td>${number(m.selected)}</td><td>${number(m.actual)}</td><td>${number(m.missing)}</td><td>${number(m.skipped)}</td></tr>`).join('');
    const mode = doc.quality === 'qwen' ? '' :
      stats.models[0]?.actual === 0 ? (stats.models[1]?.actual > 0 ? ' · Qwen 단독' : '') :
      ' · ' + (doc.transcriptMode === 'verbatim' ? styles.verbatim : styles.clean);
    const checks = [stats.reviewGlossary && `용어집 일치 ${number(stats.glossaryMatches)}구간`,
      stats.repeatChecks > 0 && `이전 전사와 다름 ${number(stats.repeatChecks)}구간`,
      stats.coverageChecks > 0 && `누락 의심 ${number(stats.coverageChecks)}구간`,
      stats.quietChecks > 0 && `작은 소리 확인 ${number(stats.quietChecks)}구간`].filter(Boolean);
    return `<details class="asrReport"><summary>전사 ${duration(stats.elapsedMs)}${mode} · 모델별 통계</summary>
      <div><table><thead><tr><th>모델</th><th>시간</th><th>최대 RSS</th><th>대상</th><th>인식</th><th>빈 결과</th><th>제외</th></tr></thead>
      <tbody>${models}</tbody></table></div>
      ${selectionReport(stats.models[1])}
      ${checks.length ? `<p>${checks.join(' · ')}</p>` : ''}
      <small>모델별 시간에는 로딩이 포함됩니다. 최대 RSS는 전사 프로세스의 메모리 사용량입니다. 빈 결과에는 무음과 실행 실패도 포함될 수 있습니다.</small>
    </details>` + sources;
  }
  return {options, state, play, listen, header};
})();
