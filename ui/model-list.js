(function () {
  'use strict';

  const byId = id => document.getElementById(id);
  const host = byId('modelManager'), model = byId('model');
  const defaults = Array.from(model.options, o => o.value);
  const valid = id => typeof id === 'string' && /^[A-Za-z0-9][A-Za-z0-9._:/+@-]{0,199}$/.test(id);
  const limit = 500;
  const unique = ids => [...new Set(ids.filter(valid))].slice(0, limit);
  const working = () => typeof job !== 'undefined' && Boolean(job);
  let active = [], candidates = null, origin = '', authenticated = false;

  // Only fixed labels live in this template. Model IDs go through native option
  // text/value properties so a server response is never parsed as HTML.
  host.innerHTML = `
    <details style="padding:10px 13px;background:var(--base);border-radius:10px">
      <summary style="color:var(--dark);font-weight:600">모델 목록 관리 <span id="modelCount"></span></summary>
      <div class="inline" style="margin:10px 0">
        <button type="button" class="small danger" id="modelRemove">선택한 모델 삭제</button>
        <button type="button" class="small" id="modelReset">기본 목록 복원</button>
      </div>
      <small>목록을 변경해도 서버에는 영향이 없습니다.</small>
      <div class="inline" style="margin-top:12px">
        <input type="text" id="modelInput" aria-label="추가할 모델 ID" placeholder="모델 ID 직접 입력"
               autocomplete="off" autocapitalize="none" spellcheck="false"
               style="flex:1;font:12px ui-monospace,monospace;padding:8px 10px">
        <button type="button" class="small primary" id="modelAdd">추가</button>
      </div>
      <small id="modelFeedback" role="status" style="color:#a93b23"></small>
      <div class="inline" style="margin:12px 0 5px">
        <button type="button" class="small" id="modelsFetch">서버 목록 조회</button>
        <small id="modelStatus" role="status" style="margin:0"></small>
      </div>
      <div class="inline" id="modelResults" hidden style="margin-top:8px">
        <select id="modelPicker" aria-label="서버에서 조회한 모델" style="flex:1;min-width:0"></select>
        <button type="button" class="small primary" id="modelPick">선택 추가</button>
      </div>
    </details>`;
  model.style.maxWidth = '74%';
  const input = byId('modelInput'), picker = byId('modelPicker');
  const feedback = byId('modelFeedback'), status = byId('modelStatus');

  function options(select, ids, selected) {
    select.replaceChildren(...ids.map(id => new Option(id, id)));
    if (ids.includes(selected)) select.value = selected;
    select.title = select.value;
  }

  function results() {
    const available = (candidates || []).filter(id => !active.includes(id));
    options(picker, available, picker.value);
    byId('modelResults').hidden = !available.length;
    byId('modelsFetch').disabled = !origin || !authenticated;
    if (!origin || !authenticated) status.textContent = '조회하려면 사내 API 주소와 키를 등록하세요.';
    else if (!candidates) status.textContent = '목록에서 필요한 모델만 골라 추가합니다.';
    else if (!candidates.length) status.textContent = '조회된 모델이 없습니다. ID를 직접 입력하세요.';
    else status.textContent = available.length ? '추가할 수 있는 모델 ' + available.length + '개' : '조회한 모델이 모두 목록에 있습니다.';
  }

  function render(opts, hasKey) {
    if (origin !== (opts.baseURL || '') || !hasKey) candidates = null;
    origin = opts.baseURL || '';
    authenticated = Boolean(hasKey);
    active = opts.modelIDs === undefined ? defaults : unique(String(opts.modelIDs || '').split(/\r?\n/));
    options(model, active, opts.model);
    if (!active.length) {
      const empty = new Option('모델을 추가하세요', '');
      empty.disabled = true;
      model.add(empty);
      empty.selected = true;
      host.querySelector('details').open = true;
    }
    model.disabled = working() || !active.length;
    byId('modelRemove').disabled = !active.length;
    byId('modelCount').textContent = '· ' + active.length + '개';
    results();
  }

  function add(id) {
    if (working()) return;
    if (!valid(id)) feedback.textContent = '영문이나 숫자로 시작해 200자 이내로 입력하세요. 기호는 . _ : / + @ - 를 쓸 수 있습니다.';
    else if (active.includes(id)) feedback.textContent = '이미 목록에 있는 모델입니다.';
    else if (active.length >= limit) feedback.textContent = '모델은 500개까지 등록할 수 있습니다. 사용하지 않는 모델을 먼저 삭제하세요.';
    else {
      feedback.textContent = '';
      if (input.value.trim() === id) input.value = '';
      post('modelAdd', {value: id});
    }
  }

  input.oninput = () => { feedback.textContent = ''; };
  input.onkeydown = event => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      add(input.value.trim());
    }
  };
  byId('modelAdd').onclick = () => add(input.value.trim());
  byId('modelPick').onclick = () => { if (picker.value) add(picker.value); };
  byId('modelRemove').onclick = () => {
    if (!working() && active.includes(model.value)) post('modelRemove', {value: model.value});
  };
  byId('modelReset').onclick = () => { if (!working()) post('modelReset'); };
  byId('modelsFetch').onclick = () => {
    if (!working() && origin && authenticated) post('modelsFetch');
  };
  picker.onchange = () => { picker.title = picker.value; };
  function fetched(ids) {
    if (!origin || !authenticated) return;
    candidates = unique(Array.isArray(ids) ? ids : []);
    results();
  }
  window.ModelList = Object.freeze({render, fetched});
})();
