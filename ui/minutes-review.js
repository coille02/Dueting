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
  function lineSources(item, line, index, rows, play) {
    const times=stamps(line);
    if(times.length) {
      sources(item,times.flatMap(stamp=>index.get(stamp)||[]),play);
      return;
    }
    const quote=line.split('〔',1)[0].trim();
    const matches=[];
    if(quote) {
      for(const row of rows) {
        if(row.text?.includes(quote)) matches.push(row);
        if(matches.length===3) break;
      }
    }
    sources(item,matches,play,true);
  }
  function showEvidence(host, markdown, index, rows, play) {
    const lines=markdown.split('\n').filter(line=>line.includes('〔근거 ')||line.includes('〔원문 대조 필요〕'))
      .map(line=>line.replace(/^\s*- /,''));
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
      lineSources(item,line,index,rows,play);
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
      put(item,'b',task);
      if(!stale) {
        lineSources(item,task,index,rows,play);
        control(item,'accept','본문에 추가',i);
      }
      control(item,'dismiss','제외',i);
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
