'use strict';

const Governance = (() => {
  const panel = document.createElement('details');
  panel.id = 'governance';
  const types = [
    ['audio', '녹음', 'hasAudio'],
    ['transcript', '전사문', 'hasText'],
    ['minutes', '회의록', 'hasMinutes']
  ];
  panel.innerHTML = `
    <summary>연결 제한 및 보관 검토 <span id="retentionCount"></span></summary>
    <fieldset disabled>
      <label for="allowedOrigins">사내 AI · Jira · n8n 허용 서버</label>
      <textarea id="allowedOrigins" maxlength="8192" rows="3" autocapitalize="off" spellcheck="false"
        placeholder="https://ai.example.org&#10;https://jira.example.org:8443"></textarea>
      <small>HTTPS 주소를 경로 없이 한 줄에 하나씩 입력하세요. 포트까지 일치해야 합니다. 비워 두면 서버를 제한하지 않습니다.</small>
      <label class="inline"><input id="blockDownloads" type="checkbox">모델 다운로드 및 복구 차단</label>
      <small id="downloadHint" hidden>배포자가 오프라인 설치만 허용했습니다.</small>
      <label class="inline"><input id="blockUpdates" type="checkbox">앱 업데이트 조회 및 다운로드 차단</label>
      <label for="updateRepository">GitHub 또는 GitHub Enterprise 저장소</label>
      <input id="updateRepository" type="url" maxlength="2048" required autocomplete="off" spellcheck="false">
      <small id="repoHint"></small>
      <h4>자료별 보관 검토 시점</h4>
      <small>녹음 또는 파일 가져오기부터 지난 일수를 기준으로 합니다. 0일은 알림 끔입니다. 검토 알림만으로는 자료가 이동하지 않습니다.</small>
      <div class="retentionGrid">${types.map(([id, name]) =>
        `<label>${name} · 일<input id="days-${id}" type="number" min="0" max="36500" step="1" required value="0"></label>`
      ).join('')}</div>
      <h4>오래된 회의 정리</h4>
      <label class="inline"><input id="autoTrash" type="checkbox">앱 시작 시 오래된 회의를 Mac 휴지통으로 이동</label>
      <label for="autoTrashDays">마지막 변경 후 보관 일수</label>
      <input id="autoTrashDays" type="number" min="1" max="36500" step="1" required disabled value="90">
      <small>녹음과 분리 트랙, 전사문, 회의록, Markdown을 포함한 회의 폴더 전체를 옮깁니다. 가져온 외부 원본은 유지합니다. 녹음 중단·일부 전사·게시 결과 미확인 기록은 제외합니다.</small>
      <small id="autoTrashReport" role="status"></small>
      <details id="keepOptions">
        <summary>자동 이동에서 제외할 회의 <span id="keepCount"></span></summary>
        <div id="keepRecords"></div>
      </details>
      <div class="settingRow"><small id="policyStatus" role="status"></small>
        <button type="button" id="resetGovernance" class="small">되돌리기</button>
        <button type="button" id="saveGovernance" class="small primary">연결 및 보관 설정 저장</button>
      </div>
      <ul id="retentionReview" aria-label="보관 검토 대상"></ul>
    </fieldset>`;
  const field = name => panel.querySelector('#' + name);
  const updates = document.getElementById('updates');
  updates.before(panel);
  let saved, history = [], dirty = false, saving = false;
  const keep = new Set();
  function renderKeep() {
    const list = field('keepRecords');
    list.replaceChildren();
    if (!history.length) list.textContent = '보관 중인 회의가 없습니다.';
    for (const doc of history) {
      const label = document.createElement('label');
      const check = document.createElement('input');
      check.type = 'checkbox';
      check.value = doc.id;
      check.checked = keep.has(doc.id);
      const date = new Date(1000 * doc.created).toLocaleString('ko-KR');
      label.append(check, document.createTextNode((doc.title || '회의') + ' · ' + date));
      list.append(label);
    }
  }
  function review() {
    if (!saved) return;
    field('autoTrashDays').disabled = !field('autoTrash').checked;
    field('keepCount').textContent = history.filter(doc => keep.has(doc.id)).length + '건';
    const list = field('retentionReview');
    const items = [];
    const now = Date.now() / 1000;
    for (const doc of history) {
      const age = Math.floor((now - doc.created) / 86400);
      const due = types.filter(([id,, present]) => doc[present] && saved.retentionDays[id] > 0 && age >= saved.retentionDays[id]);
      if (!due.length) continue;
      const item = document.createElement('li');
      item.textContent = `${doc.title || '회의'} · ${age}일 경과 · ${due.map(t => t[1]).join(', ')}`;
      items.push(item);
    }
    list.replaceChildren(...items);
    field('retentionCount').textContent = items.length ? `검토할 기록 ${items.length}건` : '';
    field('policyStatus').textContent = dirty ? '저장 전 변경 사항이 있습니다.' :
      items.length ? '원본은 기록 목록에서 확인하세요. 휴지통으로 옮기면 해당 회의의 모든 자료가 함께 이동합니다.' : '검토할 기록이 없습니다.';
    field('saveGovernance').disabled = field('resetGovernance').disabled = !dirty || saving;
  }
  function reset() {
    if (!saved) return;
    dirty = saving = false;
    panel.querySelector('fieldset').disabled = false;
    field('allowedOrigins').value = saved.allowedOrigins;
    field('updateRepository').value = saved.updateRepository;
    field('updateRepository').readOnly = !!saved.repositoryPinned;
    field('repoHint').textContent = saved.repositoryPinned ? '이 앱의 배포자가 지정한 저장소입니다.' :
      '저장소 이름까지 입력하세요. 바꾼 후에는 업데이트를 다시 확인하세요.';
    field('blockDownloads').disabled = !!saved.modelDownloadsPinned;
    field('downloadHint').hidden = !saved.modelDownloadsPinned;
    for (const key of ['blockDownloads','blockUpdates']) field(key).checked = saved[key];
    for (const [key] of types) field('days-' + key).value = saved.retentionDays[key];
    field('autoTrash').checked = saved.autoTrashDays > 0;
    field('autoTrashDays').value = saved.autoTrashDays || 90;
    field('autoTrashReport').textContent = saved.autoTrashReport || '';
    keep.clear();
    for (const id of saved.autoTrashExempt || []) keep.add(id);
    renderKeep();
    review();
  }
  panel.oninput = ({target}) => {
    if (field('keepRecords').contains(target)) {
      if (target.checked) keep.add(target.value);
      else keep.delete(target.value);
    }
    dirty = true;
    review();
  };
  panel.ontoggle = () => { if (panel.open) review(); };
  field('resetGovernance').onclick = reset;
  field('saveGovernance').onclick = () => {
    for (const input of panel.querySelectorAll('input, textarea')) if (!input.reportValidity()) return;
    const retentionDays = Object.fromEntries(types.map(([id]) => [id, field('days-' + id).valueAsNumber]));
    saving = true;
    panel.querySelector('fieldset').disabled = true;
    review();
    post('saveGovernance', {
      allowedOrigins:field('allowedOrigins').value, updateRepository:field('updateRepository').value.trim(),
      blockDownloads:field('blockDownloads').checked, blockUpdates:field('blockUpdates').checked, retentionDays,
      ...(saved.autoTrashDays !== undefined || field('autoTrash').checked || keep.size ? {
        autoTrashDays:field('autoTrash').checked ? field('autoTrashDays').valueAsNumber : 0,
        autoTrashExempt:[...keep]
      } : {})
    });
  };
  document.getElementById('prefs').addEventListener('close', reset);
  function receive(e) {
    if (e.type === 'prefs' && e.opts?.retentionDays) {
      saved = e.opts;
      updates.toggleAttribute('data-network-blocked', !!saved.blockUpdates);
      if (!dirty || saving) reset();
    } else if (e.type === 'state' || e.type === 'history') {
      history = e.history || [];
      renderKeep();
      review();
    } else if (e.type === 'minutesSaved') {
      history = history.map(doc => doc.id === e.id ? {...doc, hasMinutes:true} : doc);
      review();
    } else if (saving && ['warning','error'].includes(e.type)) {
      saving = false;
      panel.querySelector('fieldset').disabled = false;
      review();
    }
  }
  return { receive };
})();
