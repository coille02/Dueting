'use strict';

const MinutesReview = (() => {
  function normalize(data) {
    const tasks = Array.isArray(data?.tasks) ? data.tasks.filter(t=>typeof t==='string' && t.trim()) : [];
    const items = Array.isArray(data?.items) ? data.items.filter(i=>typeof i?.reason==='string' && Array.isArray(i.rows)) : [];
    return {tasks,items};
  }

  function includeTask(markdown, task) {
    const lines = markdown.split('\n');
    const heading = lines.findIndex(line=>/^#{1,3} +후속 작업$/.test(line.trim()));
    if(heading<0) return markdown.trimEnd()+'\n\n## 후속 작업\n- '+task+'\n';
    let i=heading+1;
    while(i<lines.length && !/^#{1,3} +/.test(lines[i].trim())) {
      if(lines[i].trim()==='- '+task) return markdown;
      i++;
    }
    while(i>heading+1 && !lines[i-1].trim()) i--;
    lines.splice(i,0,'- '+task);
    return lines.join('\n');
  }

  function put(parent, tag, value, className) {
    const node = document.createElement(tag);
    if(className) node.className=className;
    if(value) node.textContent=value;
    parent.append(node);
    return node;
  }
  function sources(parent, rows, play, candidate=false) {
    const matches=Array.from(new Set(rows)).filter(r=>Number.isFinite(r?.start) && r.start>=0 &&
      Number.isFinite(r.end) && r.end>r.start);
    if(!matches.length) {
      put(parent,'small','연결된 원음 없음 · 전사문에서 직접 확인하세요.');
      return;
    }
    for(const row of matches) {
      const line=put(parent,'div','','sourceLine');
      const label=[time(row.start,true),row.speaker,row.speakerOverlap?'동시 발화':'',
        candidate||matches.length>1||pending(row)?'후보':''].filter(Boolean).join(' · ');
      const button=put(line,'button','▶ '+label,'small');
      button.dataset.evidence='play';
      button.onclick=()=>play(row);
      put(line,'span',row.text);
    }
  }
  const stamps = line => Array.from(line.matchAll(/〔근거 (\d{2,}:\d\d:\d\d)〕/g),m=>m[1]);
  const wordIndexes=new WeakMap();
  const common=new Set(['관련','대한','위한','논의','검토','내용','사항','필요','여부','확인',
    '진행','회의','요청','협의','예정','계획','작업','결과','대상','다음']);
  const stem=/^(.{2,}?)(?:에서는|에게는|으로는|에서|에게|으로|했습니다|하였습니다|하겠습니다|드리겠습니다|드릴게요|할게요|하자고|하는|해보고|했고|합니다|하기로|해야|하지|됩니다|됐습니다|되었습니다|입니다|은|는|이|가|을|를|에|의|와|과)$/u;
  function words(text) {
    // Match grounding.rs: fold names, but preserve case in units such as Gb and GB.
    const normalized=(text||'').replace(/−/g,'-')
      .replace(/([0-9])\s+(대|개|건|명|회|원|만원|억원|[kKmMgGtT]?[bB]|%)/g,'$1$2')
      .replace(/(^|[^\p{L}\p{N}_])다음\s*주(?:(까지|부터)|에|는|로)?(?![\p{L}\p{N}_])/gu,'$1차주$2')
      .replace(/[0-9][A-Za-z]+|[A-Z]+/g,t=>/^\d/.test(t)?t:t.toLowerCase());
    const tokens=normalized.match(/[+-]?[0-9]+(?:[.,][0-9]+)*[\p{L}\p{N}%]*|[\p{L}\p{N}]+/gu)||[];
    return tokens.map(t=>t==='따로'||t==='별도로'?'별도':t.replace(stem,'$1'));
  }
  function nearby(rows,quote,summary) {
    const phrase=words(quote);
    const terms=[...new Set(phrase.filter(t=>(t.length>=2 || /^[a-z0-9]$/.test(t)) && !common.has(t)))];
    if(!terms.some(t=>t.length>=2 && /\p{L}/u.test(t)))return [];
    if(!wordIndexes.has(rows)) {
      const index=new Map();
      for(const row of rows) {
        const tokens=words(row.text);
        const source={row,phrase:' '+tokens.join(' ')+' '};
        for(const word of tokens) {
          if(!index.has(word))index.set(word,new Set());
          index.get(word).add(source);
        }
      }
      wordIndexes.set(rows,index);
    }
    const index=wordIndexes.get(rows);
    const groups=terms.map(t=>index.get(t));
    if(groups.some(group=>!group))return [];
    groups.sort((a,b)=>a.size-b.size);
    const matches=[],needle=' '+phrase.join(' ')+' ';
    let strongest=0;
    for(const source of groups[0]) {
      if(!groups.every(group=>group.has(source)))continue;
      let rank;
      if(source.phrase.includes(needle))rank=source.row.text.toLowerCase().includes(quote.toLowerCase())?3:2;
      else if(summary && terms.length>=2)rank=1;
      else continue;
      if(rank>strongest) {
        strongest=rank;
        matches.length=0;
      }
      if(rank===strongest && matches.length<3)matches.push(source.row);
      if(strongest===3 && matches.length===3)break;
    }
    return matches;
  }
  function lineSources(item, line, index, rows, play, summary=false) {
    const times=stamps(line);
    if(times.length) {
      for(const stamp of new Set(times))sources(item,index.get(stamp)||[],play);
      return;
    }
    const quote=line.split('〔',1)[0].trim();
    sources(item,nearby(rows,quote,summary||line.includes('〔원문 대조 필요〕')),play,true);
  }
  function showEvidence(host, markdown, index, rows, play) {
    const lines=[];
    let summary=false;
    for(const raw of markdown.split('\n')) {
      const line=raw.trim();
      if(/^#{1,3} +/.test(line))summary=/^#{1,3} +(안건|논의 내용|미결 사항)$/.test(line);
      if((summary && /^- +\S/.test(line)) || line.includes('〔근거 ') || line.includes('〔원문 대조 필요〕')) {
        lines.push(line.replace(/^- +/,''));
      }
    }
    const previous=host.querySelector('.reviewList');
    if(previous && previous.childElementCount===lines.length &&
      lines.every((line,i)=>line===previous.children[i].firstChild.textContent))return;
    const top=previous?.scrollTop || 0;
    const expanded=host.querySelector('details')?.open;
    host.replaceChildren();
    host.hidden=!lines.length;
    if(host.hidden)return;
    const panel=put(host,'details');
    panel.open=!!expanded;
    put(panel,'summary','문장별 원문 및 재생 · '+lines.length+'건');
    const list=put(panel,'div','','reviewList');
    for(const line of lines) {
      const item=put(list,'div','','reviewRow');
      put(item,'b',line);
      lineSources(item,line,index,rows,play,!line.includes('〔'));
    }
    list.scrollTop=top;
  }
  function showQueue(host, review, index, rows, stale, play, resolve) {
    const top=host.querySelector('.reviewList')?.scrollTop || 0;
    const expanded=host.querySelector('details')?.open ?? true;
    host.replaceChildren();
    const {tasks,items}=review;
    host.hidden=!tasks.length&&!items.length;
    if(host.hidden)return;
    const panel=put(host,'details');
    panel.open=expanded;
    put(panel,'summary',[
      tasks.length?'후속 작업 후보 '+tasks.length+'건':'',
      items.length?'원문 확인 '+items.length+'건':'',
      stale?'전사문 변경됨':'본문과 Jira에서 제외 중'
    ].filter(Boolean).join(' · '));
    const list=put(panel,'div','','reviewList');
    function control(parent,action,value,i) {
      const b=put(parent,'button',value,action==='accept'?'small primary':'small');
      b.dataset.review=action;
      b.onclick=()=>resolve(action,i);
    }
    tasks.forEach((task,i)=>{
      const item=put(list,'div','','reviewRow');
      const heading=put(item,'div','','taskHeading');
      put(heading,'b',task);
      if(!stale)control(heading,'accept','본문에 추가',i);
      control(heading,'dismiss','제외',i);
      if(!stale)lineSources(item,task,index,rows,play);
    });
    items.forEach((entry,i)=>{
      const item=put(list,'div','','reviewRow');
      put(item,'b',[entry.section,entry.reason].filter(Boolean).join(' · '));
      if(entry.text) put(item,'div','확인할 표현 · '+entry.text);
      if(!stale)sources(item,entry.rows.map(n=>rows[n]),play,true);
      control(item,'discard','확인 후 목록에서 제거',i);
    });
    list.scrollTop=top;
  }
  return {normalize,includeTask,showEvidence,showQueue};
})();
