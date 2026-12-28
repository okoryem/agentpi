(()=>{
// An app runs shut off from the screen, so the browser gives it no storage of its
// own. This gives it localStorage, kept by the computer.
const up=parent,start=/*SAVED*/{},LIMIT=1e6;
const make=(m,changed)=>{
 const own={getItem:k=>m.has(k=String(k))?m.get(k):null,key:i=>[...m.keys()][i]??null,
  setItem(k,v){k=String(k);v=String(v);let n=k.length+v.length;for(const[a,b]of m)if(a!==k)n+=a.length+b.length;if(n>LIMIT)throw new DOMException('This app has saved as much as it can.','QuotaExceededError');m.set(k,v);changed()},
  removeItem(k){if(m.delete(String(k)))changed()},clear(){m.clear();changed()}};
 return new Proxy(Object.create(own),{get:(o,k)=>k==='length'?m.size:k in own?own[k]:m.has(k)?m.get(k):undefined,set:(o,k,v)=>{own.setItem(k,v);return true},
  deleteProperty:(o,k)=>{own.removeItem(k);return true},has:(o,k)=>k in own||m.has(k),ownKeys:()=>[...m.keys()],
  getOwnPropertyDescriptor:(o,k)=>m.has(k)?{value:m.get(k),writable:true,enumerable:true,configurable:true}:undefined})};
let due=false;const saved=new Map(Object.entries(start));
const keep=()=>{if(due)return;due=true;queueMicrotask(()=>{due=false;up.postMessage({agentos:'save',data:Object.fromEntries(saved)},'*')})};
Object.defineProperty(window,'localStorage',{value:make(saved,keep)});
Object.defineProperty(window,'sessionStorage',{value:make(new Map(),()=>{})});
// Video-call connections ignore the offline rule, so apps don't get them.
for(const k of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel','RTCIceTransport'])if(k in window)Object.defineProperty(window,k,{value:undefined});
addEventListener('securitypolicyviolation',e=>{try{const u=new URL(e.blockedURI);if(u.protocol==='https:')up.postMessage({agentos:'want',host:u.hostname},'*')}catch{}});
/* An app's own commands. app.json lists them, and agentos.on('start', ({seconds}) => 'text') does the work. */
const does=new Map();
Object.defineProperty(window,'agentos',{value:Object.freeze({on:(name,run)=>{does.set(String(name),run)}})});
addEventListener('message',async m=>{if(m.source!==up||m.data?.agentos!=='run')return;const{id,name}=m.data;let bad='',said='';
 try{for(let i=0;i<20&&!does.has(name);i++)await new Promise(r=>setTimeout(r,100));
  if(!does.has(name))throw'this app has no command called '+name;const r=await does.get(name)(m.data.with||{});said=r==null?'':typeof r==='object'?JSON.stringify(r):String(r)}catch(e){bad=String(e?.message||e)||'it did not work'}
 up.postMessage({agentos:'ran',id,bad,said:said.slice(0,600)},'*')});
/* The backup, for apps without commands: the AI gets the words and controls on the page as text,
   and answers with which control to press or fill in. Only the screen can ask. */
let list=[];
const CAN='button,input:not([type=hidden]),select,textarea,summary,a[href],[contenteditable=true],[onclick],[role=button],[role=checkbox],[role=switch],[role=radio],[role=tab],[role=menuitem],[role=option],[role=slider]';
const trim=(t,n)=>String(t??'').replace(/\s+/g,' ').trim().slice(0,n);
const shown=e=>{const r=e.getBoundingClientRect();return r.width>0&&r.height>0&&getComputedStyle(e).visibility!=='hidden'};
const label=e=>trim(e.getAttribute('aria-label')||(e.getAttribute('aria-labelledby')||'').split(' ').map(i=>document.getElementById(i)?.textContent).join(' ').trim()||[...e.labels||[]].map(l=>l.textContent).join(' ').trim()||(/^(INPUT|SELECT|TEXTAREA)$/.test(e.tagName)?/^(button|submit|reset)$/.test(e.type)?e.value:e.placeholder:e.innerText)||e.title||e.name||e.id,60);
const kind=e=>e.tagName==='INPUT'?e.type:e.tagName==='SELECT'?'choice':e.tagName==='TEXTAREA'||e.isContentEditable?'text':e.getAttribute('role')||(e.tagName==='A'?'link':'button');
const look=()=>{
 // Clickable things that aren't real buttons still show a hand under the mouse.
 const real=[...document.querySelectorAll(CAN)],set=new Set(real);let n=0;
 for(const e of document.body?.querySelectorAll('*')||[]){if(++n>3000)break;if(!set.has(e)&&!e.closest(CAN)&&e.tagName!=='LABEL'&&getComputedStyle(e).cursor==='pointer'&&getComputedStyle(e.parentElement).cursor!=='pointer')real.push(e)}
 list=real.filter(e=>!e.disabled&&(shown(e)||/^(checkbox|radio)$/.test(e.type)&&[...e.labels||[]].some(shown))).slice(0,80);
 return{controls:list.map((e,i)=>{const c={n:i+1,kind:kind(e),label:label(e)};
  if(e.type==='checkbox'||e.type==='radio')c.on=e.checked;else if(/^(true|false)$/.test(e.getAttribute('aria-checked')||e.getAttribute('aria-pressed')))c.on=(e.getAttribute('aria-checked')||e.getAttribute('aria-pressed'))==='true';
  else if(e.tagName==='SELECT'){c.value=trim(e.selectedOptions[0]?.text,40);c.choices=[...e.options].slice(0,30).map(o=>trim(o.text,40))}
  else if(e.type!=='password'&&/^(INPUT|TEXTAREA)$/.test(e.tagName))c.value=trim(e.value,80);return c}),text:trim(document.body?.innerText,1500)}};
const wait=n=>new Promise(r=>setTimeout(r,n)),tell=(e,...t)=>{for(const x of t)e.dispatchEvent(new Event(x,{bubbles:true}))};
const press=e=>{for(const x of ['pointerdown','mousedown','pointerup','mouseup'])e.dispatchEvent(new (x[0]==='p'?PointerEvent:MouseEvent)(x,{bubbles:true,cancelable:true,button:0,isPrimary:true}));e.focus?.();e.click()};
const fill=(e,v)=>{v=String(v);
 if(e.type==='checkbox'||e.type==='radio'||/^(checkbox|switch)$/.test(e.getAttribute('role'))){const on=e.checked??e.getAttribute('aria-checked')==='true';if(on!==/^(on|true|yes|1)$/i.test(v))e.click();return}
 if(e.tagName==='SELECT'){const l=v.toLowerCase().trim(),o=[...e.options].find(o=>o.text.trim().toLowerCase()===l||o.value.toLowerCase()===l);if(!o)throw'there is no choice called '+v;e.value=o.value;return tell(e,'input','change')}
 e.focus();if(e.isContentEditable)e.textContent=v;
 else if(/^(INPUT|TEXTAREA)$/.test(e.tagName))Object.getOwnPropertyDescriptor(e.tagName==='INPUT'?HTMLInputElement.prototype:HTMLTextAreaElement.prototype,'value').set.call(e,v);else throw'that is not something to type in';
 tell(e,'input','change')};
addEventListener('message',async m=>{if(m.source!==up||m.data?.agentos!=='use')return;let bad='';
 for(const s of m.data.steps||[]){try{
   if(s.key){const e=document.activeElement||document.body,o={key:s.key,code:s.key===' '?'Space':s.key,bubbles:true,cancelable:true},go=e.dispatchEvent(new KeyboardEvent('keydown',o));e.dispatchEvent(new KeyboardEvent('keyup',o));if(go&&s.key==='Enter'&&e.tagName==='INPUT')e.form?.requestSubmit()}
   else{const e=list[(s.press??s.set)-1];if(!e?.isConnected)throw'control '+(s.press??s.set)+' is not there any more';s.press!=null?press(e):fill(e,s.to??'')}
   await wait(60)}catch(e){bad=String(e?.message||e);break}}
 if(m.data.steps?.length)await wait(350);
 up.postMessage({agentos:'seen',id:m.data.id,bad,...look()},'*')});
})();
