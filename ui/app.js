
'use strict';
const $=id=>document.getElementById(id);
const esc=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const paths={
 plus:'M5 12h14M12 5v14', book:'M4 4h6c1 0 2 1 2 2v14c0-1-1-2-2-2H3V4zM12 6q0-2 2-2h7v14h-7q-2 0-2 2',
 folder:'M3 7V5q0-1 1-1h6l2 3h8q1 0 1 1v10q0 2-2 2H5q-2 0-2-2zM3 10h18',
 settings:'M4 6h4m4 0h8M4 12h10m4 0h2M4 18h2m4 0h10M12 6a2 2 0 1 0 -4 0a2 2 0 1 0 4 0M18 12a2 2 0 1 0 -4 0a2 2 0 1 0 4 0M10 18a2 2 0 1 0 -4 0a2 2 0 1 0 4 0',
 lock:'M6 10h12q1 0 1 1v9H5v-9q0-1 1-1M8 10V7a4 4 0 0 1 8 0v3M12 14v2',
 file:'M4 5q0-2 2-2h8l5 5v11q0 2-2 2H6q-2 0-2-2zM14 3v6h5M8 15h7m-3.5-3.5v7',
 x:'M6 6l12 12M6 18L18 6', play:'M7 4l12 8-12 8z', pause:'M8 5v14M16 5v14',
 cpu:'M6 5h12q1 0 1 1v12q0 1-1 1H6q-1 0-1-1V6q0-1 1-1M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3M9 9h6v6H9z',
 spark:'M10 3q1 8 9 9-8 1-9 9-1-8-8-9 7-1 8-9zM19 2v6m-3-3h6',
 copy:'M8 8h12v13H8zM4 16V3h12', trash:'M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15m-8 4v7m4-7v7',
 export:'M12 16V3M7 8l5-5 5 5M4 14v6h16v-6', sound:'M3 9v6m5-10v14m4-17v20m4-15v10m5-8v6',
 edit:'M4 16L16 4l4 4L8 20H4zM13 7l4 4', down:'M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4',
 check:'M4 12l5 5L20 6', mic:'M8 6a4 4 0 0 1 8 0v6a4 4 0 0 1-8 0zM5 11v1a7 7 0 1 0 14 0v-1M12 19v3'
};
const icon=name=>`<svg width="100%" height="100%" viewBox="0 0 24 24" fill="${name==='play'?'currentColor':'none'}" stroke="currentColor" stroke-width="${name==='pause'?3:1.75}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${paths[name]}"/></svg>`;
document.querySelectorAll('[data-icon]').forEach(el=>el.innerHTML=icon(el.dataset.icon));
const native=window.webkit?.messageHandlers?.native;
const qualities={high:['정확도 우선','Cohere Transcribe 2','Qwen3-ASR 1.7B','5.04'],standard:['균형','Cohere Transcribe 2','Qwen3-ASR 0.6B','3.58'],light:['경량','Transcribe 2 Nano','Qwen3-ASR 0.6B','1.58']};
const languages={ko:'한국어',en:'영어',auto:'자동 감지'};
const statuses={check:'확인 필요',match:'일치',manual:'직접 확정',solo:'단독 전사',single:'한쪽만 인식',empty:'인식 안 됨',suggested:'AI 추천'};
const hasProposal=r=>r.status!=='manual'&&typeof r.glossarySuggestion==='string'&&!!r.glossarySuggestion&&r.glossarySuggestion!==r.text;
const pending=r=>hasProposal(r)||!['manual','match','solo'].includes(r.status);
const pad=x=>String(x).padStart(2,'0');
function time(t,full=false){
  const n=Math.max(0,Math.floor(t||0));
  return (full||n>=3600?pad(Math.floor(n/3600))+':':'')+pad(Math.floor(n/60)%60)+':'+pad(n%60);
}
const stamp=sec=>new Date(sec*1000).toLocaleDateString('ko-KR',{year:'numeric',month:'short',day:'numeric'});
let scrubbing=false;
let doc={},historyList=[],opts={quality:qualities.koasr?'koasr':'high',language:'ko',model:$('model').value,glossary:''};
let ready={},hasKey='',rec=false,job='',filter='all',query='',playing=false,position=0,editing=null,toastTimer;
const meter=Array(112).fill(0);
function toast(t){
  const el=$('toast');
  clearTimeout(toastTimer);el.textContent=t;el.hidden=false;
  const top=document.querySelector('#wikiDialog[open],#prefs[open]') || document.querySelector('#minutesDialog[open]');
  (top||document.body).append(el);
  toastTimer=setTimeout(()=>{el.hidden=true;document.body.append(el)},3400);
}
function warning(t){
  if(document.querySelector('dialog[open]')){toast(t)}
  const line=document.createElement('div');line.className='warning';
  line.innerHTML=`<span>${esc(t)}</span><button class="icon" aria-label="알림 닫기">${icon('x')}</button>`;
  line.lastChild.onclick=()=>line.remove();$('notices').prepend(line);
  if($('notices').children.length>8)$('notices').lastChild.remove();
}
function post(action,data={}){
  if(action==='play'&&typeof AsrPanel!=='undefined')data=AsrPanel.play(data);
  if(native){native.postMessage({action,...data});return}
  if(action==='opt'){opts[data.key]=data.value;renderPrefs();return}
  if(action==='new'){receive({type:'state',history:[],session:{}});return}
  if(action==='stop')return;
  toast('미리보기 화면입니다. 실제 작업은 설치한 Dueting 앱에서 실행하세요.');
}
function illustration(){
 let bars='';
 for(let i=0;i<87;i++){
   const x=5+5.88*i, d=Math.abs(i-43);
   if(d<10)continue;
   const env=.68*Math.exp(-((d-15)**2)/57)+.36*Math.exp(-((d-30)**2)/22);
   const h=Math.max(3,3+env*(55+45*Math.sin(i*2.45)+26*Math.cos(i*1.83)));
   bars+=`<rect x="${x}" y="${63-h/2}" width="3.3" height="${h}" rx="1.65" fill="${i<43?'#159788':'#6970c4'}" opacity="${.25+env}"/>`;
 }
 $('illustration').innerHTML=`<svg viewBox="0 0 520 126">${bars}<circle cx="260" cy="63" r="57" fill="#f2f9f7"/><circle cx="260" cy="63" r="47" fill="#dff3ef"/><circle cx="260" cy="63" r="36" fill="#08776c"/><g transform="translate(242 45) scale(1.5)" stroke="white" fill="none" stroke-width="1.7" stroke-linecap="round"><path d="${paths.mic}"/></g><circle cx="287" cy="39" r="6.5" fill="#ff917b" stroke="#e2f4ef" stroke-width="3"/></svg>`;
}
function renderHistory(){
 if(typeof RecentRecords!=='undefined')return RecentRecords.render();
 $('history').innerHTML=historyList.map(x=>`<button class="${doc.id===x.id?'active':''}" data-go="load" data-value="${esc(x.id)}">${icon('sound')}<div class="entry">${esc(x.title)}<small>${stamp(x.created)} · ${time(x.duration)}${x.recordingInterrupted||x.state==='raw'?' · 녹음 확인':''}</small></div></button>`).join('')||'<div class="placeholder">녹음하거나 가져온 파일이<br>여기에 표시됩니다.</div>';
}
function originalMode(){
 return qualities[doc.quality] || (typeof archived!=='undefined' && archived[doc.quality]) || qualities.high || qualities.koasr;
}
function modeSelect(){
 return `<label class="modeLabel" title="다음 녹음과 가져온 파일에도 선택한 모드가 적용됩니다.">기본 전사 모드 <select class="modeSelect" data-opt="quality">${Object.entries(qualities).map(([k,v])=>`<option value="${k}" ${k===opts.quality?'selected':''}>${v[0]}</option>`).join('')}</select></label>`;
}
function modeState(){
 const q=qualities[opts.quality]||qualities.koasr||qualities.high,dual=!!q[2];
 const complete=ready.a&&(!dual||ready.b), available=ready.a||(dual&&ready.b);
 return {q,dual,complete,available,partial:available&&!complete};
}
function config(place){
 const {q,dual,complete,available,partial}=modeState();
 const label=(k,s)=>`<div class="modelName"><span class="letter ${k}">${k.toUpperCase()}</span>${s}<span class="mini ${ready[k]?'ok':''}">${ready[k]?'준비됨':'미설치'}</span></div>`;
 const modes=['koasr','koasr_balanced','koasr_high'];
 const quick=qualities.koasr&&place!=='prefs';
 const choices=quick?`<div class="modeChoices" role="radiogroup" aria-label="KoASR 기본 전사 모드">${modes.map(k=>
   `<label class="${opts.quality===k?'active':''}"><input type="radio" data-opt="quality" name="mode-${place}" value="${k}" ${opts.quality===k?'checked':''}>${qualities[k][0]}<small>${qualities[k][4]}</small></label>`
 ).join('')}</div>`:'';
 const koFirst=modes.includes(opts.quality);
 const repair=complete&&place==='prefs'&&qualities.koasr&&!opts.blockDownloads;
 const prepare=opts.blockDownloads?'<span class="modeHint">오프라인 · 모델 폴더를 선택하세요.</span>':`<button class="small ${place!=='home'?'primary':''}" data-go="prepare">${icon('down')}${repair?'모델 검사 및 복구':'모델 받기'}</button>`;
 const offline=place==='prefs'&&(koFirst&&!ready.a)?
   '<p class="modeHint">오프라인 설치 시 아래에서 koasr-nano-450m의 상위 폴더를 선택하세요.</p>':'';
 const hint=partial?`현재 ${ready.a?'A':'B'}만 설치되어 대조할 수 없습니다.`:
   opts.quality==='qwen'?'기술 용어가 많은 회의의 초안을 Qwen으로만 작성합니다. 숫자와 단위는 원음으로 확인하세요.':
   opts.quality==='koasr_high'?'KoASR 원문을 먼저 표시합니다. Qwen과 다르면 원음을 듣고 확정하세요.':
   ['balanced','koasr_balanced'].includes(opts.quality)?'숫자, 약어, 인식 누락 등이 의심되는 구간만 Qwen으로 다시 전사합니다.':'';
 const info=complete?`${languages[opts.language]} · ${q[4]||'이 Mac에서 순서대로 전사합니다.'}`:
   `${dual?'두 모델 합계':'모델 용량'} 약 ${q[3]} GB · ${opts.blockDownloads?'로컬 설치 전용':opts.mirrorActive?'내부 모델 저장소':'Hugging Face'}`;
 const start=partial?'설치된 한 모델만 사용':qualities.koasr?`${q[0]} 시작`:'두 모델로 전사';
 return `<div class="config">
 <div class="configTop"><strong>로컬 전사 모델</strong><div>${modeSelect()}${place==='prefs'?'':`<button class="icon" title="전사 설정" data-go="settings">${icon('settings')}</button>`}</div></div>
 ${place==='doc'&&quick?'<small>여기서 모드를 바꾸면 다음 녹음과 가져온 파일에도 적용됩니다.</small>':''}
 ${choices}
 ${typeof AsrPanel!=='undefined'?AsrPanel.options():''}
 <div class="modelPair">${label('a',q[1])}${dual?label('b',q[2]):''}</div>
 ${hint?`<p class="modeHint">${hint}</p>`:''}${offline}
 ${repair?'<p class="modeHint">검사 후 손상된 파일만 다시 받습니다.</p>':''}
 <div class="configBottom"><div>${info}</div>
 <div class="inline">${!complete||repair?prepare:''}${place==='doc'&&available?`<button class="small primary" data-go="transcribe">${start}</button>`:''}${place==='prefs'?'<button class="small" data-go="status">다시 확인</button>':''}${place==='home'&&complete?`<button class="small" data-go="settings">용어집 편집</button>`:''}</div></div></div>`;
}
function renderPrefs(){
 $('homeConfig').innerHTML=config('home');
 $('modelConfig').innerHTML=config('prefs');
 if(doc.id&&!doc.rows?.length&&doc.state!=='raw')$('docConfig').innerHTML=config('doc');
 for(const k of ['language','model','glossary','baseURL'])if(document.activeElement!==$(k))$(k).value=opts[k]||'';
 $('models').textContent=opts.models||'기본 · Dueting/Models';
 $('caFile').textContent=opts.caFile||'기본 신뢰 인증서 사용';
 $('keyState').textContent=hasKey?hasKey+' 사용 중':'등록된 키 없음';
 $('keyBtn').textContent=hasKey?'키 교체':'키 등록';
 $('keyBtn').hidden=hasKey==='환경 변수';$('forgetBtn').hidden=hasKey!=='키체인';$('pingBtn').disabled=!hasKey;
 ModelList.render(opts,hasKey);
 $('pingBtn').disabled=!hasKey||!opts.model;
 if(doc.rows?.length)renderTools();
}
function paint(el,values,pct=1,color='#11867a'){
 if(!el.clientWidth)return;
 const scale=Math.min(window.devicePixelRatio||1,2), w=el.clientWidth,h=el.clientHeight;
 if(el.width!==w*scale||el.height!==h*scale){el.width=w*scale;el.height=h*scale}
 const ctx=el.getContext('2d');ctx.setTransform(scale,0,0,scale,0,0);ctx.clearRect(0,0,w,h);
 const n=Math.min(values.length,Math.floor(w/3.6)),dx=w/n;
 ctx.lineWidth=Math.max(1.3,dx*.57);ctx.lineCap='round';
 for(let i=0;i<n;i++){
   const a=Math.max(.018,values[Math.floor(i*values.length/n)]||0);
   ctx.strokeStyle=i/n<pct?color:'#b0c9c5';
   ctx.beginPath();ctx.moveTo(dx*(i+.5),h*(.5-.43*a));ctx.lineTo(dx*(i+.5),h*(.5+.43*a));ctx.stroke();
 }
}
function playback(){
 $('now').textContent=time(position);$('seek').value=position;
 $('playButton').innerHTML=icon(playing?'pause':'play');
 paint($('wave'),doc.peaks||[],position/(doc.duration||1));
}
function view(name){
 if(name==='home'&&recordButton){
   captureReady(!job);
   if($('home').hidden)resetCapture();
 }
 for(const s of ['home','document','rec'])$(s).hidden=s!==name;
 $('crumb').textContent=({home:'새 기록',document:doc.demo?'대조 예시':'회의 기록',rec:'녹음'})[name];
 if(!native)$('crumb').textContent+=' · 미리보기';
 $('docTools').hidden=name!=='document'||doc.demo;
 for(const b of document.querySelectorAll('aside button'))b.disabled=name==='rec';
}
function renderDoc(reset=true){
 if(reset){filter='all';query='';editing=null;position=0;playing=false;$('workspace').scrollTop=0}
 renderHistory();
 if(!doc.id){view('home');return}
 view('document');
 const raw=doc.state==='raw';
 const q=originalMode();
 const skipped=doc.rows.filter(r=>r.bSkipped).length;
 const stats=doc.asrStats;
 const engines=Array.isArray(stats?.models)&&stats.models.length?
   [q[1],q[2]].filter((name,i)=>name&&stats.models[i]?.actual>0).join(' / '):
   [q[1],skipped===doc.rows.length?'':q[2]].filter(Boolean).join(' / ');
 const retry=stats?.fallback;
 const outcome=({started:'시도',recovered:'인식 성공',empty:'빈 결과',load_failed:'모델 로드 실패',decode_failed:'재인식 실패'})[retry?.outcome];
 const summary=Number.isFinite(stats?.elapsedMs)?`<small class="asrStats">전사 ${(stats.elapsedMs/1000).toFixed(1)}초 · A 인식 ${doc.rows.filter(r=>r.a).length}/${doc.rows.length}구간${q[2]&&skipped<doc.rows.length?` · B 인식 ${doc.rows.filter(r=>r.b).length}/${doc.rows.length-skipped}구간`:''}${retry&&typeof outcome==='string'?` · Q8 → BF16 ${outcome} (${Number(retry.elapsedMs)}ms)`:''}</small>`:'';
 const bSource=$('sourceKind').querySelector('[value=b]');
 bSource.textContent=skipped&&skipped<doc.rows.length?'B 전사 원문 · 대조 구간만':'B 전사 원문';
 $('docHead').innerHTML=`<div class="titleRow"><h1>${esc(doc.title)}</h1>${doc.demo?'':`<button title="제목 변경" class="icon" data-go="rename">${icon('edit')}</button>`}</div>
 <small>${doc.demo?'연습용 문장입니다. 변경은 저장되지 않으며 원음은 없습니다.':`${stamp(doc.created)} · ${time(doc.duration)}${doc.rows?.length?` · ${q[0]} · ${engines} · ${languages[doc.language]||''}`:''}`}</small>
 ${typeof AsrPanel!=='undefined'?AsrPanel.header(summary,raw):summary}
 ${doc.recordingInterrupted&&!raw?'<p class="captureAlert" role="alert">녹음이 중단되어 일부만 복구했습니다. 마지막 발언이 있는지 확인하세요.</p>':''}
 ${doc.state==='partial'?'<p>중단 시점까지 저장한 결과입니다. 다시 전사하면 처음부터 진행합니다.</p>':''}`;
 $('player').hidden=raw||doc.demo;
 $('duration').textContent=time(doc.duration);$('seek').max=doc.duration||1;playback();
 $('docConfig').innerHTML=raw?'<p>녹음이 예기치 않게 끝났습니다. 저장된 구간이 있으면 복구할 수 있습니다.</p><br><button class="primary" data-go="retry">오디오 준비</button>':doc.rows.length?'':config('doc');
 for(const b of $('docTools').querySelectorAll('button'))b.disabled=!doc.rows.length&&b.dataset.go!=='trash';
 renderTools();renderRows();
}
function renderTools(){
 const rows=doc.rows||[], left=rows.filter(pending).length;
 if(!rows.length){$('tools').innerHTML='';return}
 const check=rows.filter(r=>r.status==='suggested').length;
 const proposed=rows.filter(hasProposal).length;
 const tabs=[['all','전체',rows.length],['pending','재확인',left],['suggested','AI 추천',check]];
 if(proposed)tabs.push(['terms','용어 제안',proposed]);
 else if(filter==='terms')filter='all';
 const solo=rows.filter(r=>r.bSkipped).length;
 const corrected=rows.filter(r=>typeof r.beforeGlossary==='string').length;
 const vocabulary=(!doc.demo&&qualities.koasr&&(opts.localGlossary||corrected||proposed))?
   `<div class="toolRow glossary-tools"><small>로컬 용어 교정 · ${corrected}개 구간</small>
    ${opts.localGlossary?'<button class="small" data-go="applyGlossary">현재 용어집 적용</button>':''}
    ${corrected||proposed?'<button class="small" data-go="undoGlossary">교정 되돌리기</button>':''}
    <small>직접 확정한 문장과 회의록은 유지됩니다.</small></div>`:'';
 const review=solo===rows.length?'':`<button class="small primary" data-go="${hasKey&&opts.model?'review':'settings'}">${icon('spark')}${hasKey&&opts.model?'사내 AI로 대조':'사내 AI 설정'}</button>
 <span class="dim">${esc(opts.model)}</span>`;
 const {available,partial}=modeState();
 const retry=qualities.koasr&&!available?opts.blockDownloads?'<small>모델 폴더를 선택하세요.</small>':'<button class="small" data-go="prepare">모델 받기</button>':
   `<button class="small" data-go="transcribe">다시 전사${partial?` · ${ready.a?'A':'B'}만`:''}</button>`;
 const info=solo?`전체 ${rows.length}개 구간 중 ${solo}개는 ${esc((originalMode())[1])} 단독 전사입니다.`:
   left?'재확인 구간에는 AI 추천도 포함됩니다. 추천이 없으면 A를 우선 표시합니다.':'모든 구간이 일치하거나 직접 확정되었습니다.';
 $('tools').innerHTML=(!doc.demo?`<div class="toolRow">${review}
 ${typeof StyleComparison!=='undefined'?StyleComparison.tools():''}
 <button class="icon" data-go="settings" title="설정">${icon('settings')}</button><span class="spacer"></span>
 ${qualities.koasr?`<div class="asrRetry">${modeSelect()}${typeof AsrPanel!=='undefined'?AsrPanel.options(true):''}${retry}</div>`:retry}</div>`:'')+
 `<div class="toolRow">${tabs.map(([key,title,n])=>`<button class="pill ${filter===key?'on':''}" data-filter="${key}">${title} ${n}</button>`).join('')}<span class="spacer"></span><input type="search" placeholder="전사문 검색" aria-label="전사문 검색" id="query" value="${esc(query)}"></div>`+
 `<small>${info}</small>`+vocabulary+Speakers.tools();
 $('query').disabled=editing!==null;
 $('query').oninput=e=>{query=e.target.value;renderRows()};
}
function diff(a,b){
 if(a===b)return esc(a);
 const x=a.split(/(\s+)/),y=b.split(/(\s+)/);
 if(x.length*y.length>90000)return esc(a);
 const m=Array.from({length:x.length+1},()=>new Uint16Array(y.length+1));
 for(let i=x.length-1;i>=0;i--)for(let j=y.length-1;j>=0;j--)
   m[i][j]=x[i]===y[j]?m[i+1][j+1]+1:Math.max(m[i+1][j],m[i][j+1]);
 let i=0,j=0,html='';
 while(i<x.length){
   if(x[i]===y[j]){html+=esc(x[i++]);j++}
   else if(j===y.length||m[i+1][j]>=m[i][j+1]){const token=x[i++];html+=token.trim()?`<mark>${esc(token)}</mark>`:esc(token)}
   else j++;
 }
 return html;
}
function renderRows(){
 const draft=editing===null?null:$('rows').querySelector('textarea')?.value;
 const matches=(doc.rows||[]).filter(r=>{
   if(r.id===editing)return true;
   const visible=filter==='all'||(filter==='pending'?pending(r):filter==='terms'?hasProposal(r):r.status===filter);
   return visible&&[r.a,r.b,r.text,r.glossarySuggestion].some(t=>String(t??'').toLowerCase().includes(query.trim().toLowerCase()));
 });
 if(!matches.length){$('rows').innerHTML=doc.rows?.length?'<p>해당하는 구간이 없습니다.</p>':'';return}
 const q=originalMode();
 $('rows').innerHTML=matches.map(r=>{
   const choice=(k,other,label)=>`<div class="candidate ${r.text===r[k]?'chosen':''}"><b><span class="letter ${k}">${k.toUpperCase()}</span>${label}</b><div>${!r[k]?'인식 결과 없음':r.bSkipped?esc(r[k]):diff(r[k],r[other])}</div>${r[k]?`<button class="small" data-pick="${k}">${k.toUpperCase()}로 확정</button>`:''}</div>`;
   const idx=Number(r.id);
   return `<article class="segment" data-id="${idx}"><div class="segmentTop">
   ${doc.demo?`<span class="time">${time(r.start)}</span>`:`<button title="해당 구간 재생" class="time" data-go="segment">${icon('play')}${time(r.start)} – ${time(r.end)}</button>`}
   <span class="tag ${esc(r.status)}">${esc(statuses[r.status]||'확인 필요')}</span>${Speakers.badge(r)}
   <span class="spacer"></span><button class="small" data-go="edit">${icon('edit')}수정</button></div>
   ${typeof r.beforeGlossary==='string'?`<small class="glossary-change">용어 교정 · 교정 전 ${esc(r.beforeGlossary)}</small>`:''}
   <div class="result">${esc(r.text||'인식 결과 없음')}</div>
   ${hasProposal(r)?`<div class="glossary-proposal"><span>용어 제안 · 미적용</span>
     <div>${diff(r.glossarySuggestion,r.text)}</div>
     <button class="small" data-go="reviewTerm">제안 검토</button></div>`:''}
   <div class="editing" hidden></div>
   <details ${pending(r)?'open':''}><summary>${r.bSkipped?'전사 원문':'원문 대조'} · ${esc(r.reason)}${r.glossaryCheck?' · 용어집 일치':''}${r.status==='suggested'&&r.reviewModel?' · '+esc(r.reviewModel):''}</summary>
   <div class="candidates${r.bSkipped?' solo':''}">${choice('a','b',q[1])}${r.bSkipped?'':choice('b','a',q[2])}</div></details></article>`;
 }).join('');
 if(editing!==null)editRow(editing,draft);
}
function editRow(id,text){
 const article=document.querySelector(`article[data-id="${Number(id)}"]`);
 if(!article){editing=null;return}
 editing=id;
 $('query').disabled=true;
 article.querySelector('.result').hidden=true;
 const el=article.querySelector('.editing');el.hidden=false;
 el.innerHTML=`<textarea aria-label="수정할 문장" rows="3"></textarea><div class="editActions">${qualities.koasr?'<button class="small" data-go="maskText">민감정보 가리기</button>':''}<button class="small" data-go="undo">취소</button><button class="small primary" data-go="save">수정 확정</button></div>`;
 el.querySelector('textarea').value=text;
 el.querySelector('textarea').focus();
}
function commit(row,value){
 const text=value.trim();
 if(!text){toast('확정할 문장을 입력하세요.');return}
 if(doc.demo){receive({type:'saved',sessionId:doc.id,row:{...row,text,status:'manual',reason:'직접 확정한 예시입니다.'}});return}
 post('edit',{sessionId:doc.id,id:row.id,value:text});
}
function demo(){
 if(playing)post('stop');
 const rows=[
 ['스토리지 증설 일정부터 확인하겠습니다.','스토리지 증설 일정부터 확인하겠습니다.','match','두 전사문이 일치합니다.'],
 ['가산 센터에 서버를 15대 추가합니다.','가산 센터에 서버를 50대 추가합니다.','check','숫자나 단위가 다릅니다. 원음을 확인하세요.'],
 ['오픈 서치의 롤오버 조건을 확인해 주세요.','OpenSearch의 롤오버 조건을 확인해 주세요.','suggested','사내 모델이 B 원문을 추천했습니다.'],
 ['오늘은 설정을 변경합니다.','오늘은 설정을 변경하지 않습니다.','check','긍정·부정이나 동작이 다를 수 있습니다.']
 ].map(([a,b,status,reason],id)=>({a,b,id,start:id*6,end:id*6+6,text:status==='suggested'?b:a,status,reason}));
 doc={id:'demo',title:'인프라 운영 회의',quality:qualities.koasr?'koasr_high':'high',demo:true,duration:24,rows};renderDoc();
}
function settings(){if(!rec&&!job&&!$('prefs').open)$('prefs').showModal()}
let minutesTimer, minutesStarted, minutesPart;
function minutesWait(stage, waitMs=0, switching=false){
 clearInterval(minutesTimer);
 const start=performance.now();
 minutesStarted??=start;
 $('stage').textContent=stage;
 const tick=()=>{
   const now=performance.now();
   const seconds=Math.floor((now-minutesStarted)/1000);
   const remaining=Math.max(0, Math.ceil((waitMs-now+start)/1000));
   const next=waitMs?remaining+(switching?'초 후 모델 전환':'초 후 자동 재시도'):'';
   $('detail').textContent=[minutesPart,seconds+'초 경과',next].filter(Boolean).join(' · ');
 };
 tick();
 minutesTimer=setInterval(tick,1000);
}
function busy(next){
 clearInterval(minutesTimer);
 minutesStarted=null;
 minutesPart='';
 job=next;
 captureReady(!job);
 const write=['jiraCreate','n8nCreate','n8nSetup'].includes(job);
 document.querySelector('#busyDialog [data-go=cancel]').hidden=write;
 if(!job||job==='status'){
   if($('busyDialog').open)$('busyDialog').close();
 }else{
   $('stage').textContent=({compareStyles:'KoASR 전사 방식 비교 중',suggestSpeakers:'화자 후보 분석 중',prepare:'모델 준비 중',import:'녹음 파일 가져오는 중',ping:'연결 확인 중',transcribe:'전사 준비 중',review:'사내 AI 대조 중',minutesDraft:'초안 작성 · 전송 확인 중',minutesRevise:'회의록 수정 · 전송 확인 중',modelsFetch:'서버 모델 목록 조회 중',
    jiraCheck:'Jira 연결 확인 중',n8nCheck:'n8n 경유 연결 확인 중',n8nSetup:'워크플로우 생성 중',jiraCreate:'Jira 등록 중',n8nCreate:'n8n으로 Jira 등록 중'})[job]||'준비 중';
   $('progress').removeAttribute('value');$('detail').textContent=write?'중복 등록 방지를 위해 응답을 기다리고 있습니다.':'';
   if(!$('busyDialog').open)$('busyDialog').showModal();
 }
 document.querySelectorAll('[data-opt], #language, #model, #glossary, #baseURL').forEach(b=>b.disabled=!!next);
 ModelList.render(opts,hasKey);
 document.body.classList.toggle('loading',job==='status');
}
let maskRequest=null, maskNonce=0;
const systemToggle=$('systemAudio');
const recordButton=systemToggle&&document.querySelector('#home [data-go=record]');
function captureReady(ready){
 if(!recordButton)return;
 recordButton.disabled=!ready;
 $('recordLabel').textContent=ready?'녹음 시작':'준비 중';
 document.querySelector('#home [data-go=inputDevice]').disabled=!ready;
}
function resetCapture(){
 $('roomAudio').checked=true;
 captureMode();
}
function captureMode(){
 const system=systemToggle.checked;
 $('roomHint').hidden=system;
 $('meetHint').hidden=!system;
 $('captureNotice').hidden=!system;
 $('trackOption').hidden=!system;
 $('separateTracks').checked=system;
 captureFiles();
}
function captureFiles(){
 $('captureFiles').textContent=!systemToggle.checked?'마이크 녹음 1개 · WAV':
   $('separateTracks').checked?'혼합본, 마이크, Mac 소리 · WAV 3개 · 시간당 약 346 MB':
   '마이크와 Mac 소리 혼합본 1개 · WAV';
}
if(systemToggle){
 $('roomAudio').onchange=systemToggle.onchange=captureMode;
 $('separateTracks').onchange=captureFiles;
 resetCapture();
}
const micModes=new Map([['standard','표준'],['voiceIsolation','음성 분리'],['wideSpectrum','와이드 스펙트럼']]);
function showInputLevels(e){
 if(!$('captureInputs'))return;
 $('recordMic').textContent=e.inputDevice||'확인 불가';
 $('micMode').textContent=e.type==='pending'?'확인 중':micModes.get(e.micMode)||'확인 불가';
 $('isolationNotice').hidden=e.systemAudio===true||e.micMode!=='voiceIsolation';
 $('systemInput').hidden=!e.systemAudio;
 for(const id of ['micLevel','systemLevel']){
   const bar=$(id),label=bar.nextElementSibling,level=e[id];
   const available=!e.paused&&Number.isFinite(level)&&level>=0&&level<=1;
   bar.hidden=!available;
   label.hidden=available;
   if(available)bar.value=level;
   else label.textContent=e.paused?'일시정지':e.type==='pending'?'입력 대기':'확인 불가';
 }
}
window.receive=function receive(e){
 if(typeof Governance!=='undefined')Governance.receive(e);
 if(typeof RecentRecords!=='undefined')RecentRecords.receive(e);
 Speakers.event(e);
 if(typeof StyleComparison!=='undefined')StyleComparison.event(e);
 if(e.type==='state'&&typeof AsrPanel!=='undefined')AsrPanel.state(e);
 if(e.type==='masked'){
   if(!maskRequest||maskRequest.nonce!==e.nonce)return;
   const {field,before}=maskRequest;maskRequest=null;
   if(!field.isConnected||field.value!==before||field.readOnly||!field.getClientRects().length)return;
   if(before===e.text){toast('가릴 항목을 찾지 못했습니다. 전송 전 직접 확인하세요.');return}
   field.value=e.text;field.dispatchEvent(new Event('input',{bubbles:true}));field.focus();return;
 }
 switch(e.type){
   case 'prefs':opts=e.opts;ready=e.ready;hasKey=e.keySource;renderPrefs();Publishing.prefs(e.jira);break;
   case 'modelList':ModelList.fetched(e.ids);break;
   case 'minutesRun':case 'draft':case 'minutesCancelled':case 'minutesError':case 'minutesSaved':case 'published':case 'jiraConfigured':Publishing.event(e);break;
   case 'state':{
     const same=doc.id===e.session.id&&doc.quality===e.session.quality;historyList=e.history;doc=e.session;rec=false;
     renderDoc(!same);Publishing.event(e);break;
   }
   case 'busy':busy(e.job);if(!e.job)Publishing.ready();break;
   case 'minutesRetry':{
     const label=e.waitMs?e.reason:e.switching?'모델 전환 · 응답 대기 중':'사내 모델 응답 대기 중 · 재시도 1/1';
     const model=e.waitMs&&e.switching?'다음 모델 · '+e.model:e.model;
     if(minutesStarted!=null)minutesWait([label,model].filter(Boolean).join(' · '),e.waitMs,e.switching);
     break;
   }
   case 'progress':$('stage').textContent=e.stage;
     if(job==='minutesDraft' || job==='minutesRevise') {
       $('progress').removeAttribute('value');
       const part=e.stage.match(/(\d+)\/(\d+)$/);
       if(part)minutesPart=+part[2]>1?'구간 '+part[0]:'';
       minutesWait(e.stage.startsWith('사내 모델')?'사내 모델 응답 대기 중 · '+opts.model:e.stage);
       break;
     }
     if(job!=='prepare'||e.progress>0)$('progress').value=e.progress;
     $('detail').textContent=job==='prepare'?'첫 다운로드에는 몇 분 이상 걸릴 수 있습니다.':`${Math.round(e.progress*100)}%`;
     break;
   case 'count':$('detail').textContent=`${e.total}개 구간 중간 저장`;break;
   case 'inputDevice':if($('defaultMic'))$('defaultMic').textContent=e.name||'확인 불가';break;
   case 'pending':
     showInputLevels(e);
     if($('captureHealth'))$('captureHealth').textContent=e.systemAudio?'마이크와 Mac 소리 접근 권한을 확인합니다.':'';
     rec=true;view('rec');
     $('recTitle').textContent='마이크 권한 확인 중';
     $('recTime').textContent='00:00:00';
     meter.fill(0);paint($('meter'),meter);$('pauseBtn').disabled=true;break;
   case 'recording':
     if(!rec){rec=true;view('rec')}
     showInputLevels(e);
     $('recTitle').textContent=e.paused?'일시정지':e.separateTracks?'마이크와 Mac 소리 분리 녹음 중':e.systemAudio?'마이크와 Mac 소리 녹음 중':'마이크 녹음 중';
     if($('captureHealth'))$('captureHealth').textContent=[e.silenceSeconds>=30?'무음 '+e.silenceSeconds+'초 · 입력을 확인하세요.':'',Number.isFinite(e.diskSeconds)?'남은 저장 공간 약 '+Math.floor(e.diskSeconds/60)+'분':''].filter(Boolean).join(' · ');$('recTime').textContent=time(e.seconds,true);
     $('pauseBtn').disabled=false;$('pauseBtn').textContent=e.paused?'녹음 재개':'일시정지';
     meter.push(e.level);meter.shift();paint($('meter'),meter,1,e.paused?'#b4bfbe':'#14877c');break;
   case 'recorded':rec=false;$('recTitle').textContent='녹음 저장 완료';break;
   case 'playback':playing=e.playing;if(!scrubbing){position=e.seconds;playback()}break;
   case 'saved':{
     if(e.sessionId!==doc.id)return;
     const i=doc.rows.findIndex(r=>r.id===e.row.id);if(i<0)return;
     doc.rows=doc.rows.map((r,n)=>n===i?e.row:r);Publishing.event(e);
     if(editing===e.row.id){
       if($('rows').querySelector('textarea')?.value.trim()!==e.row.text)return;
       editing=null;
     }
     renderTools();renderRows();toast(doc.demo?'예시 문장을 확정했습니다.':'수정한 문장을 저장했습니다.');break;
   }
   case 'notice':toast(e.message);break;
   case 'recordError':rec=false;view('home');warning(e.message);break;
   case 'playError':playing=false;playback();warning(e.message);break;
   case 'warning':case 'error':
     if(!rec)captureReady(!job);
     warning(e.message);break;
 }
};
let singleAction=false;
document.addEventListener('click',e=>{
 if(e.detail===1){
   singleAction=e.target.id==='historyMenu'||!!e.target.closest(
     '[data-review], [data-go=record], [data-go=historyMenu], #historyMenu button, #historyRename button'
   );
 }else if(e.detail>1&&singleAction){
   e.preventDefault();
   e.stopPropagation();
 }
},true);
document.addEventListener('click',e=>{
 const b=e.target.closest('button');if(!b)return;
 const action=b.dataset.go;
 if(action==='close'){b.closest('dialog').close();return}
 if(typeof RecentRecords!=='undefined'&&RecentRecords.handle(b))return;
 if(job&&action!=='cancel'){return}
 if(editing!==null && (b.dataset.filter||['speakers','compareStyles','new','demo','load','transcribe','review','applyGlossary','undoGlossary','export','copy','rename','trash','minutes','issue','openMarkdown'].includes(action))){toast('수정 중인 문장을 먼저 확정하거나 취소하세요.');return}
 if(action==='speakers'){Speakers.open();return}
 if(action==='compareStyles'&&typeof StyleComparison!=='undefined'){StyleComparison.open();return}
 if(action==='new'&&systemToggle)resetCapture();
 if(action==='record'&&recordButton)recordButton.disabled=true;
 if(action==='record'&&systemToggle?.checked){
   const separate=$('separateTracks').checked;
   resetCapture();
   post('record',separate?{systemAudio:true,separateTracks:true}:{systemAudio:true});return
 }
 if(action==='maskText'){
   const field=b.dataset.target?$(b.dataset.target):b.closest('.editing')?.querySelector('textarea');
   if(!field||field.readOnly||!field.getClientRects().length){toast('편집할 본문을 먼저 여세요.');return}
   maskRequest={field,before:field.value,nonce:++maskNonce};
   post('maskText',{nonce:maskNonce,value:field.value});return
 }
 if(action && Publishing.onClick(action))return;
 if(b.dataset.filter){filter=b.dataset.filter;editing=null;renderTools();renderRows();return}
 if(b.dataset.export){$('exportDialog').close();post('export',{value:b.dataset.export});return}
 const el=b.closest('article'),row=el?doc.rows.find(r=>r.id===Number(el.dataset.id)):null;
 if(b.dataset.pick){if(editing!==null){toast('수정 중인 문장을 먼저 확정하거나 취소하세요.');return}commit(row,row[b.dataset.pick]);return}
 switch(action){
   case 'transcribe':post(action,qualities.koasr?{id:doc.id}:{value:''});break;
   case 'demo':demo();break;
   case 'settings':settings();break;
   case 'play':
     if(playing)post('stop');else post('play',{start:position>=doc.duration-.01?0:position});break;
   case 'review':case 'applyGlossary':case 'undoGlossary':
     if(doc.id&&!doc.demo)post(action,{id:doc.id});
     break;
   case 'segment':post('play',{start:row.start,end:row.end});break;
   case 'reviewTerm':case 'edit':if(editing===null)editRow(row.id,action==='reviewTerm'?row.glossarySuggestion:row.text);else toast('수정 중인 문장을 먼저 확정하거나 취소하세요.');break;
   case 'undo':editing=null;renderTools();renderRows();break;
   case 'save':commit(row,el.querySelector('textarea').value);break;
   case 'rename':{
     const line=b.parentElement;
     line.innerHTML='<input id="renameField" aria-label="기록 제목" maxlength="150"><button class="small primary" data-go="renameDone">저장</button>';
     const input=$('renameField');input.value=doc.title;input.select();
     input.onkeydown=ev=>{if(ev.isComposing)return;if(ev.key==='Enter')line.querySelector('button').click();if(ev.key==='Escape')renderDoc(false)};
     break;
   }
   case 'renameDone':post('rename',{sessionId:doc.id,value:$('renameField').value});break;
   case 'export':{
     const n=doc.rows.filter(pending).length;
     $('unconfirmed').textContent=n?`재확인할 구간이 ${n}개 있습니다. 화면에 표시된 문장으로 전체 기록을 내보냅니다.`:'전체 기록의 저장 형식을 선택하세요.';
     $('exportDialog').showModal();break;
   }
   case 'cancel':
     clearInterval(minutesTimer);
     minutesStarted=null;
     $('stage').textContent='중단 중';$('detail').textContent='';post('cancel');break;
   default:if(action)post(action,{value:b.dataset.value||''});
 }
});
document.addEventListener('change',e=>{
 const k=e.target.dataset.opt||e.target.id;
 if(k==='listenTrack'&&typeof AsrPanel!=='undefined')AsrPanel.listen(e.target.value);
 if(k==='reviewGlossary')post('opt',{key:k,value:e.target.checked});
 if(['quality','transcriptMode','language','model','glossary','baseURL'].includes(k))post('opt',{key:k,value:e.target.value});
});
$('seek').oninput=e=>{scrubbing=true;position=+e.target.value;$('now').textContent=time(position);paint($('wave'),doc.peaks,position/doc.duration)};
$('seek').onchange=e=>{scrubbing=false;position=+e.target.value;if(playing)post('play',{start:position>=doc.duration?0:position});else playback()};
$('busyDialog').oncancel=e=>e.preventDefault();
document.addEventListener('keydown',e=>{
 if(e.metaKey&&e.key===','&&!document.querySelector('dialog[open]')){e.preventDefault();settings()}
 if(e.code==='Space'&&!e.target.closest('dialog,input,select,textarea,button,summary')&&!rec&&doc.id&&!doc.demo&&!job&&!$('player').hidden){e.preventDefault();$('playButton').click()}
});
window.addEventListener('resize',()=>{if(rec)paint($('meter'),meter);else if(doc.id)playback()});
illustration();renderPrefs();renderDoc();
if(native){captureReady(false);post('boot')}else demo();
