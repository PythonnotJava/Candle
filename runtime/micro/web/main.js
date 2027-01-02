'use strict';
const $=id=>document.getElementById(id),src=$('source'),panel=$('log');
let key=document.querySelector('meta[name=key]').content;
if(key==='__TOKEN__')key=prompt('访问密钥');
let after=0,rx=0,tx=0,connected=false,cfg;
async function post(api,data={}){
 const reply=await fetch('/'+api,{method:'POST',headers:{'Content-Type':'application/json','X-Micro-Key':key},body:JSON.stringify(data)});
 const r=await reply.json();if(!reply.ok)throw Error(r.error||'请求失败');return r;
}
function log(kind,text,ts=Date.now()/1000){
 const row=document.createElement('div');row.className=kind;
 for(const [tag,value] of [['time',new Date(ts*1000).toTimeString().slice(0,8)],['i',({rx:'RX',tx:'TX',status:'SYS',build:'CC',error:'ERR',mcp:'MCP',result:'OUT'})[kind]],['span',text]]){
  const el=document.createElement(tag);el.textContent=value;row.append(el);
 }
 panel.append(row);if(panel.children.length>1400)panel.firstChild.remove();
 if($('scroll').checked)panel.scrollTop=panel.scrollHeight;
 if(kind==='rx')rx++;if(kind==='tx')tx++;
 $('count').textContent='RX '+rx+'　TX '+tx;
 if(['status','error'].includes(kind))$('state').textContent=text;
}
function report(e){log('error',e.message)}
function editor(){
 $('numbers').textContent=src.value.split('\n').map((v,i)=>i+1).join('\n');
 const a=src.value.slice(0,src.selectionStart).split('\n');
 $('cursor').textContent='Ln '+a.length+'   Col '+(a.at(-1).length+1);
 $('numbers').scrollTop=src.scrollTop;
}
function save(name,text){
 const a=document.createElement('a');a.href=URL.createObjectURL(new Blob([text],{type:'text/plain'}));a.download=name;a.click();setTimeout(()=>URL.revokeObjectURL(a.href),500);
}
function send(text,hex=false){return post('send',{text,hex}).catch(report)}
let deviceTag, requestId=0;
async function rpc(method,params={}){
 const msg=await post('rpc',{jsonrpc:'2.0',id:++requestId,method,params:{...params,_meta:{
  'io.modelcontextprotocol/protocolVersion':'2026-07-28','io.modelcontextprotocol/clientCapabilities':{}
 }}});
 if(msg.error)throw Error(msg.error.message);
 if(msg.result.isError)throw Error(msg.result.content[0].text);
 return msg.result;
}
async function invoke(name,args){
 const res=await rpc('tools/call',{name,arguments:args});
 log('result',name+'  '+(res.content[0]?.text??'OK'));
}
async function tools(tag){
 const box=$('tools'), menu=$('tool'), actions=$('actions');
 box.hidden=true;
 if(!tag){deviceTag=tag;return}
 const list=(await rpc('tools/list')).tools;
 menu.replaceChildren();actions.replaceChildren();
 for(const tool of list)menu.add(new Option(tool.name,tool.name));
 for(const [key,title] of [['flow','流水'],['freeze','定格'],['pulse','单灯'],['chase','追光'],['blackout','熄灯'],['metrics','性能']]){
  if(!list.some(t=>t.name===key&&!t.inputSchema.required.length))continue;
  const button=document.createElement('button');
  button.type='button';button.textContent=title;button.dataset.tool=key;
  button.onclick=()=>invoke(key,{}).catch(report);actions.append(button);
 }
 menu.onchange=()=>{
  const item=list.find(x=>x.name===menu.value);
  if(!item)return;
  const sample=s=>s.default??({integer:0,number:0,string:'',boolean:false,array:[]}[s.type]??Object.fromEntries(Object.entries(s.properties||{}).map(([k,v])=>[k,sample(v)])));
  $('args').value=JSON.stringify(sample(item.inputSchema));
  $('desc').textContent=item.description;
 };
 if(list.some(t=>t.name==='metrics'))menu.value='metrics';
 else if(list.some(t=>t.name==='status'))menu.value='status';
 menu.onchange();
 $('call').onsubmit=e=>{e.preventDefault();try{invoke(menu.value,JSON.parse($('args').value)).catch(report)}catch(err){report(err)}};
 $('total').textContent=list.length+' 个板端工具';
 box.hidden=!list.length;deviceTag=tag;
}
async function tick(){
 try{
  const r=await post('events',{after});
  for(const [id,k,s,t] of r.events){after=id;log(k,s,t)}
  connected=r.connected;
  $('dot').classList.toggle('live',connected);$('link').textContent=connected?'断开':'连接';
  $('port').textContent=cfg.port+(connected?' · 已连接':' · 未连接');
  if(r.tag!==deviceTag)await tools(r.tag);
  for(const b of document.querySelectorAll('#build,#simulate,#run,#link,#reset,.shortcuts button,form button,#actions button'))b.disabled=r.busy;
  if(r.busy)$('state').textContent='任务进行中…';
 }catch(e){$('state').textContent='与本机服务的连接已断开';$('dot').classList.remove('live')}
 setTimeout(tick,220);
}
async function boot(){
 cfg=await post('init');$('chip').textContent=[cfg.board,cfg.arch,cfg.os].join('   /   ').toUpperCase();
 $('baud').textContent=cfg.baud+' · 8N1';
 for(const name of Object.keys(cfg.examples))$('example').add(new Option(name,name));
 $('example').value=Object.keys(cfg.examples).find(n=>cfg.examples[n]===cfg.source)||'';
 $('example').onchange=()=>{src.value=cfg.examples[$('example').value];editor()};
 src.value=cfg.source;src.setSelectionRange(0,0);editor();
 src.oninput=src.onclick=src.onkeyup=editor;src.onscroll=()=>$('numbers').scrollTop=src.scrollTop;
 src.onkeydown=e=>{if(e.key==='Tab'){e.preventDefault();src.setRangeText('    ',src.selectionStart,src.selectionEnd,'end');editor()}};
 $('save').onclick=()=>save($('example').value||'main.candle',src.value);
 $('link').onclick=()=>post(connected?'disconnect':'connect').catch(report);
 $('reset').onclick=()=>post('reset').catch(report);
 $('clear').onclick=()=>{panel.replaceChildren();rx=tx=0;$('count').textContent='RX 0　TX 0'};
 $('download').onclick=()=>save('candle-serial.log',[...panel.children].map(d=>[...d.children].map(i=>i.textContent).join('  ')).join('\n'));
 for(const b of document.querySelectorAll('[data-send]'))b.onclick=()=>send(b.dataset.send);
 $('send').onsubmit=e=>{e.preventDefault();const m=$('message'),end=$('end').value;send(m.value+({LF:'\n',CRLF:'\r\n'}[end]||''),end==='HEX');m.value='';m.focus()};
 for(const k of ['run','build','simulate'])$(k).onclick=()=>{if(k==='run'&&!confirm('编译并替换 '+cfg.port+' 的应用固件？保留引导程序与分区表。'))return;post(k,{source:src.value,example:$('example').value}).catch(report)};
 $('run').hidden=!cfg.canFlash;$('simulate').hidden=!cfg.canSim;$('build').hidden=!cfg.canBuild;
 if(!cfg.canBuild){$('link').hidden=$('reset').hidden=true;document.querySelector('.code').remove();document.querySelector('main').setAttribute('class','remote')}
 tick();
}
boot().catch(report);
