const RecentRecords = (() => {
  const el = id => document.getElementById(id);
  const menu = el('historyMenu'), rename = el('historyRename'), title = el('historyTitle');
  const save = rename.querySelector('[data-go=historySave]');
  const items = [...menu.querySelectorAll('[role=menuitem]')];

  function render() {
    const list = el('history');
    const focused = [...list.querySelectorAll('[data-go=historyMenu]')].indexOf(document.activeElement);
    list.innerHTML = historyList.map(x => {
      const active = doc.id === x.id, date = new Date(x.created * 1000);
      const label = x.title || '이름 없는 회의';
      const stamp = [date.getFullYear(), pad(date.getMonth()+1), pad(date.getDate())].join('.');
      return `<div class="historyRow ${active?'active':''}">
        <button data-go="load" data-value="${esc(x.id)}" title="${esc(label)}" aria-current="${active}">
          ${icon('sound')}<span class="entry">${esc(label)}
            <small>${stamp} · ${time(x.duration)}</small>
            ${x.recordingInterrupted || x.state==='raw' ? '<small>녹음 확인</small>' : ''}
          </span>
        </button>
        <button data-go="historyMenu" data-value="${esc(x.id)}" aria-label="${esc(label)} 기록 메뉴"
          title="기록 메뉴" aria-haspopup="menu" aria-controls="historyMenu" aria-expanded="false">⋯</button>
      </div>`;
    }).join('') || '<div class="placeholder">녹음하거나 가져온 파일이<br>여기에 표시됩니다.</div>';
    if (focused >= 0) {
      const buttons = list.querySelectorAll('[data-go=historyMenu]');
      (buttons[Math.min(focused, buttons.length - 1)] || document.querySelector('[data-go=new]')).focus();
    }
  }

  function show(button, record) {
    el('historyLabel').textContent = record.title || '이름 없는 회의';
    const rect = button.getBoundingClientRect();
    button.setAttribute('aria-expanded', 'true');
    menu.onclose = () => button.setAttribute('aria-expanded', 'false');
    menu.dataset.id = record.id;
    menu.showModal();
    menu.style.left = Math.max(8, rect.right - menu.offsetWidth) + 'px';
    menu.style.top = (rect.bottom + menu.offsetHeight + 8 < innerHeight ?
      rect.bottom + 4 : Math.max(8, rect.top - menu.offsetHeight - 4)) + 'px';
    items[0].focus();
  }

  window.addEventListener('resize', () => { if (menu.open) menu.close(); });
  menu.onclick = event => {
    if (event.target === menu) menu.close();
  };
  menu.onkeydown = event => {
    const index = items.indexOf(document.activeElement);
    const next = {ArrowDown:index+1, ArrowUp:index-1, Home:0, End:items.length-1}[event.key];
    if (next === undefined) return;
    event.preventDefault();
    items[(next + items.length) % items.length].focus();
  };
  title.oninput = () => { save.disabled = !title.value.trim(); };
  title.onkeydown = event => {
    if (event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      save.click();
    }
  };

  function handle(button) {
    const action = button.dataset.go;
    if (!['historyMenu','historyRename','historyReveal','historyTrash','historySave','reveal','trash'].includes(action)) return false;
    if (job || rec || document.querySelector('dialog[open]:not(#historyMenu):not(#historyRename)')) return true;
    if (editing !== null || el('renameField')?.getClientRects().length) {
      toast('수정 중인 내용을 먼저 저장하거나 취소하세요.');
      return true;
    }
    if (action === 'trash' || action === 'reveal') {
      if (menu.open || rename.open) return true;
      if (doc.id && !doc.demo) post(action, {sessionId:doc.id});
      else if (action === 'reveal') post('revealStorage');
      return true;
    }
    if (action === 'historySave') {
      if (!rename.open || !title.value.trim()) return true;
      rename.close();
      post('historyRename', {sessionId:rename.dataset.id, value:title.value.trim()});
      return true;
    }
    if (action === 'historyMenu') {
      const row = historyList.find(x => x.id === button.dataset.value);
      if (row) show(button, row);
      return true;
    }
    if (!menu.open) return true;
    menu.close();
    const row = historyList.find(x => x.id === menu.dataset.id);
    if (!row) return true;
    if (action === 'historyRename') {
      rename.dataset.id = row.id;
      title.defaultValue = title.value = row.title;
      title.oninput();
      rename.showModal();
      title.select();
    } else {
      post(action, {sessionId:row.id});
    }
    return true;
  }

  function receive(event) {
    if (['state','history','pending','recording','busy'].includes(event.type)) {
      if (menu.open) menu.close();
      if (rename.open) {
        const activeRename = event.type === 'state' && event.session.id === doc.id && event.session.title !== doc.title;
        const target = event.history?.find(row => row.id === rename.dataset.id);
        if (!(event.type === 'history' || activeRename) || target?.title !== title.defaultValue) rename.close();
      }
    }
    if (event.type === 'history') {
      historyList = event.history;
      render();
    }
  }
  return {render, handle, receive};
})();
