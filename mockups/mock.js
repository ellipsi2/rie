const $ = (h) => { const t = document.createElement('template'); t.innerHTML = h.trim(); return t.content.firstElementChild; };
const still = matchMedia('(prefers-reduced-motion:reduce)').matches;
const NAMES = {rie:'rie', claude:'Claude Code', codex:'Codex', anti:'Antigravity'};
const JOBS = {login:['claude','로그인 화면 고치기','notes-app'], font:['claude','첫 화면 글꼴 바꾸기','blog'], pay:['codex','결제 오류 찾기','shop-web'], list:['anti','주문 목록 화면 만들기','admin-web']};
const AGENTS = ['claude','codex','anti'];
const CMD = '<pre>git push --force origin login-fix</pre>';
const ASK = {ask:1, html:`Claude Code가 원격 저장소의 login-fix를 덮어쓰려고 해요. 허락할까요?${CMD}`};
const DIFF = `<pre>login.ts
<span class="d">- if (password !== null) submit()</span>
<span class="a">+ if (password.trim()) submit()</span></pre>`;

/* [방, 말한 쪽, 시각, 내용] */
const PAST = [
 ['rie','me','14:02','노트 앱 로그인 화면 고쳐 줘. 클로드로.'],
 ['rie','rie','14:02','Claude Code에 맡겼어요.'],
 ['login','rie','14:02','로그인 화면을 고쳐 줘.'],
 ['login','claude','14:04','빈 비밀번호가 그대로 넘어가고 있었어요.'],
 ['rie','me','14:03','블로그 첫 화면 글꼴도 바꿔 줘. 클로드로.'],
 ['rie','rie','14:03','Claude Code에 맡겼어요.'],
 ['font','rie','14:03','첫 화면 글꼴을 바꿔 줘.'],
 ['rie','me','14:05','결제 오류도 찾아 줘. 코덱스로.'],
 ['rie','rie','14:05','Codex에 맡겼어요.'],
 ['pay','rie','14:05','결제 오류를 찾아 줘.'],
 ['login','claude','14:08','고쳤어요.'+DIFF],
 ['font','claude','14:09','글꼴 파일을 줄이고 있어요.'],
 ['pay','codex','14:09','금액 반올림이 원인이에요. cart.ts를 고치고 있어요.'],
 ['login','claude','14:10','테스트 24개를 통과했어요.']];
const SAY3 = '주문 목록 화면은 안티그래비티한테 맡겨 줘.', ANS3 = 'Antigravity에 맡겼어요.';
const ORDER = [['rie','me','14:11',SAY3],['rie','rie','14:11',ANS3],['list','rie','14:11','주문 목록 화면을 만들어 줘.'],['list','anti','14:11','표와 검색 칸을 만들고 있어요.']];
const WAIT = [['login','claude','14:12',{ask:1,html:'원격 저장소의 login-fix를 덮어써야 해요.'+CMD}],['rie','rie','14:12',ASK]];

/* 점 그림 */
const GLYPH = {
 claude:'....#....|.#..#..#.|..#.#.#..|...###...|#########|...###...|..#.#.#..|.#..#..#.|....#....',
 codex:'..##.##..|.#..#..#.|#..#.#..#|#.#...#.#|.#.....#.|#.#...#.#|#..#.#..#|.#..#..#.|..##.##..',
 anti:'....#....|...###...|...###...|..##.##..|..##.##..|.##...##.|.##...##.|##.....##|##.....##',
 rie:'.........|.#######.|#########|##.###.##|##.###.##|#########|#########|.#######.|...#.....'};
const COL = {claude:'--c0',codex:'--c1',anti:'--c2',rie:'--rie'};
let tick = 5;
function drawAv(c){
  const k = c.dataset.k, g = c.getContext('2d'), talk = c.classList.contains('talk');
  c.width = c.height = 72; g.fillStyle = getComputedStyle(c).getPropertyValue(COL[k]);
  GLYPH[k].split('|').forEach((r,y)=>[...r].forEach((ch,x)=>{
    let on = ch==='#';
    if (talk && y===6 && x>2 && x<6) on = still || Math.sin(tick*.9+x*2.1) < 0;
    if (on) g.fillRect(x*8,y*8,7,7); }));
}
/* 일의 상태: 일하는 중이면 빛이 돌고, 기다리면 깜빡이고, 끝나면 회색 */
const RING = [[0,0],[1,0],[2,0],[2,1],[2,2],[1,2],[0,2],[0,1]];
function drawDot(c){
  const k = c.dataset.j, m = c.closest('.win')._app.mood[k], g = c.getContext('2d'); c.width = c.height = 24;
  g.fillStyle = getComputedStyle(c).getPropertyValue(m==='wait' ? '--wait' : m==='work' ? COL[JOBS[k][0]] : '--rest');
  if (m==='work') RING.forEach(([x,y],i)=>{ g.globalAlpha = still ? 1 : 1-.1*((tick-i+800)%8); g.fillRect(x*8,y*8,7,7); });
  else for (let i=0;i<9;i++){ g.globalAlpha = m==='wait'&&!still&&tick%12>6 ? .35 : 1; g.fillRect(i%3*8,(i/3|0)*8,7,7); }
}
function drawWave(c){
  const g = c.getContext('2d'); c.width = 120; c.height = 40; if (!c.closest('.listen')) return;
  g.fillStyle = getComputedStyle(c).getPropertyValue('--mic');
  for (let x=0;x<15;x++){ const h = Math.min(2,Math.round(Math.abs(Math.sin(x*.9+tick*.5)*Math.sin(x*.23-tick*.21)+.5*Math.sin(x*2.1-tick*.8))*2.1));
    for (let y=-h;y<=h;y++) g.fillRect(x*8,(y+2)*8,6,6); }
}
const paint = () => document.querySelectorAll('canvas').forEach(c => c.offsetParent && (c.dataset.k ? drawAv(c) : c.dataset.j ? drawDot(c) : drawWave(c)));

/* 창 */
class App {
  constructor(el){
    this.el = el; el._app = this; this.mood = {login:'work',font:'work',pay:'work',list:'work'}; this.step = 0; this.busy = false;
    el.innerHTML = `<nav class="side"><div class="lights"><i></i><i></i><i></i></div><button class="row" data-k="rie"><canvas class="av" data-k="rie"></canvas><b>rie</b></button>${AGENTS.map(g=>
      `<section class="agent" data-g="${g}"><h3><canvas class="av" data-k="${g}"></canvas>${NAMES[g]}</h3>${Object.entries(JOBS).filter(([,j])=>j[0]===g).map(([k,j])=>
      `<button class="row job" data-k="${k}" hidden><canvas class="dot" data-j="${k}"></canvas><span><b>${j[1]}</b><small></small></span></button>`).join('')}</section>`).join('')}</nav>` +
      [['rie','rie'],...Object.entries(JOBS).map(([k,j])=>[k,j[1]])].map(([k,n])=>`<section class="room" data-k="${k}" hidden><header><b>${n}</b>${JOBS[k]?`<small>${JOBS[k][2]}</small><button class="stop" aria-label="${n} 멈추기"></button>`:''}</header><div class="log"></div>${k==='rie'?
      `<form class="comp"><div class="field"><canvas></canvas><input aria-label="메시지" placeholder="메시지" autocomplete="off"></div><button type="button" class="go" aria-label="누르고 말하기"><svg class="mic" viewBox="0 0 20 20"><rect x="7" y="2" width="6" height="10" rx="3"/><path d="M4 9.5a6 6 0 0 0 12 0M10 15.5V18"/></svg><svg class="up" viewBox="0 0 20 20"><path d="M10 16V4M5 9l5-5 5 5"/></svg></button></form>`:''}</section>`).join('');
    this.comp = el.querySelector('.comp'); this.input = el.querySelector('input'); this.btn = el.querySelector('.go');
    el.querySelectorAll('.row').forEach(r => r.onclick = () => this.open(r.dataset.k));
    el.querySelectorAll('.stop').forEach(b => b.onclick = () => { const k = b.closest('.room').dataset.k; if (k==='login') this.closeAsk(); this.mood[k]='rest'; this.add([k,JOBS[k][0],'14:13','멈췄어요.']); });
    this.input.oninput = () => this.typed();
    this.comp.onsubmit = e => { e.preventDefault(); this.send(); };
    const down = e => { if (this.comp.classList.contains('typed')) return; e.preventDefault(); this.hold(); }, up = () => this.release();
    this.btn.onpointerdown = e => { if (!this.comp.classList.contains('typed')) this.btn.setPointerCapture(e.pointerId); down(e); };
    this.btn.onpointerup = this.btn.onpointercancel = up;
    this.btn.onkeydown = e => { if (e.key===' ' && !e.repeat) down(e); }; this.btn.onkeyup = e => { if (e.key===' ') up(); };
    this.btn.onclick = () => { if (this.comp.classList.contains('typed')) this.send(); };
    PAST.forEach(m => this.add(m)); this.open('rie');
  }
  room(k){ return this.el.querySelector(`.room[data-k=${k}]`); }
  open(k){
    this.el.querySelectorAll('.room').forEach(r => r.hidden = r.dataset.k!==k);
    this.el.querySelectorAll('.row').forEach(r => r.setAttribute('aria-current', r.dataset.k===k));
    const l = this.room(k).querySelector('.log'); l.scrollTop = l.scrollHeight; paint();
  }
  sync(){
    for (const k in JOBS){ const r = this.el.querySelector(`.row[data-k=${k}]`);
      r.classList.toggle('wait', this.mood[k]==='wait');
      this.room(k).querySelector('.stop').hidden = !['work','wait'].includes(this.mood[k]); }
  }
  add([k,who,time,body]){
    const l = this.room(k).querySelector('.log'), prev = l.lastElementChild, html = body.html||body;
    const n = $(`<div class="m ${who==='me'?'me':''} ${prev&&prev.dataset.who===who?'':'new'}" data-who="${who}">${who==='me'?'':`<canvas class="av" data-k="${who}"></canvas>${k==='rie'?'':`<span class="who">${NAMES[who]}</span>`}`}<div class="b">${html}${body.ask?'<div class="acts"><button class="no">거절</button><button class="yes">허락</button></div>':''}</div><time>${time}</time></div>`);
    if (prev && prev.dataset.who===who && prev.querySelector('time').textContent===time) prev.querySelector('time').textContent='';
    l.append(n); l.scrollTop = l.scrollHeight;
    if (body.ask){ this.mood.login='wait'; n.querySelector('.yes').onclick = () => this.answer(true,'허락'); n.querySelector('.no').onclick = () => this.answer(false,'거절'); }
    if (k!=='rie') { const row = this.el.querySelector(`.row[data-k=${k}]`);
      if (who!=='rie') row.querySelector('small').textContent = n.querySelector('.b').firstChild.textContent;
      if (row.hidden) { row.hidden = false; if (this.live && !still) row.animate([{height:0},{height:'48px'}],{duration:260,easing:'cubic-bezier(.2,.8,.2,1)'}); } }
    this.sync(); paint(); return n;
  }
  closeAsk(){ this.el.querySelectorAll('.acts').forEach(a => a.remove()); }
  async answer(ok, said, from){
    this.closeAsk(); this.rise(this.add(['rie','me','14:13',said]), from);
    this.mood.login = 'work'; this.sync();
    await this.speak(ok ? 'Claude Code에 허락했어요.' : 'Claude Code에 하지 말라고 했어요.','14:13');
    this.mood.login = 'rest'; this.add(['login','claude','14:13', ok ? 'login-fix를 올렸어요.' : 'login-fix를 올리지 않았어요.']);
  }
  /* 입력칸의 글이 말풍선이 되어 올라간다 */
  rise(n, from){
    if (!from || still) return; const b = n.querySelector('.b'), r = b.getBoundingClientRect();
    b.animate([{transform:`translate(${from.left-r.left-13}px,${from.top-r.top}px)`},{transform:'none'}],{duration:320,easing:'cubic-bezier(.2,.8,.2,1)'});
  }
  async speak(text,time){
    const n = this.add(['rie','rie',time,text.split(' ').map(w=>`<span class="w">${w}</span>`).join(' ')]);
    n.classList.add('new'); const av = n.querySelector('.av'); av.classList.add('talk');
    for (const w of n.querySelectorAll('.w')) { w.classList.add('on'); await wait(260); }
    av.classList.remove('talk'); paint();
  }
  typed(){ this.comp.classList.toggle('typed', !!this.input.value.trim()); this.btn.setAttribute('aria-label', this.input.value.trim() ? '보내기' : '누르고 말하기'); }
  line(){ return this.el.querySelector('.room[data-k=rie] .acts') ? '응, 허락해.' : this.step===0 ? SAY3 : '지금 어디까지 했어?'; }
  hold(){
    if (this.busy || this.comp.classList.contains('listen')) return;
    this.comp.classList.add('listen'); this.input.readOnly = true; this.input.placeholder = '';
    const ws = this.line().split(' '); let i = 0; this.full = this.line();
    this.t = setInterval(()=>{ if (i<ws.length) this.input.value = ws.slice(0,++i).join(' '); }, 230);
  }
  release(){
    if (!this.comp.classList.contains('listen')) return; clearInterval(this.t);
    const heard = this.input.value; this.comp.classList.remove('listen'); this.input.readOnly = false; this.input.placeholder = '메시지';
    this.input.value = ''; if (heard) this.said(this.full);
  }
  send(){ const v = this.input.value.trim(); if (!v||this.busy) return; this.input.value=''; this.typed(); this.said(v.replace(/[<&]/g,c=>c==='<'?'&lt;':'&amp;')); }
  async said(text){
    const from = this.input.getBoundingClientRect(); this.busy = true;
    if (this.el.querySelector('.acts') && /^(응|허락|거절|아니)/.test(text)) { await this.answer(/^(응|허락)/.test(text), text, from); this.busy=false; return; }
    this.rise(this.add(['rie','me','14:11',text]), from);
    if (text===SAY3 && !this.step) { this.step=1; await wait(500); await this.speak(ANS3,'14:11'); ORDER.slice(2).forEach(m=>this.add(m)); await wait(1600); WAIT.forEach(m=>this.add(m)); }
    else if (/어디까지/.test(text)) { await wait(500); await this.speak('블로그 글꼴과 결제 오류, 주문 목록 화면을 하고 있어요.','14:14'); }
    this.busy = false;
  }
}
const wait = ms => new Promise(r => setTimeout(r, ms));

const BOARDS = [['대화'],
 ['말하기', a => { a.comp.classList.add('listen'); a.input.value='주문 목록 화면은 안티그래비티한테'; a.input.readOnly=true; a.full=SAY3; }],
 ['대답', a => { a.add(ORDER[0]); const n = a.add(['rie','rie','14:11',`<span class="w on">Antigravity에</span> <span class="w">맡겼어요.</span>`]); n.querySelector('.av').classList.add('talk'); a.step=1; }],
 ['허락', a => { [...ORDER,...WAIT].forEach(m=>a.add(m)); a.step=1; }],
 ['일 대화', a => { [...ORDER,...WAIT].forEach(m=>a.add(m)); a.step=1; a.open('login'); }]];
BOARDS.forEach(([t,f],i)=>{ const n=i+1; document.getElementById('nav').append($(`<a href="#${n}">${n}</a>`));
  const fig = $(`<figure id="${n}"><figcaption><em>${n}</em>${t}</figcaption><div class="win"></div></figure>`); document.getElementById('main').append(fig);
  const a = new App(fig.querySelector('.win')); f && f(a); a.live = true; });
paint(); setInterval(()=>{ if(!still) tick++; paint(); }, 90);
document.getElementById('theme').onclick = e => { const t = e.target.dataset.t; if(!t) return; document.documentElement.dataset.theme = t;
  document.querySelectorAll('#theme button').forEach(b=>b.setAttribute('aria-pressed', b.dataset.t===t)); paint(); };
