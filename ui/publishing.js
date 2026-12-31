'use strict';

// Credentials never pass through this WebView. The Mac prompts for them separately.
const Publishing = (() => {
  const el = id => document.getElementById(id);
  const button = action => document.querySelector('[data-go="' + action + '"]');
  const docs = window.DuetingDocs;
  const prefsFields = {baseURL:'jiraURL',project:'projectKey',issueType:'issueType',
                       n8nURL:'n8nURL',jiraCredentialId:'jiraCredentialId'};
  const editor = el('minutesDialog'), preview = el('wikiDialog');
  const source = el('sourceKind'), text = el('documentText');
  const draftHint = el('draftHint'), defaultHint = draftHint.textContent;
  const summary = el('issueSummary'), body = el('issueBody');
  let config = {}, changed = false, receipt = '', session = '', draft = '', original = '', previous = null;
  let wiki = null, published = false;
  let revision = '', opened = '', markdownError = '', minutesStale = false, savedStale = false;
  let review = MinutesReview.normalize(), savedReview = '', requesting = false;
  let run = null, stats = null;
  const queue = el('minutesReview');
  const runPanel = el('draftStats');
  function showStats(record, failed=false) {
    runPanel.hidden=!record?.attempts?.length;
    runPanel.open=false;
    if(runPanel.hidden) return;
    const seconds=ms=>(ms/1000).toFixed(1)+'초';
    const outcomes={ok:'응답',timeout:'시간 초과',busy:'혼잡',limit:'호출 한도',error:'오류',cancelled:'중단'};
    let part=0, retries=0, switches=0, previousModel;
    const lines=record.attempts.map(a=>{
      if(a.attempt===1) part++;
      else if(a.model===previousModel) retries++;
      else switches++;
      previousModel=a.model;
      return part+'구간 '+a.attempt+'차 · '+a.model+' · '+outcomes[a.outcome]+' · '+seconds(a.elapsedMs);
    });
    const label=failed?'미완료':record.revision?'수정':'초안';
    runPanel.querySelector('summary').textContent=label+' '+seconds(record.elapsedMs)+' · '+part+'구간 · 요청 '+lines.length+'회 · 재시도 '+retries+'회 · 모델 전환 '+switches+'회';
    runPanel.querySelector('div').textContent=lines.join('\n');
  }
  function ready() {
    if(!run)return;
    if(run.stats===stats) {
      stats.elapsedMs+=Math.max(0,Date.now()-run.readyAt);
      showStats(stats);
    } else showStats(run.stats,true);
    run=null;
  }
  const pendingCount = () => review.tasks.length + review.items.length;
  const custom = new Map();
  const evidence = new Map();
  const enabled = () => ['direct','n8n'].includes(config.mode);
  const canPublish = () => enabled() && (config.mode === 'n8n' ? config.hasHook : config.hasToken);
  const sourceNames = {minutes:'회의록',final:'전사문',a:'전사 원문 A',b:'전사 원문 B'};
  const selected = () => source.value === 'minutes';
  const hasMinutes = () => !!docs.render({minutes:draft},'minutes','md') &&
    draft.split('\n').some(line=>!/^\s*(?:#{1,3} .+|- (일시|참석자)[:：] *(?:미기재)?)?\s*$/.test(line));
  const dirty = () => original !== draft || savedReview !== JSON.stringify(review);
  const canSave = () => !!draft.trim() && (hasMinutes() || pendingCount()>0 || (original===draft && (dirty() || markdownError))) &&
    !(minutesStale && pendingCount());
  const allowed = () => session && session === doc.id && !doc.demo && doc.rows?.length;
  const outdated = () => !allowed() || opened !== revision;
  const targetLabel = () => config.mode === 'n8n' ? 'n8n 경유' : '직접 연결';

  function settingsForm() {
    const mode = el('jiraMode').value;
    el('jiraFields').hidden = mode === 'off';
    el('relayFields').hidden = mode !== 'n8n';
    el('jiraApplyRow').hidden = !changed;
    el('jiraAuth').hidden = changed || mode === 'off';
    el('patState').textContent = config.hasToken ? '이 서버의 키체인 토큰 사용' : '등록된 토큰 없음';
    el('patButton').textContent = config.hasToken ? '토큰 교체' : '토큰 등록';
    button('jiraForget').hidden = !config.hasToken;
    el('patRow').hidden = mode === 'n8n' && !!config.jiraCredentialId && !config.hasToken;
    el('jiraCAFile').textContent = config.caFile || '기본 신뢰 인증서 사용';
    el('relaySetup').hidden = mode !== 'n8n';
    el('relayState').textContent = config.workflowId ?
      'ID ' + config.workflowId + (config.hasHook ? ' · 웹훅 연결 설정됨' : ' · 웹훅 키 없음') :
      '이 프로젝트와 이슈 유형 전용으로 만듭니다.';
    button('n8nSetup').hidden = !!config.workflowId;
    button('n8nSetup').disabled = !(config.hasToken || config.jiraCredentialId);
    button('n8nForget').hidden = !config.workflowId;
    button('jiraCheck').disabled = !canPublish();
  }
  function resetForm() {
    changed = false;
    el('jiraMode').value = config.mode || 'off';
    for(const [key,id] of Object.entries(prefsFields)) el(id).value = config[key] || '';
    el('quickPost').checked = config.quick === '1';
    settingsForm();
  }
  function prefs(settings) {
    config = settings || {};
    if(!changed) resetForm();
    el('issueBtn').hidden = !enabled();
    el('issueBtn').textContent = receipt ? 'Jira · 등록됨' : 'Jira';
  }
  function noteChange() {
    changed = true;
    settingsForm();
  }
  el('jiraPanel').addEventListener('input',noteChange);
  el('jiraPanel').addEventListener('change',noteChange);
  el('prefs').addEventListener('close',resetForm);

  function warnings() {
    const items = [docs.coverage(doc,source.value)];
    if(outdated()) items.push('기록이 변경됐습니다. 편집기를 다시 열어 주세요.');
    if(selected() && markdownError) items.push('Markdown 저장 실패 · 다시 저장하세요.');
    if(selected() && minutesStale) items.push(pendingCount() ?
      '전사문 변경됨 · 초안을 다시 작성하거나 이전 후보를 제외하세요.' :
      '이 회의록이 현재 전사문과 일치하는지 확인하고 다시 저장하세요.');
    if(selected() && docs.partitionTasks(draft).hidden) items.push('확인 필요 후속 작업은 Jira에서 제외됩니다. 확인한 행만 후속 작업으로 옮기세요.');
    if(selected() && pendingCount()) items.push('검토 중 '+pendingCount()+'건은 본문에서 제외됩니다.');
    if(selected() && (draft.includes('〔원문 대조 필요〕') ||
      draft.split('〔근거 ').slice(1).some(part=>!part.includes('〕') || evidence.get(part.split('〕',1)[0])?.length!==1))) {
      items.push('원문 대조 필요');
    }
    if(dirty()) items.push('저장하지 않은 회의록');
    if(doc.rows?.some(r=>pending(r)||!r.text?.trim())) items.push('재확인할 구간이 있습니다.');
    if(doc.rows?.some(r=>r.speakerOverlap)) items.push('동시 발화 구간을 확인하세요.');
    if(['a','b'].includes(source.value) && doc.rows?.some(r=>!r[source.value]?.trim())) items.push('인식하지 못한 구간이 있습니다.');
    return items.filter(Boolean).join(' · ');
  }
  function quickAllowed() {
    return canPublish() && config.quick==='1' && revision && !receipt && !published && !custom.size &&
      doc.state==='done' && !warnings() && (!selected() || !!doc.minutes);
  }
  function playSource(row) {
    if(!job && !outdated() && !minutesStale) post('play',{start:row.start,end:row.end});
  }
  function resolve(action,i) {
    if(job || requesting || !selected() || outdated())return;
    if(action==='accept') {
      if(minutesStale)return;
      const next = MinutesReview.includeTask(draft,review.tasks[i]);
      if(next.length>text.maxLength) {draftError('본문을 줄인 뒤 다시 추가하세요.');return}
      draft=text.value=next;
    }
    const key = action==='discard'?'items':'tasks';
    review={...review,[key]:review[key].filter((_,n)=>n!==i)};
    draftStatus(action==='accept'?'후속 작업을 본문에 추가했습니다. 저장 전입니다.':'검토 목록에서 제외했습니다. 저장 전입니다.');
    resumeEditing();
    refresh();
  }
  function showEvidence(typing) {
    const hint=el('sourceHint');
    if(!selected()) {
      queue.hidden=true;
      return;
    }
    if(outdated()) {
      hint.replaceChildren();
      hint.hidden=true;
      queue.replaceChildren();
      queue.hidden=true;
      return;
    }
    if(!typing) MinutesReview.showQueue(queue,review,evidence,doc.rows,minutesStale,playSource,resolve);
    MinutesReview.showEvidence(hint,minutesStale?'':draft,evidence,doc.rows,playSource);
  }
  function refresh({typing=false}={}) {
    const have = !selected() || hasMinutes();
    button('minutesDraft').disabled = requesting || outdated() || !hasKey || !opts.model;
    button('minutesRevise').disabled = button('minutesDraft').disabled || !have;
    button('saveMinutes').hidden = !selected();
    button('saveMinutes').disabled = !canSave() || outdated();
    button('previewWiki').disabled = !have || outdated() || (selected() && !docs.render({minutes:draft},'minutes','jira'));
    button('quickPublish').hidden = !quickAllowed();
    button('quickPublish').disabled = !have;
    button('previousDraft').hidden = previous === null;
    el('priorColumn').hidden = !selected() || previous === null;
    el('previousText').value = previous?.draft || '';
    el('docDestination').textContent = enabled() ? config.project + ' · ' + config.issueType + ' · ' + targetLabel() : '이 Mac에 저장 · Jira 연동 꺼짐';
    el('lastIssue').hidden = !receipt;
    el('lastIssue').textContent = receipt + ' 열기';
    el('saveState').textContent = warnings() || (!selected() ? '자동 저장된 전사문' :
        doc.minutes ? '로컬 회의록 저장됨' : '직접 작성하거나 AI로 초안을 만드세요.');
    el('usedModel').textContent = outdated() ? '전사문 변경됨 · 편집기를 다시 열어 주세요.' :
      !opts.model ? '설정에서 사내 모델을 선택하세요.' : !hasKey ? '설정에서 사내 API 키를 등록하세요.' :
      opts.model + (requesting?' · 요청 중':' · 작성 가능');
    showEvidence(typing);
  }
  function draftStatus(message) {
    draftHint.classList.remove('warning');
    draftHint.setAttribute('role','status');
    draftHint.textContent=message;
  }
  function draftError(message='') {
    if(!message && draftHint.textContent===defaultHint) return;
    draftHint.classList.toggle('warning',!!message);
    if(message) draftHint.setAttribute('role','alert');
    else draftHint.removeAttribute('role');
    draftHint.textContent = message || defaultHint;
  }
  function resumeEditing() {
    el('discardNotes').hidden=true;
    el('docFooter').hidden=false;
  }
  function showSource() {
    resumeEditing();
    const notes = selected();
    el('documentHeading').textContent = notes ? '회의록 편집' : '전사문';
    el('draftControls').hidden = !notes;
    el('sourceHint').hidden = notes;
    el('sourceHint').textContent = source.value === 'final' ?
      '재확인할 구간 ' + doc.rows.filter(pending).length + '개 · 전사문을 수정하려면 편집기를 닫고 해당 구간을 선택하세요.' :
      '모델 ' + source.value.toUpperCase() + '의 인식 원문입니다. 직접 확정하거나 추천받은 문장은 반영하지 않습니다.';
    el('editorTitle').textContent = notes ? '로컬 Markdown' : sourceNames[source.value] + ' · Markdown';
    text.readOnly = !notes;
    text.value = notes ? draft : docs.render(doc,source.value,'md');
    text.scrollTop = 0;
    refresh();
  }
  function start(viaJira) {
    if(!doc.id || doc.demo || !doc.rows?.length) return;
    session = doc.id;
    opened = revision;
    minutesStale=savedStale;
    previous = null; wiki = null; published = false; custom.clear();
    evidence.clear();
    for(const row of doc.rows) {
      if(!Number.isFinite(row.start) || row.start<0 || !Number.isFinite(row.end) || row.end<=row.start) continue;
      const stamp = time(row.start,true);
      if(!evidence.has(stamp)) evidence.set(stamp,[]);
      evidence.get(stamp).push(row);
    }
    draft = original = doc.minutes || docs.template(doc);
    stats=doc.minutesStats || null;
    showStats(stats);
    review = MinutesReview.normalize(doc.minutesReview);
    savedReview = JSON.stringify(review);
    requesting=false;
    el('instruction').value = '';
    for(const key of ['a','b']) source.querySelector('option[value="'+key+'"]').disabled = !doc.rows.some(row=>row[key]?.trim());
    source.value = 'minutes';
    showSource();
    editor.showModal();
    if(viaJira && hasMinutes()) wikiPreview();
    else if(viaJira) toast('회의록을 작성하거나 위에서 전사문을 선택하세요.');
  }
  function closeEditor(force=false) {
    if(requesting)return;
    if((dirty() || custom.size) && !force) {
      el('discardNotes').hidden = false; el('docFooter').hidden = true; return;
    }
    editor.close();
    evidence.clear();
    el('sourceHint').replaceChildren();
    queue.replaceChildren();
    review=MinutesReview.normalize();
    savedReview='';
    draftError();
    text.value = el('previousText').value = el('instruction').value = summary.value = body.value = '';
    run=stats=null;
    session = draft = original = ''; previous = wiki = null; custom.clear();
  }
  function leavePreview() {
    if(wiki && !published) {
      if(summary.value !== wiki.summary || body.value !== wiki.description) {
        custom.set(wiki.kind, {summary:summary.value,description:body.value,content:wiki.content});
      } else custom.delete(wiki.kind);
    }
    preview.close();
    refresh();
  }
  editor.oncancel = ev => {ev.preventDefault();if(!job) closeEditor()};
  preview.oncancel = ev => {ev.preventDefault();if(!job) leavePreview()};
  source.onchange = showSource;
  el('instruction').oninput = () => draftError();
  text.oninput = () => {
    if(!selected()) return;
    draftError();
    draft = text.value;
    resumeEditing();
    refresh({typing:true});
  };
  function prepared() {
    const kind = source.value, content = docs.render({...doc, minutes:draft,minutesStale},kind,'jira');
    if(!content) return null;
    return {kind,content,summary:('['+sourceNames[kind]+'] '+doc.title).replace(/[\r\n]+/g,' ').slice(0,255),description:content};
  }
  // Show only the headings, bullets and tables emitted by our formatter.
  // Never evaluate user-edited wiki macros, links, HTML or external resources.
  function displayWiki(reading) {
    const paper = el('wikiPaper');
    body.hidden = reading; paper.hidden = !reading;
    for(const [id,active] of [['wikiRead',reading],['wikiEdit',!reading]]) {
      el(id).classList.toggle('on',active);
      el(id).setAttribute('aria-pressed',String(active));
    }
    paper.replaceChildren();
    if(!reading)return;
    const put = (parent,tag,value) => {
      const node = document.createElement(tag);
      if(value)node.textContent=value.replace(/\\([^\p{L}\p{N}\s])/gu,'$1');
      parent.append(node);return node;
    };
    let table = null, list = null;
    for(const line of body.value.split('\n')) {
      if(!line.trim()) {table = list = null;continue}
      if(line.startsWith('|') && line.endsWith('|')) {
        list = null;
        if(!table)table = put(paper,'table');
        const row = put(table,'tr'), head = line.startsWith('||') && line.endsWith('||');
        const fields = head ? line.slice(2,-2).split('||') : line.slice(1,-1).split(/(?<!\\)\|/);
        fields.forEach(value=>put(row,head?'th':'td',value.trim()));
        continue;
      }
      table = null;
      if(line.startsWith('* ')) {
        if(!list)list = put(paper,'ul');
        put(list,'li',line.slice(2));
        continue;
      }
      list = null;
      const heading = /^(h[1-3])\. (.+)$/.exec(line);
      if(heading)put(paper,heading[1],heading[2]);
      else if(/^\*\d+:\d\d:\d\d.*\*$/.test(line))put(paper,'b',line.slice(1,-1));
      else put(paper,'p',line);
    }
    paper.scrollTop = 0;
  }
  el('wikiRead').onclick = () => displayWiki(true);
  el('wikiEdit').onclick = () => displayWiki(false);
  function previewControls() {
    el('wikiCount').textContent = body.value.length.toLocaleString('ko-KR') + '자';
    button('publish').disabled = outdated() || !canPublish() || !summary.value.trim() || !body.value.trim();
    button('wikiCopy').disabled = !body.value.trim();
  }
  summary.oninput = body.oninput = previewControls;
  function wikiPreview() {
    const next = prepared();
    if(!next || (selected() && !hasMinutes())) return;
    published = false;
    wiki = next;
    const changedWiki = custom.get(wiki.kind);
    const use = changedWiki && changedWiki.content === wiki.content ? changedWiki : wiki;
    summary.value = use.summary; body.value = use.description;
    el('issueDestination').textContent = enabled() ? config.target :
      '로컬 미리보기 · 설정에서 Jira 연동을 켜면 이슈를 등록할 수 있습니다.';
    el('issueHelp').textContent = [warnings(),changedWiki && changedWiki.content !== wiki.content ?
      '원문이 바뀌어 새로 변환했습니다. 기존 게시용 수정 내용이 반영되지 않았으니 다시 확인하세요.' : receipt ? receipt + ' 이슈가 이미 있습니다. 다시 등록하면 새 이슈가 만들어집니다.' :
      !canPublish() ? '지금은 마크업을 복사할 수 있습니다.' : '등록 전 프로젝트의 열람 범위와 내용을 확인하세요.'].filter(Boolean).join(' ');
    displayWiki(false);
    previewControls();
    preview.showModal();
    body.scrollTop = 0;
  }
  function sendIssue(quick) {
    if(outdated() || !canPublish() || (quick ? !quickAllowed() : !preview.open || wiki?.kind!==source.value)) return;
    const content = quick ? prepared() : {summary:summary.value,description:body.value};
    if(!content || !content.summary.trim() || !content.description.trim()) return;
    post('publish',{id:session, source:source.value,sourceVersion:opened,target:config.target, summary:content.summary.trim(), description:content.description, quick});
  }
  function onClick(action) {
    if(action==='prefsDone' && !changed){el('prefs').close();return true}
    if(action==='jiraSettings' || action==='prefsDone') {
      const settings = {mode:el('jiraMode').value, quick:el('quickPost').checked?'1':'0'};
      for(const [key,id] of Object.entries(prefsFields)) settings[key] = el(id).value.trim();
      post('jiraSettings',{settings});return true;
    }
    if(action==='minutes' || action==='issue'){start(action==='issue');return true}
    if(action==='openMarkdown'){post(action,{id:doc.id});return true}
    if(!allowed() && !['leaveMinutes','discardMinutes','keepEditing','backEditor'].includes(action)) return false;
    switch(action) {
      case 'leaveMinutes':closeEditor();break;
      case 'keepEditing':resumeEditing();break;
      case 'discardMinutes':closeEditor(true);break;
      case 'saveMinutes':
        if(!outdated() && selected() && canSave() && !requesting) {
          post(action,{id:session,value:draft,sourceVersion:opened,...(stats?{minutesStats:stats}:{}),...(pendingCount()?{minutesReview:review}:{})});
        }
        break;
      case 'minutesDraft':case 'minutesRevise':
        if(selected() && !outdated() && !requesting) {
          draftError();
          run=null;
          requesting=true;
          refresh();
          post(action,{id:session,instruction:el('instruction').value,...(opened?{sourceVersion:opened}:{}),
            ...(action==='minutesRevise'?{value:draft}:{})});
        }
        break;
      case 'previousDraft':
        if(previous!==null && !requesting && !outdated()){
          const current={draft,review,minutesStale,stats};
          ({draft,review,minutesStale,stats}=previous);
          previous=current;
          showStats(stats);
          draftStatus('편집 내용과 검토 목록을 복원했습니다.');
          showSource();
        }
        break;
      case 'previewWiki':wikiPreview();break;
      case 'backEditor':leavePreview();break;
      case 'wikiCopy':post(action,{id:session,value:body.value});break;
      case 'quickPublish':sendIssue(true);break;
      case 'publish':sendIssue(false);break;
      default:return false;
    }
    return true;
  }
  function event(e) {
    if(e.type==='state' || e.type==='saved' || (e.type==='minutesSaved' && doc.id===e.id)){
      revision=e.sourceVersion || '';
      savedStale=e.minutesStale ?? (e.type!=='minutesSaved' && !!doc.minutes);
      if(!editor.open || e.type==='minutesSaved') minutesStale=savedStale;
      if(e.type==='state') markdownError='';
      if(e.type==='minutesSaved') {
        markdownError=e.markdownError || '';
        doc.minutes=e.minutes;
        doc.minutesReview=e.minutesReview;
        doc.minutesStats=e.minutesStats;
        if(session===e.id) opened=revision;
      }
      if(editor.open && outdated()) {
        refresh();
        if(preview.open) {
          el('issueHelp').textContent=warnings();
          previewControls();
        }
      }
    }
    if(e.type==='state' && !allowed())requesting=false;
    if(e.type==='state'||e.type==='jiraConfigured'){
      receipt=e.posted||'';
      if(e.type==='jiraConfigured')resetForm();
      prefs(config);
    }
    if(e.type==='published'){
      published=true; receipt=e.key; custom.delete(source.value); prefs(config);
      if(preview.open)leavePreview();
      if(editor.open)refresh();
      toast(e.key+' 이슈를 등록했습니다.');
    }
    if(!editor.open || session!==e.id) return;
    if(!allowed()) return;
    if(e.type==='minutesRun' && requesting) run=e;
    if(['minutesError','minutesCancelled','draft'].includes(e.type)) {
      requesting=false;
      editor.querySelector('.modalBody').scrollTop=0;
      if(e.type==='minutesError') draftError(e.message);
      else if(e.type==='minutesCancelled') draftStatus('전송을 취소했습니다. 편집 내용은 그대로 유지됩니다.');
      else if(outdated() || (e.sourceVersion && e.sourceVersion!==opened)) {
        draftError('전사문이 변경되어 새 초안을 적용하지 않았습니다. 편집기를 다시 열어 주세요.');
      } else if(!e.minutes?.trim()) {
        draftError('빈 응답입니다. 기존 내용을 유지했습니다. 다시 작성해 주세요.');
      } else {
        previous=(!pendingCount() && draft===docs.template(doc)) ? null : {draft,review,minutesStale,stats};
        draft=e.minutes;
        stats=run?.stats || null;
        showStats(stats);
        review=MinutesReview.normalize(e.minutesReview);
        minutesStale=false;
        queue.replaceChildren();
        const models=e.draftModels?.length?' · 사용 모델 '+e.draftModels.join(' · '):'';
        draftStatus((pendingCount()?'초안 준비 · 검토할 항목 '+pendingCount()+'건':'초안 작성 완료')+' · 저장 전입니다.'+models);
        source.value='minutes';
        return showSource();
      }
      refresh();
      if(e.type==='minutesError') el('saveState').textContent='다시 시도하거나 기존 내용을 직접 편집하세요.';
    }
    if(e.type==='minutesSaved'){
      original=e.minutes;
      savedReview=JSON.stringify(MinutesReview.normalize(e.minutesReview));
      if(markdownError) draftError(markdownError);
      else draftStatus(dirty()?'저장 후 추가 편집한 내용이 있습니다.':'회의록.md를 이 Mac에 저장했습니다.');
      refresh();
    }
  }
  return {event,prefs,onClick,ready};
})();
