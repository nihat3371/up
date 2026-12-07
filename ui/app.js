const repSeen=new Map(),REP=m=>{try{const s=String(m).slice(0,500),now=Date.now(),prev=repSeen.get(s);if(prev&&now-prev<6e4)return;if(repSeen.size>200){for(const[k,t]of repSeen)if(now-t>=6e4)repSeen.delete(k)}repSeen.set(s,now);fetch('/api/clientlog',{method:'POST',body:s}).catch(()=>{})}catch(_){}};window.addEventListener('error',e=>REP('error: '+e.message+' @'+e.filename+':'+e.lineno+':'+e.colno));window.addEventListener('unhandledrejection',e=>REP('rejection: '+(e.reason&&e.reason.stack||e.reason)));const D={
  en:{today:"Today",pause:"Pause 1 h",resume:"Resume",auto:"Start with Windows",aw:"Import from ActivityWatch",cur:"Current",grp:"Groups",tl:"Timeline (05:00 → 05:00)",apps:"Top Apps",clkapp:"Click to categorize",clktitle:"Click to search",cats:"Categories",d14:"Last 14 Days",clkbar:"Click a bar to view day",uncat:"Uncategorized (30d)",uncatPct:(p)=>`${p}% of active time uncategorized`,allcat:"All active time categorized",rules:"My rules",norules:"No custom rules yet",pickcat:"Categorize…",saving:"Saving rule & recomputing…",saved:(d)=>`Rule saved (${d} days updated)`,deleted:(d)=>`Rule deleted (${d} days updated)`,del:"Delete",hr:"h",mn:"m",hUnit:"h",trk:"Tracking",paused:"Paused",off:"Tracker off",idle:"No active window",past:"Past day",min:"min",none:"No activity",imp:"Importing…",done:"Imported",ev:"events",dy:"days",search:"Search",sph:"Search full history (e.g. youtube, \"weekly report\")…",sTitle:"Search",searching:"Searching…",nomatch:"No matches",sShort:"Type at least 2 characters",active:"active",onScreen:"on screen",byMonth:"Per month",byDay:"Per day",topTitles:"Top titles",openDay:"Open day",close:"Close",vDay:"Day",vWeek:"Week",vMonth:"Month",pDays:"Daily breakdown",avgDay:"Daily avg",daysData:(n,tot)=>`${n}/${tot} days with data`,vsWeek:"vs last week",vsMonth:"vs last month",vsFmt:(d,s)=>`${d} ${s}`,busiest:"Busiest",noPrev:"new",prevLbl:"Prev",prevPer:"Previous period",nextPer:"Next period",future:"Upcoming",wd:["Mon","Tue","Wed","Thu","Fri","Sat","Sun"],k:{app:"app",site:"site",title:"title"},g:{work:"Work",games:"Games",video:"Video",social:"Social",other:"Other"},c:{work_ai_dev:"AI & Dev",work_office_ads_etsy:"Office / Ads",career_linkedin:"Career",games:"Games",video_series:"Video / Series",social_chat:"Social / Chat",shopping:"Shopping",music:"Music",torrent:"Torrent",other_app:"Other Apps",browser_other:"Browser (Other)",system_idle:"System / Idle"}},
  tr:{today:"Bugün",pause:"1 sa duraklat",resume:"Devam et",auto:"Windows ile başlat",aw:"ActivityWatch'tan aktar",cur:"Şu an",grp:"Gruplar",tl:"Zaman çizelgesi (05:00 → 05:00)",apps:"En çok kullanılan",clkapp:"Kategorize etmek için tıkla",clktitle:"Aramak için tıkla",cats:"Kategoriler",d14:"Son 14 Gün",clkbar:"Günü görmek için tıkla",uncat:"Kategorisiz (30g)",uncatPct:(p)=>`Aktif sürenin %${p} kadarı kategorisiz`,allcat:"Tüm aktif süre kategorize edildi",rules:"Kurallarım",norules:"Henüz özel kural yok",pickcat:"Kategorize et…",saving:"Kural kaydediliyor ve günler yeniden hesaplanıyor…",saved:(d)=>`Kural kaydedildi (${d} gün güncellendi)`,deleted:(d)=>`Kural silindi (${d} gün güncellendi)`,del:"Sil",hr:" sa",mn:" dk",hUnit:"sa",trk:"İzleniyor",paused:"Duraklatıldı",off:"İzleyici kapalı",idle:"Aktif pencere yok",past:"Geçmiş gün",min:"dk",none:"Kayıt yok",imp:"Aktarılıyor…",done:"Aktarıldı",ev:"olay",dy:"gün",search:"Ara",sph:"Tüm geçmişte ara (örn. youtube, \"weekly report\")…",sTitle:"Arama",searching:"Aranıyor…",nomatch:"Sonuç bulunamadı",sShort:"En az 2 karakter girin",active:"aktif",onScreen:"ekranda",byMonth:"Aylık",byDay:"Günlük",topTitles:"En çok görülen başlıklar",openDay:"Günü aç",close:"Kapat",vDay:"Gün",vWeek:"Hafta",vMonth:"Ay",pDays:"Günlük dağılım",avgDay:"Günlük ort.",daysData:(n,tot)=>`${n}/${tot} gün veri var`,vsWeek:"geçen haftaya göre",vsMonth:"geçen aya göre",vsFmt:(d,s)=>`${s} ${d}`,busiest:"En yoğun",noPrev:"yeni",prevLbl:"Önceki",prevPer:"Önceki dönem",nextPer:"Sonraki dönem",future:"Henüz gelmedi",wd:["Pzt","Sal","Çar","Per","Cum","Cmt","Paz"],k:{app:"uyg",site:"site",title:"başlık"},g:{work:"İş",games:"Oyun",video:"Video",social:"Sosyal",other:"Diğer"},c:{work_ai_dev:"Yapay Zeka & Geliştirme",work_office_ads_etsy:"Ofis / Reklam",career_linkedin:"Kariyer",games:"Oyun",video_series:"Video / Dizi",social_chat:"Sosyal / Sohbet",shopping:"Alışveriş",music:"Müzik",torrent:"Torrent",other_app:"Diğer Uygulamalar",browser_other:"Tarayıcı (Diğer)",system_idle:"Sistem / Boşta"}}
};
const G=["work","games","video","social","other"],$=i=>document.getElementById(i);
let lang="en",view="day",sel=null,td=null,paused=false,catsList=[],lastDay=null,lastPeriod=null,openApp=null,busy=false,lastSearch=null,searchSeq=0,searchTimer=null,loadSeq=0,tlPinned=null;
const T=()=>D[lang]||D.en;
const E=s=>String(s??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const FM=m=>{m=Math.round(m||0);return m>=60?`${Math.floor(m/60)}h ${m%60}m`:`${m}m`};
const FMMin=m=>{const t=T(),v=Number(m||0);if(v>0&&v<1)return`${v.toFixed(1)}${t.mn}`;const mins=Math.round(v);if(mins>=60){const h=Math.floor(mins/60),r=mins%60;return r>0?`${h}${t.hr} ${r}${t.mn}`:`${h}${t.hr}`}return`${mins}${t.mn}`};
const FH=sec=>{const t=T(),h=(sec||0)/3600;if(h>=0.1)return`${h.toFixed(1)}${t.hr}`;return`${Math.max(1,Math.round((sec||0)/60))}${t.mn}`};
const FD=sec=>{const t=T(),s=sec||0,mins=Math.round(s/60);if(s>0&&mins===0)return`<1${t.mn}`;if(mins>=60){const h=Math.floor(mins/60),m=mins%60;return m>0?`${h}${t.hr} ${m}${t.mn}`:`${h}${t.hr}`}return`${mins}${t.mn}`};
const FDShort=sec=>{const t=T(),h=(sec||0)/3600;if(h>=1)return`${h.toFixed(1)}${t.hr}`;return`${Math.max(1,Math.round((sec||0)/60))}${t.mn}`};
const OFF=s=>{const[h,m]=s.split(":").map(Number);return((h*60+m)-300+1440)%1440};
const B=(m,e)=>{const el=$("msg");el.textContent=m;el.className="msg"+(e?" err":"");el.hidden=!m};
function readSavedView(){try{const v=localStorage.getItem("gu_view");if(v==="day"||v==="week"||v==="month")return v}catch(_){}return"day"}
function saveView(v){try{localStorage.setItem("gu_view",v)}catch(_){}}
function applyViewUI(){
  hideTlTip();
  document.querySelectorAll("#vsw .vbtn").forEach(b=>b.classList.toggle("on",b.dataset.v===view));
  const isDay=view==="day";
  document.querySelectorAll(".day-card").forEach(el=>el.hidden=!isDay);
  document.querySelectorAll(".per-card").forEach(el=>el.hidden=isDay);
}
function isCurrentView(){
  if(view==="day")return !sel||sel===td;
  return !!(lastPeriod&&td&&lastPeriod.from<=td&&td<=lastPeriod.to);
}
function shiftIsoDay(dayStr,delta){
  const d=new Date(dayStr+"T12:00:00Z");d.setUTCDate(d.getUTCDate()+delta);return d.toISOString().slice(0,10);
}
function shiftIsoMonth(dayStr,deltaMonths){
  const[y,m]=dayStr.split("-").map(Number);
  return new Date(Date.UTC(y,m-1+deltaMonths,1,12,0,0)).toISOString().slice(0,10);
}
function monWeekdayIdx(dayStr){return(new Date(dayStr+"T12:00:00Z").getUTCDay()+6)%7}
function fmtPct(pct){
  if(lang==="tr")return`${pct>0?"+":pct<0?"-":""}%${Math.abs(pct)}`;
  return`${pct>0?"+":""}${pct}%`;
}
function fmtDelta(curr,prev,suffix){
  const t=T();
  if(prev>0){
    const pct=Math.round((curr-prev)/prev*100);
    const p=fmtPct(pct);
    return{text:suffix?t.vsFmt(p,suffix):p,cls:pct>0?"up":pct<0?"dn":"eq"};
  }
  if(curr>0)return{text:suffix?t.vsFmt(t.noPrev,suffix):t.noPrev,cls:"eq"};
  return{text:"—",cls:"eq"};
}
function openDayView(day){
  if(!day)return;
  view="day";saveView("day");sel=day===td?null:day;openApp=null;
  applyViewUI();
  return load();
}
async function api(u,o){try{const r=await fetch(u,o);const tx=await r.text();let j;try{j=JSON.parse(tx)}catch(pe){pe.status=r.status;REP('bad json '+u+' status='+r.status+' len='+tx.length+' head='+tx.slice(0,80));throw pe}if(!r.ok){const err=new Error(j.error||String(r.status));err.status=r.status;throw err}return j}catch(e){REP('api fail '+u+' '+e);throw e}}
function catLabel(id){
  const c=catsList.find(x=>x.id===id);
  if(c)return lang==="tr"?c.label_tr:c.label_en;
  const t=T();return(t.c&&t.c[id])||id;
}
function catGroup(id){
  const c=catsList.find(x=>x.id===id);
  return c?c.group:"other";
}
function catOptions(selectedId,placeholder){
  const t=T();
  let html=placeholder?`<option value="">${E(placeholder)}</option>`:"";
  const list=catsList.length?catsList:Object.keys(D.en.c).map(id=>({id,group:id.startsWith("work_")||id==="career_linkedin"?"work":id==="games"?"games":id==="video_series"?"video":id==="social_chat"||id==="shopping"?"social":"other",label_en:D.en.c[id],label_tr:D.tr.c[id]}));
  for(const g of G){
    const items=list.filter(c=>c.group===g);
    if(!items.length)continue;
    html+=`<optgroup label="${E(t.g[g]||g)}">`;
    for(const c of items){
      const lbl=lang==="tr"?c.label_tr:c.label_en;
      html+=`<option value="${E(c.id)}"${c.id===selectedId?" selected":""}>${E(lbl)}</option>`;
    }
    html+="</optgroup>";
  }
  return html;
}
function setLang(){
  const t=T();document.documentElement.lang=lang;
  document.querySelectorAll("[data-t]").forEach(el=>{if(typeof t[el.dataset.t]==="string")el.textContent=t[el.dataset.t]});
  $("b-lg").textContent=lang.toUpperCase();$("b-pa").textContent=paused?t.resume:t.pause;
  const sq=$("sq");if(sq){sq.placeholder=t.sph;sq.setAttribute("aria-label",t.search)}
  if(lastSearch)drawSearch(lastSearch);
}
function drawStatus(st){
  if(st.today)td=st.today;
  lang=st.lang==="tr"?"tr":"en";paused=!!st.paused_until;setLang();
  const t=T(),d=$("dot"),s=$("st");
  if(paused){d.className="dot p";s.textContent=`${t.paused} (→ ${new Date(st.paused_until*1e3).toTimeString().slice(0,5)})`}
  else if(st.tracking){d.className="dot on";s.textContent=t.trk}
  else{d.className="dot";s.textContent=t.off}
  $("c-as").checked=!!st.autostart;
}
async function saveRule(kind,value,category,ctrl,resetVal){
  if(!category||busy){
    if(ctrl){ctrl.disabled=false;if(resetVal!==undefined)ctrl.value=resetVal}
    return;
  }
  const t=T();busy=true;if(ctrl)ctrl.disabled=true;B(t.saving);
  try{
    const r=await api("/api/rules",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({kind,value,category})});
    openApp=null;
    B(t.saved(r.days_recomputed));
    await load();
  }catch(e){
    if(ctrl){ctrl.disabled=false;if(resetVal!==undefined)ctrl.value=resetVal}
    B(e.message,1);
  }finally{busy=false}
}
async function deleteRule(id,ctrl){
  if(busy){if(ctrl)ctrl.disabled=false;return}
  const t=T();busy=true;if(ctrl)ctrl.disabled=true;B(t.saving);
  try{
    const r=await api("/api/rules/delete",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({id})});
    B(t.deleted(r.days_recomputed));
    await load();
  }catch(e){
    if(ctrl)ctrl.disabled=false;
    B(e.message,1);
  }finally{busy=false}
}
function drawTopApps(d){
  const t=T(),list=d.top_apps||[];
  if(!list.length){$("apps").innerHTML=`<li class="mut">${t.none}</li>`;return}
  $("apps").innerHTML=list.map(a=>{
    const key=`${a.kind}:${a.name}`,canEdit=a.name&&a.name!=="(empty)",isOpen=canEdit&&openApp===key;
    const right=isOpen
      ?`<span class="ar-ed"><select class="csel" data-kind="${E(a.kind)}" data-val="${E(a.name)}" data-orig="${E(a.category)}">${catOptions(a.category,null)}</select><b>${FM(a.min)}</b></span>`
      :`<b>${FM(a.min)}</b>`;
    return`<li class="ar${canEdit?" ar-clk":""}" data-key="${E(key)}" title="${E(canEdit?t.clkapp:a.name)}"><span class="an"><i class="sw g-${E(a.group)}"></i><span title="${E(a.name)}">${E(a.name)}</span></span>${right}</li>`;
  }).join("");
  $("apps").querySelectorAll("li.ar-clk").forEach(li=>{
    li.onclick=()=>{openApp=openApp===li.dataset.key?null:li.dataset.key;drawTopApps(d)};
  });
  $("apps").querySelectorAll("select.csel").forEach(s=>{
    s.onclick=e=>e.stopPropagation();
    s.onchange=e=>{e.stopPropagation();saveRule(s.dataset.kind,s.dataset.val,s.value,s,s.dataset.orig)};
  });
}
function hideTlTip(){
  tlPinned=null;
  const tip=$("tltip");
  if(tip){tip.hidden=true;tip.innerHTML=""}
  const tl=$("tl");
  if(tl)tl.querySelectorAll(".ts.act").forEach(el=>el.classList.remove("act"));
}
function showTlTip(el,seg,clientX){
  const tip=$("tltip"),tl=$("tl");
  if(!tip||!el||!seg)return;
  const t=T();
  if(tl)tl.querySelectorAll(".ts.act").forEach(n=>{if(n!==el)n.classList.remove("act")});
  el.classList.add("act");
  const grpLbl=t.g[seg.group]||seg.group;
  const items=seg.items||[];
  const rowsHtml=items.length
    ?items.map(it=>{
        const main=it.title||it.app||"—";
        const sub=it.title&&it.app?`<span class="tlt-a">${E(it.app)}</span>`:"";
        return`<li class="tlt-r"><span class="tlt-i"><span class="tlt-t">${E(main)}</span>${sub}</span><span class="tlt-m">${E(FMMin(it.min))}</span></li>`;
      }).join("")
    :`<li class="mut">${E(seg.app||t.none)}</li>`;
  tip.innerHTML=`<div class="tlt-h"><span class="tlt-hl"><i class="sw g-${E(seg.group)}"></i><span>${E(seg.start)}–${E(seg.end)}</span><span class="mut">${E(grpLbl)}</span></span><span class="tlt-act">${E(FMMin(seg.active_min))} ${E(t.active)}</span></div><ul class="tlt-ls">${rowsHtml}</ul>`;
  tip.hidden=false;
  const pad=8,vw=window.innerWidth,vh=window.innerHeight;
  const sr=el.getBoundingClientRect(),tr=tip.getBoundingClientRect();
  const ax=Number.isFinite(clientX)?clientX:(sr.left+sr.width/2);
  let x=ax-tr.width/2;
  x=Math.max(pad,Math.min(vw-tr.width-pad,x));
  let y=sr.top-tr.height-8;
  if(y<pad)y=sr.bottom+8;
  y=Math.max(pad,Math.min(vh-tr.height-pad,y));
  tip.style.left=Math.round(x)+"px";
  tip.style.top=Math.round(y)+"px";
}
function searchForTitle(it){
  let q=String(it.title||"").replace(/…+$/,"").trim();
  if([...q].length<2)q=String(it.app||"").trim();
  if([...q].length<2)return;
  const sq=$("sq");
  if(!sq)return;
  sq.value=q;
  clearTimeout(searchTimer);
  runSearch(q,true);
  const sres=$("sres");
  if(sres)sres.scrollIntoView({behavior:"smooth",block:"nearest"});
}
function drawTopTitles(d){
  const t=T(),list=d.top_titles||[],ul=$("titles");
  if(!ul)return;
  if(!list.length){ul.innerHTML=`<li class="mut">${t.none}</li>`;return}
  ul.innerHTML=list.map((it,i)=>{
    const main=it.title||it.app||"—";
    const sub=it.title&&it.app?`<span class="tt-a" title="${E(it.app)}">${E(it.app)}</span>`:"";
    return`<li class="ar ar-clk tr" data-i="${i}" title="${E(t.clktitle)}"><span class="ti"><i class="sw g-${E(it.group)}"></i><span class="tt-b"><span class="tt-t" title="${E(main)}">${E(main)}</span>${sub}</span></span><b class="tt-m">${E(FMMin(it.min))}</b></li>`;
  }).join("");
  ul.querySelectorAll("li.tr").forEach(li=>{
    li.onclick=()=>{const it=list[Number(li.dataset.i)];if(it)searchForTitle(it)};
  });
}
function drawDay(d){
  lastDay=d;
  hideTlTip();
  const t=T(),isT=!sel||sel===td;
  $("dlbl").textContent=d.day+(isT?"":" · "+t.past);$("clk").textContent=d.now||"";$("pick").value=d.day;
  $("cur").innerHTML=!isT?`<div class="mut">${t.past}: ${E(d.day)}</div>`:d.current
    ?`<div class="ca"><span>${E(d.current.app||"—")}</span><span class="pill g-${E(d.current.group)}">${E(t.g[d.current.group]||d.current.group)}</span><span class="mut">${d.current.since_min} ${t.min}</span></div><div class="ct" title="${E(d.current.title)}">${E(d.current.title||catLabel(d.current.category))}</div>`
    :`<div class="mut">${t.idle}</div>`;
  const tot=d.groups.reduce((a,g)=>a+g.min,0);
  $("gbar").innerHTML=tot>0?d.groups.filter(g=>g.min>0).map(g=>`<div class="g-${g.group}" style="width:${(g.min/tot*100).toFixed(2)}%" title="${t.g[g.group]}: ${FM(g.min)}"></div>`).join(""):"";
  $("gleg").innerHTML=d.groups.map(g=>`<span class="li"><i class="sw g-${g.group}"></i>${E(t.g[g.group]||g.group)}: <b>${FM(g.min)}</b></span>`).join("");
  const tlSegs=d.timeline||[],tlEl=$("tl");
  tlEl.innerHTML=tlSegs.map((x,i)=>{const s=OFF(x.start),rawE=OFF(x.end),e=Math.max(s+1,rawE===0&&x.end==="05:00"?1440:rawE);return`<div class="ts g-${E(x.group)}" data-i="${i}" style="left:${(s/1440*100).toFixed(3)}%;width:${((e-s)/1440*100).toFixed(3)}%"></div>`}).join("");
  tlEl.onmouseleave=()=>{if(tlPinned===null)hideTlTip()};
  tlEl.querySelectorAll(".ts").forEach(el=>{
    const idx=Number(el.dataset.i),seg=tlSegs[idx];
    el.onmouseenter=e=>{if(tlPinned===null)showTlTip(el,seg,e.clientX)};
    el.onmousemove=e=>{if(tlPinned===null)showTlTip(el,seg,e.clientX)};
    el.onclick=e=>{
      e.stopPropagation();
      if(tlPinned===idx){hideTlTip()}
      else{tlPinned=idx;showTlTip(el,seg,NaN)}
    };
  });
  drawTopApps(d);
  const cs=(d.categories||[]).slice().sort((a,b)=>b.min-a.min);
  $("cats").innerHTML=cs.length?cs.map(c=>`<li class="ar"><span class="an"><i class="sw g-${E(c.group)}"></i><span title="${E(c.category)}">${E(catLabel(c.category))}</span></span><b>${FM(c.min)}</b></li>`).join(""):`<li class="mut">${t.none}</li>`;
  drawTopTitles(d);
}
function drawPeriod(p){
  lastPeriod=p;
  const t=T(),isM=p.kind==="month";
  const pickVal=(sel&&sel>=p.from&&sel<=p.to)?sel:(td&&td>=p.from&&td<=p.to?td:p.from);
  $("pick").value=pickVal;
  $("p-lbl").textContent=p.label;
  $("p-rng").textContent=`${p.from} → ${p.to}`;
  $("p-prev").title=t.prevPer;$("p-next").title=t.nextPer;
  $("p-next").disabled=!!(td&&p.to>=td);
  const busyEl=$("p-busy");
  if(p.busiest_day){
    busyEl.innerHTML=`<span>${E(t.busiest)}:</span><button type="button" class="sday-btn" data-d="${E(p.busiest_day.day)}" title="${E(t.openDay)}">${E(p.busiest_day.day)} · ${E(FD(p.busiest_day.active_sec))}</button>`;
    busyEl.querySelector("button").onclick=()=>openDayView(p.busiest_day.day);
  }else{busyEl.innerHTML=""}

  $("p-tot").textContent=FD(p.active_sec);
  const vsSuf=isM?t.vsMonth:t.vsWeek;
  const chg=fmtDelta(p.active_sec,p.prev_active_sec,vsSuf);
  const chgEl=$("p-chg");
  chgEl.textContent=chg.text;
  chgEl.className=`pdelta ${chg.cls}`;
  chgEl.title=`${t.prevLbl}: ${FD(p.prev_active_sec)}`;

  const nonFut=td?p.days.filter(d=>d.day<=td).length:p.days.length;
  $("p-avg").innerHTML=`${E(t.avgDay)}: <b>${E(FD(p.avg_active_sec))}</b>`;
  $("p-dmeta").textContent=t.daysData(p.days_with_data,nonFut);

  $("p-gvs").textContent=vsSuf;
  const gTot=p.groups.reduce((a,g)=>a+(g.sec||0),0);
  const gMax=Math.max(1,...p.groups.map(g=>g.sec||0));
  $("p-gbar").innerHTML=gTot>0?p.groups.filter(g=>g.sec>0).map(g=>`<div class="g-${g.group}" style="width:${(g.sec/gTot*100).toFixed(2)}%" title="${E(t.g[g.group]||g.group)}: ${E(FD(g.sec))}"></div>`).join(""):"";
  $("p-grows").innerHTML=p.groups.map(g=>{
    const w=g.sec>0?Math.max(1.5,g.sec/gMax*100):0;
    const share=gTot>0?Math.round(g.sec/gTot*100):0;
    const gd=fmtDelta(g.sec,g.prev_sec,null);
    const tip=`${t.prevLbl}: ${FD(g.prev_sec)}`;
    return`<div class="pgrow"><span class="pgname"><i class="sw g-${E(g.group)}"></i>${E(t.g[g.group]||g.group)}</span><div class="pgtrack"><div class="pgfill g-${E(g.group)}" style="width:${w.toFixed(1)}%"></div></div><span class="pgval"><b>${E(FD(g.sec))}</b><span class="mut">${share}%</span></span><span class="pgchg"><span class="pdelta ${gd.cls}" title="${E(tip)}">${E(gd.text)}</span></span></div>`;
  }).join("");

  const barsEl=$("p-bars");
  barsEl.className="pbars"+(isM?" pbars-m":"");
  barsEl.style.gridTemplateColumns=`repeat(${p.days.length},minmax(0,1fr))`;
  const mx=Math.max(3600,...p.days.map(r=>r.work_sec+r.games_sec+r.video_sec+r.social_sec+r.other_sec));
  const maxH=isM?134:120;
  barsEl.innerHTML=p.days.map(r=>{
    const isFut=!!(td&&r.day>td),isTd=!!(td&&r.day===td);
    const tot=r.work_sec+r.games_sec+r.video_sec+r.social_sec+r.other_sec;
    const hp=tot>0?Math.max(4,Math.round(tot/mx*maxH)):2;
    const segs=tot>0?G.map(g=>{const v=r[g+"_sec"]||0;return v>0?`<div class="g-${g}" style="height:${(v/tot*100).toFixed(1)}%"></div>`:""}).join(""):"";
    const lbl=isM?r.day.slice(8):`${t.wd[monWeekdayIdx(r.day)]} ${r.day.slice(8)}`;
    const topV=!isM&&tot>0?`<span class="pbv">${E(FDShort(tot))}</span>`:"";
    const tip=isFut?`${r.day} · ${t.future}`:`${r.day} · ${FD(r.active_sec)}\n${G.map(g=>`${t.g[g]}: ${FD(r[g+"_sec"]||0)}`).join(" · ")}`;
    const cls=`pb${isFut?" pb-fut":" pb-clk"}${isTd?" pb-td":""}`;
    return`<div class="${cls}"${isFut?"":` data-d="${E(r.day)}"`} title="${E(tip)}">${topV}<div class="pbs" style="height:${hp}px">${segs}</div><span class="pbl">${E(lbl)}</span></div>`;
  }).join("");
  barsEl.querySelectorAll(".pb-clk").forEach(el=>{el.onclick=()=>openDayView(el.dataset.d)});

  const apps=p.top_apps||[];
  $("p-apps").innerHTML=apps.length?apps.map(a=>`<li class="ar"><span class="an"><i class="sw g-${E(a.group)}"></i><span title="${E(a.name)}">${E(a.name)}</span></span><b>${E(FD(a.sec))}</b></li>`).join(""):`<li class="mut">${t.none}</li>`;

  const cats=p.categories||[];
  $("p-cats").innerHTML=cats.length?cats.map(c=>`<li class="ar"><span class="an"><i class="sw g-${E(c.group)}"></i><span title="${E(c.category)}">${E(catLabel(c.category))}</span></span><b>${E(FD(c.sec))}</b></li>`).join(""):`<li class="mut">${t.none}</li>`;
}
function draw14(rows){
  const t=T(),by=Object.fromEntries(rows.map(r=>[r.day,r])),base=td?new Date(td+"T12:00:00Z"):new Date(),ls=[];
  for(let i=13;i>=0;i--){const k=new Date(base-i*864e5).toISOString().slice(0,10);ls.push(by[k]||{day:k,work_sec:0,games_sec:0,video_sec:0,social_sec:0,other_sec:0})}
  const mx=Math.max(3600,...ls.map(r=>r.work_sec+r.games_sec+r.video_sec+r.social_sec+r.other_sec));
  $("d14").innerHTML=ls.map(r=>{
    const tot=r.work_sec+r.games_sec+r.video_sec+r.social_sec+r.other_sec,hp=Math.round(tot/mx*115);
    const segs=G.map(g=>{const v=r[g+"_sec"]||0;return v>0?`<div class="g-${g}" style="height:${(v/tot*100).toFixed(1)}%"></div>`:""}).join("");
    const tip=`${r.day}\n${G.map(g=>`${t.g[g]}: ${FM((r[g+"_sec"]||0)/60)}`).join(" · ")}`;
    return`<div class="dc${view==="day"&&(sel||td)===r.day?" sel":""}" data-d="${r.day}" title="${E(tip)}"><div class="ds" style="height:${Math.max(2,hp)}px">${segs}</div><span class="dl">${r.day.slice(8)}</span></div>`;
  }).join("");
  $("d14").querySelectorAll(".dc").forEach(el=>{el.onclick=()=>openDayView(el.dataset.d)});
}
function drawUncat(u){
  const t=T(),pct=(u.pct||0).toFixed(1);
  $("upct").textContent=t.uncatPct(pct);
  const items=u.items||[];
  if(!items.length){$("uncat").innerHTML=`<li class="mut">${t.allcat}</li>`;return}
  $("uncat").innerHTML=items.map(it=>{
    const sub=it.sample_title&&it.sample_title!==it.value?`<div class="us" title="${E(it.sample_title)}">${E(it.sample_title)}</div>`:"";
    return`<li class="ur"><div class="ui"><div class="uv"><span class="tag">${E((t.k&&t.k[it.kind])||it.kind)}</span><strong title="${E(it.value)}">${E(it.value)}</strong></div>${sub}</div><div class="ua"><b>${FH(it.active_sec)}</b><select class="csel" data-kind="${E(it.kind)}" data-val="${E(it.value)}">${catOptions("",t.pickcat)}</select></div></li>`;
  }).join("");
  $("uncat").querySelectorAll("select.csel").forEach(s=>{
    s.onchange=()=>{if(!s.value)return;saveRule(s.dataset.kind,s.dataset.val,s.value,s,"")};
  });
}
function drawRules(rows){
  const t=T(),list=rows||[];
  $("rcnt").textContent=`(${list.length})`;
  if(!list.length){$("rules").innerHTML=`<li class="mut">${t.norules}</li>`;return}
  $("rules").innerHTML=list.map(r=>{
    const grp=catGroup(r.category);
    return`<li class="rr"><div class="rl"><span class="tag">${E((t.k&&t.k[r.kind])||r.kind)}</span><span class="rv" title="${E(r.value)}">${E(r.value)}</span><span class="mut">→</span><span class="pill g-${E(grp)}">${E(catLabel(r.category))}</span></div><button class="btn-del" data-id="${r.id}">${E(t.del)}</button></li>`;
  }).join("");
  $("rules").querySelectorAll(".btn-del").forEach(btn=>{
    btn.onclick=()=>{deleteRule(Number(btn.dataset.id),btn)};
  });
}
const RETRY_DELAYS=[3000,6000,12000,30000];
let loadFailed=false,loadInFlight=false,loadRetryable=false,loadRetryIdx=0,loadRetryTimer=null;
async function load(isRetry){
  const seq=++loadSeq;
  if(!isRetry)loadRetryIdx=0;
  clearTimeout(loadRetryTimer);loadRetryTimer=null;
  loadInFlight=true;
  try{
    const mainReq=view==="day"
      ?api(sel?`/api/day?d=${encodeURIComponent(sel)}`:"/api/today")
      :api(`/api/period?kind=${encodeURIComponent(view)}${sel?`&d=${encodeURIComponent(sel)}`:""}`);
    const reqs=[api("/api/status"),mainReq,api("/api/days"),api("/api/uncategorized?days=30"),api("/api/rules")];
    const catIdx=catsList.length?-1:reqs.length;
    if(catIdx>=0)reqs.push(api("/api/categories"));
    const res=await Promise.all(reqs);
    if(seq!==loadSeq)return;
    if(catIdx>=0)catsList=res[catIdx];
    const[st,mainData,ds,un,rl]=res;
    if(st&&st.today)td=st.today;
    else if(view==="day"&&!sel&&mainData&&mainData.day)td=mainData.day;
    drawStatus(st);
    applyViewUI();
    if(view==="day"){drawDay(mainData)}else{drawPeriod(mainData)}
    draw14(ds);drawUncat(un);drawRules(rl);
    loadRetryIdx=0;loadRetryable=false;
    if(loadFailed){loadFailed=false;B("")}
  }catch(e){
    if(seq!==loadSeq)return;
    REP('load failed: '+(e.stack||e.message));B(e.message,1);
    loadFailed=true;
    const st=e&&e.status;
    if(st>=400&&st<500){loadRetryable=false;return}
    loadRetryable=true;
    if(!document.hidden){
      const delay=RETRY_DELAYS[Math.min(loadRetryIdx,RETRY_DELAYS.length-1)];
      loadRetryIdx=Math.min(loadRetryIdx+1,RETRY_DELAYS.length-1);
      loadRetryTimer=setTimeout(()=>{loadRetryTimer=null;if(seq===loadSeq&&!document.hidden)load(true)},delay);
    }
  }finally{
    if(seq===loadSeq)loadInFlight=false;
  }
}
function fmtActiveHero(sec){
  const t=T(),mins=Math.round((sec||0)/60),h=Math.floor(mins/60),m=mins%60;
  if(sec>0&&mins===0)return`<1 ${t.min} ${t.active}`;
  return h>0?`${h} ${t.hUnit} ${m} ${t.min} ${t.active}`:`${m} ${t.min} ${t.active}`;
}
function fmtRawHero(sec){
  const t=T(),h=(sec||0)/3600;
  if(h>=0.1)return`${h.toFixed(1)} ${t.hUnit} ${t.onScreen}`;
  const m=Math.round((sec||0)/60);
  return`${m} ${t.min} ${t.onScreen}`;
}
function fmtSearchSec(sec){
  const t=T();if(!sec||sec<=0)return`0${t.mn}`;
  return FH(sec);
}
function openSearchDay(day){
  if(!day)return;
  openDayView(day).then(()=>{const el=$("dlbl");if(el)el.scrollIntoView({behavior:"smooth",block:"center"})});
}
function closeSearch(){
  clearTimeout(searchTimer);searchSeq++;lastSearch=null;
  const box=$("sres");box.hidden=true;box.innerHTML="";
  $("sq").value="";
}
function buildSearchChart(r){
  const t=T(),days=r.by_day||[];
  if(!days.length||!r.first_day||!r.last_day)return"";
  const d0=new Date(r.first_day+"T12:00:00Z"),d1=new Date(r.last_day+"T12:00:00Z");
  const spanDays=Math.round((d1-d0)/864e5)+1;
  let bars=[],modeLabel="";
  if(spanDays<=62){
    modeLabel=t.byDay;
    const byD=Object.fromEntries(days.map(x=>[x.day,x.active_sec]));
    const step=spanDays>28?5:spanDays>14?2:1;
    for(let i=0;i<spanDays;i++){
      const k=new Date(d0.getTime()+i*864e5).toISOString().slice(0,10);
      const sec=byD[k]||0;
      const lbl=(i===0||i===spanDays-1||i%step===0)?k.slice(5):"";
      bars.push({key:k,sec,targetDay:sec>0?k:"",lbl,tip:`${k} · ${fmtSearchSec(sec)}`});
    }
  }else{
    modeLabel=t.byMonth;
    const byM=Object.fromEntries((r.by_month||[]).map(x=>[x.month,x.active_sec]));
    const peakDay={};
    for(const d of days){
      const m=d.day.slice(0,7);
      if(!peakDay[m]||d.active_sec>peakDay[m].active_sec)peakDay[m]=d;
    }
    let[y,m]=r.first_day.slice(0,7).split("-").map(Number);
    const[ey,em]=r.last_day.slice(0,7).split("-").map(Number);
    const ms=[];
    while(y<ey||(y===ey&&m<=em)){
      ms.push(`${y}-${String(m).padStart(2,"0")}`);
      m++;if(m>12){m=1;y++}
    }
    const step=ms.length>24?4:ms.length>12?2:1;
    bars=ms.map((mk,i)=>{
      const sec=byM[mk]||0,pk=peakDay[mk]?peakDay[mk].day:"";
      const showLbl=mk.endsWith("-01")||(ms.length<=12)||(i===0&&ms.length>12)||(i%step===0&&ms.length<=24);
      const lbl=showLbl?(mk.endsWith("-01")||i===0?mk.slice(2):mk.slice(5)):"";
      const tip=pk?`${mk} · ${fmtSearchSec(sec)} (→ ${pk})`:`${mk} · 0`;
      return{key:mk,sec,targetDay:pk,lbl,tip};
    });
  }
  const mx=Math.max(1,...bars.map(b=>b.sec));
  const cols=bars.map(b=>{
    const hp=b.sec>0?Math.max(4,Math.round(b.sec/mx*72)):2;
    const cls=b.targetDay?"sb sb-on":"sb sb-z";
    const attr=b.targetDay?` data-d="${E(b.targetDay)}"`:"";
    return`<div class="${cls}"${attr} title="${E(b.tip)}"><div class="sb-bar" style="height:${hp}px"></div><span class="sb-lbl">${E(b.lbl)}</span></div>`;
  }).join("");
  return`<div class="schart-box"><div class="rh"><h2>${E(modeLabel)}</h2><span class="mut">${E(t.clkbar)}</span></div><div class="schart">${cols}</div></div>`;
}
function drawSearch(r){
  const t=T(),box=$("sres");
  box.hidden=false;
  const hdr=`<div class="rh"><h2>${E(t.sTitle)}: “${E(r.q)}” <span class="mut">· ${r.took_ms} ms</span></h2><button id="s-x" class="btn-x" type="button" title="${E(t.close)}" aria-label="${E(t.close)}">×</button></div>`;
  if((!r.active_sec||r.active_sec<=0)&&(!r.raw_sec||r.raw_sec<=0)){
    box.innerHTML=`${hdr}<div class="sempty">${E(t.nomatch)}</div>`;
    $("s-x").onclick=closeSearch;
    return;
  }
  const rangeHtml=r.first_day&&r.last_day
    ?`<button type="button" class="sday-lk" data-d="${E(r.first_day)}" title="${E(t.openDay)}">${E(r.first_day)}</button><span>→</span><button type="button" class="sday-lk" data-d="${E(r.last_day)}" title="${E(t.openDay)}">${E(r.last_day)}</button><span>·</span>`
    :"";
  const hero=`<div class="shero"><div class="stot"><span class="sbig">${E(fmtActiveHero(r.active_sec))}</span><span class="sraw">${E(fmtRawHero(r.raw_sec))}</span></div><div class="smeta">${rangeHtml}<span>${r.days_count} ${E(t.dy)}</span></div></div>`;
  let catHtml="";
  const cats=r.by_category||[];
  if(cats.length&&r.active_sec>0){
    const ctot=cats.reduce((a,c)=>a+c.active_sec,0)||r.active_sec;
    const barSegs=cats.map(c=>`<div class="g-${E(c.group)}" style="width:${(c.active_sec/ctot*100).toFixed(2)}%" title="${E(catLabel(c.category))}: ${E(fmtSearchSec(c.active_sec))}"></div>`).join("");
    const leg=cats.map(c=>{
      const pct=Math.round(c.active_sec/ctot*100);
      return`<span class="li"><i class="sw g-${E(c.group)}"></i>${E(catLabel(c.category))}: <b>${E(fmtSearchSec(c.active_sec))}</b> <span class="mut">(${pct}%)</span></span>`;
    }).join("");
    catHtml=`<div class="sbar sbar-sm">${barSegs}</div><div class="leg sleg">${leg}</div>`;
  }
  const chartHtml=buildSearchChart(r);
  const titles=r.titles||[];
  let titlesHtml="";
  if(titles.length){
    const rows=titles.map(it=>{
      const rawTip=`${fmtRawHero(it.raw_sec)} · ${it.first_day} → ${it.last_day}`;
      return`<li class="sr"><div class="si"><div class="stitle" title="${E(it.title)}">${E(it.title||it.app||"—")}</div><div class="sapp" title="${E(it.app)}">${E(it.app)}</div></div><div class="sa"><b title="${E(rawTip)}">${E(fmtSearchSec(it.active_sec))}</b><button type="button" class="sday-btn" data-d="${E(it.last_day)}" title="${E(t.openDay)}">${E(it.last_day)}</button></div></li>`;
    }).join("");
    titlesHtml=`<div class="stbox"><div class="rh"><h2>${E(t.topTitles)}</h2><span class="mut">${titles.length}</span></div><ul class="lst stlst">${rows}</ul></div>`;
  }
  box.innerHTML=hdr+hero+catHtml+chartHtml+titlesHtml;
  $("s-x").onclick=closeSearch;
  box.querySelectorAll("[data-d]").forEach(el=>{
    el.onclick=()=>openSearchDay(el.dataset.d);
  });
}
async function runSearch(rawQ,explicit){
  const q=String(rawQ||"").replace(/^\uFEFF/,"").trim();
  const box=$("sres"),t=T();
  if(!q){searchSeq++;if(lastSearch||!box.hidden){lastSearch=null;box.hidden=true;box.innerHTML=""}return}
  if([...q].length<2){
    searchSeq++;
    if(explicit){
      lastSearch=null;box.hidden=false;
      box.innerHTML=`<div class="rh"><h2>${E(t.sTitle)}</h2><button id="s-x" class="btn-x" type="button" title="${E(t.close)}">×</button></div><div class="sempty">${E(t.sShort)}</div>`;
      $("s-x").onclick=closeSearch;
    }
    return;
  }
  const seq=++searchSeq;
  box.hidden=false;
  if(!lastSearch||lastSearch.q!==q){
    box.innerHTML=`<div class="rh"><h2>${E(t.sTitle)}: “${E(q)}”</h2><button id="s-x" class="btn-x" type="button" title="${E(t.close)}">×</button></div><div class="sempty">${E(t.searching)}</div>`;
    $("s-x").onclick=closeSearch;
  }
  try{
    const res=await api(`/api/search?q=${encodeURIComponent(q)}`);
    if(seq!==searchSeq)return;
    lastSearch=res;drawSearch(res);
  }catch(e){
    if(seq!==searchSeq)return;
    lastSearch=null;box.hidden=false;
    box.innerHTML=`<div class="rh"><h2>${E(t.sTitle)}</h2><button id="s-x" class="btn-x" type="button" title="${E(t.close)}">×</button></div><div class="sempty">${E(e.message)}</div>`;
    $("s-x").onclick=closeSearch;
  }
}
$("sform").onsubmit=e=>{e.preventDefault();clearTimeout(searchTimer);runSearch($("sq").value,true)};
$("sq").oninput=e=>{
  clearTimeout(searchTimer);
  const v=e.target.value;
  if(!v.trim()){searchSeq++;lastSearch=null;$("sres").hidden=true;$("sres").innerHTML="";return}
  searchTimer=setTimeout(()=>runSearch(v,false),400);
};
$("sq").onkeydown=e=>{if(e.key==="Escape"){e.preventDefault();closeSearch()}};
$("vsw").querySelectorAll(".vbtn").forEach(b=>{
  b.onclick=()=>{
    const nv=b.dataset.v;
    if(nv===view)return;
    view=nv;saveView(view);openApp=null;applyViewUI();load();
  };
});
$("p-prev").onclick=()=>{
  if(!lastPeriod)return;
  sel=lastPeriod.kind==="month"?shiftIsoMonth(lastPeriod.from,-1):shiftIsoDay(lastPeriod.from,-7);
  load();
};
$("p-next").onclick=()=>{
  if(!lastPeriod||(td&&lastPeriod.to>=td))return;
  const nxt=lastPeriod.kind==="month"?shiftIsoMonth(lastPeriod.from,1):shiftIsoDay(lastPeriod.from,7);
  sel=(td&&nxt<=td&&((lastPeriod.kind==="month"&&nxt.slice(0,7)===td.slice(0,7))||(lastPeriod.kind==="week"&&shiftIsoDay(nxt,6)>=td)))?null:nxt;
  load();
};
$("pick").onchange=e=>{const inp=e.target,v=inp.value||"";if(!v){sel=null;openApp=null;load();return}if(inp.validity&&!inp.validity.valid)return;const m=/^(\d{4})-\d{2}-\d{2}$/.exec(v);if(!m||Number(m[1])<2000)return;sel=v===td?null:v;openApp=null;load()};
$("b-td").onclick=()=>{sel=null;openApp=null;load()};
$("b-pa").onclick=async()=>{try{await api("/api/pause",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({minutes:paused?0:60})});B("");load()}catch(e){B(e.message,1)}};
$("c-as").onchange=async e=>{try{await api("/api/autostart",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({on:e.target.checked})})}catch(x){e.target.checked=!e.target.checked;B(x.message,1)}};
$("b-lg").onclick=async()=>{const n=lang==="en"?"tr":"en";try{await api("/api/lang",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({lang:n})});lang=n;load()}catch(e){B(e.message,1)}};
$("b-aw").onclick=async()=>{if(busy)return;const btn=$("b-aw"),t=T();busy=true;btn.disabled=true;B(t.imp);try{const r=await api("/api/import-aw",{method:"POST"});B(`${t.done}: ${r.win_events+r.afk_events} ${t.ev}, ${r.days_recomputed} ${t.dy}`);await load()}catch(e){B(e.message,1)}finally{busy=false;btn.disabled=false}};
{
  const ip=new URLSearchParams(location.search);
  const iv=ip.get("view"),id=ip.get("d");
  view=(iv==="day"||iv==="week"||iv==="month")?iv:readSavedView();
  if(id&&/^\d{4}-\d{2}-\d{2}$/.test(id))sel=id;
  applyViewUI();
}
document.addEventListener("click",()=>{if(tlPinned!==null)hideTlTip()});
window.addEventListener("scroll",hideTlTip,{passive:true});
window.addEventListener("resize",hideTlTip);
document.addEventListener("visibilitychange",()=>{if(!document.hidden&&loadFailed&&loadRetryable&&!loadInFlight&&!loadRetryTimer)load(true)});
load().then(()=>{const initQ=new URLSearchParams(location.search).get("q");if(initQ){$("sq").value=initQ;runSearch(initQ,true)}});
setInterval(()=>{if(!document.hidden&&!loadInFlight&&!loadRetryTimer&&!(loadFailed&&!loadRetryable)&&isCurrentView()&&!busy&&!openApp&&tlPinned===null&&(!document.activeElement||document.activeElement.tagName!=="SELECT"))load(true)},3e4);
