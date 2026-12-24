let nets=[], netLoaded=false, awaitKnown=false
let active=false, probing=false, total=0, shown=1, previewOK=false, hasScan=false, index=0, pagesCount=0, verifyTimer, awaiting=false, hpPrinter=true
function send(action,opts={}){window.webkit.messageHandlers.refresh.postMessage({action,...opts})}
const num=id=>Number(el(id).value)
function message(text){el('task').hidden=!text;el('jobMessage').textContent=text}
function canPrintFormat(){
 return has(printing,'image/jpeg')||has(printing,'application/pdf')||has(printing,'image/pwg-raster')||has(printing,'image/urf')
}
function canPrintColor(gray){
 const hasModes=printing.some(v=>v==='v=color'||v==='v=monochrome'||v==='v=auto'||v==='v=auto-monochrome')
 if(!hasModes)return true
 return gray?(has(printing,'monochrome')||has(printing,'auto-monochrome')):(has(printing,'color')||has(printing,'auto'))
}
function sync(){
 const block=active||probing
 send('drop',{enabled:page===1&&!block,gray:el('pMode').value==='gray'})
 for(const id of ['choose','nextFile','replace','clear','pMode','sMode','scanSource','first','last','copies','dpi','save','kind','small','rotate','crop','cropX','cropY','cropW','cropH','media','orientation','duplex','quality','discard','direct','openEwsNet','netRefresh','netPair']) el(id).disabled=block
 document.querySelectorAll('#nets button').forEach(b=>b.disabled=block)
 el('refresh').disabled=block||busy
 document.querySelectorAll('.maintenance button').forEach(b=>b.disabled=block||!ready())
 el('back').disabled=block||index<2;el('forward').disabled=block||index>=pagesCount
 const a=num('first'),b=num('last'),c=num('copies')
 el('range').hidden=total<2;el('pager').hidden=total<2||!previewOK
 el('duplex').parentElement.hidden=total<2
 // Même règle que l'hôte : un seul travail (PDF ou images brutes) et le bon côté de retournement.
 const side=el('orientation').selectedIndex?'two-sided-short-edge':'two-sided-long-edge'
 el('duplexOpt').textContent=has(printing,side)&&(has(printing,'application/pdf')||has(printing,'image/pwg-raster')||has(printing,'image/urf'))?'Recto verso automatique':'Recto verso manuel'
 const valid=[a,b,c].every(Number.isInteger)&&a>=1&&b>=a&&b<=total&&b-a<100&&c>=1&&c<=10
 el('rangeHelp').textContent=!total||valid?'':'Choisissez jusqu’à 100 pages et 1 à 10 exemplaires.'
 el('prev').disabled=block||shown<=1
 el('next').disabled=block||shown>=total
 el('printNow').disabled=block||!ready()||!valid||!previewOK||!canPrintFormat()||!canPrintColor(el('pMode').value==='gray')
 el('scanNow').disabled=block||!ready()||!num('dpi')||!has(scan,'image/jpeg')||!has(scan,el('sMode').value==='gray'?'grayscale8':'rgb24')
 el('scanNow').textContent=hasScan?'Ajouter une page':'Numériser'
 if(!el('photo').classList.contains('cropping'))el('scanHelp').textContent=online&&scan.length?'':'Scanner indisponible'
 // Sens A avec une autre marque : état affiché, configuration intégrée masquée, page web locale proposée.
 el('direct').hidden=directLink&&!hpPrinter
 el('direct').disabled=block||(!directLink&&(!ready()||!hpPrinter))
 el('openEwsNet').hidden=!ready()||!hasEws
 el('wifiTip').textContent=busy&&!online&&!directLink?'Recherche…':directLink?(hpPrinter?'Le Mac est connecté au Wi-Fi de l’imprimante.':'Le Mac est connecté au Wi-Fi de l’imprimante · configuration propre à chaque marque, utilisez sa page web locale.'):online?(hpPrinter?'':'Configuration Wi-Fi propre à chaque marque · utilisez la page web locale de l’imprimante.'):'Connectez le Mac au Wi-Fi de l’imprimante.'
 el('wifiTip').hidden=!el('wifiTip').textContent
 el('netBlock').hidden=!canList()
 el('netPair').hidden=isPaired
 el('netRefresh').hidden=!isPaired
}
// Liste des réseaux : seulement sur la page Wi-Fi, à l'arrivée ou sur demande, jamais en arrière-plan.
function canList(){return hpPrinter&&(directLink||ready())}
function clearNetworks(){nets=[];netLoaded=false;el('nets').replaceChildren();el('netNote').textContent=''}
function loadNetworks(pair=false){
 if(active||probing||!canList())return
 probing=true;el('netNote').textContent='Lecture de la liste…';sync()
 send('networks',{pair})
}
function wifiArrive(){if(page===4&&isPaired&&!netLoaded&&canList())loadNetworks()}
function renderNetworks(){
 el('nets').replaceChildren(...nets.map((n,i)=>{
  const li=document.createElement('li'),b=document.createElement('button'),name=document.createElement('span'),meta=document.createElement('small')
  name.textContent=n.ssid
  if(n.preferred){const mine=document.createElement('span');mine.className='mine';mine.textContent=' · Votre réseau';name.append(mine)}
  meta.textContent=[n.signal>=0?'Signal '+n.signal+'/5':'',n.security||''].filter(Boolean).join(' · ')
  b.append(name,meta)
  b.onclick=()=>{if(active||probing)return;clearTimeout(verifyTimer);probing=true;sync();el('directMessage').textContent='Vérification…';send('wifiPick',{index:i})}
  li.append(b);return li
 }))
}
el('netRefresh').onclick=()=>loadNetworks()
el('netPair').onclick=()=>loadNetworks(true)
function workspace(dpi,isHp=true){
 hpPrinter=isHp
 el('printWork').hidden=page!==1;el('scanWork').hidden=page!==2;el('network').hidden=page!==4
 for(const [id,prefix] of [['media','media='],['quality','print-quality-supported=']]){
  const sel=el(id)
  for(const opt of sel.options)opt.disabled=printing.some(v=>v.startsWith(prefix))&&!printing.includes(prefix+opt.value)
  if(sel.selectedOptions[0]?.disabled){const ok=[...sel.options].find(o=>!o.disabled);if(ok)sel.value=ok.value}
 }
 const srcSel=el('scanSource'), prevSrc=srcSel.value
 const sources=[]
 if(scan.includes('input=platen')||!scan.some(v=>v.startsWith('input=')))sources.push(['platen','Vitre'])
 if(scan.includes('input=adf')||scan.includes('input=adf-duplex'))sources.push(['adf','Chargeur (ADF)'])
 if(scan.includes('input=adf-duplex'))sources.push(['adf-duplex','Chargeur recto-verso'])
 srcSel.replaceChildren(...sources.map(([v,t])=>new Option(t,v)))
 if(sources.some(([v])=>v===prevSrc))srcSel.value=prevSrc
 el('scanSourceRow').hidden=sources.length<2
 const previous=num('dpi')||300
 const options=dpi.filter(n=>[75,100,150,200,300,600].includes(n))
 el('dpi').replaceChildren(...options.map(n=>new Option(n+' ppp',n)))
 if(options.includes(previous))el('dpi').value=previous
 sync()
}
function preview(n){previewOK=false;shown=n;el('counter').textContent='Préparation…';sync();send('preview',{page:n,paper:num('media'),landscape:!!el('orientation').selectedIndex,gray:el('pMode').value==='gray'})}
function removeDoc(){
 total=0;previewOK=false;shown=1
 el('paper').removeAttribute('src');el('paper').hidden=el('pager').hidden=el('fileBlock').hidden=true
 el('emptyDoc').hidden=false;el('fileName').textContent='';el('first').value=el('last').value=1;sync()
}
window.jobEvent=d=>{
 if('networks' in d){
  probing=false;isPaired=!!d.paired;nets=d.networks;netLoaded=nets.length>0
  renderNetworks();el('netNote').textContent=d.netError||''
 }
 if(d.wifi){
  probing=false
  if(d.changed){
   // Transition : l'utilisateur rebascule lui-même le Mac ; chaque changement de réseau relance la recherche.
   awaiting=true;awaitKnown=!!d.identified;expired=false;clearNetworks()
   receive('offline',directLink)
   clearTimeout(verifyTimer)
   verifyTimer=setTimeout(()=>{if(!awaiting)return;awaiting=false;expired=true;el('directMessage').textContent='Imprimante introuvable après 3 minutes. Consultez l’aide de la vue d’ensemble.';draw();schedule()},180000)
  }
  el('directMessage').textContent=d.changed&&directLink?'Reconnectez le Mac à votre Wi-Fi.':d.wifi
 }
 if(d.reset)removeDoc()
 if('waiting' in d){
  el('nextFile').hidden=!d.waiting
  el('nextFile').textContent='Suivant · '+d.waiting+' en attente'
 }
 if(d.name){
  removeDoc()
  el('media').value=0;el('orientation').selectedIndex=0;el('duplex').selectedIndex=0;el('copies').value=1
  total=d.total;el('fileName').textContent=d.name;el('fileBlock').hidden=false;el('last').value=Math.min(total,100);el('last').max=el('first').max=total;message('')}
 if('preview' in d){
  previewOK=!!d.preview;shown=d.page
  if(previewOK){el('paper').src='data:image/jpeg;base64,'+d.preview;el('paper').hidden=el('pager').hidden=false;el('emptyDoc').hidden=true;el('counter').textContent=shown+' / '+d.total}
  else {message('Aperçu indisponible. Choisissez un autre fichier.');el('paper').hidden=true;el('emptyDoc').hidden=false}
 }
 if('scan' in d){
  hasScan=!!d.scan;index=d.index;pagesCount=d.pages
  el('photo').hidden=el('edits').hidden=el('exports').hidden=!hasScan
  el('emptyScan').hidden=hasScan
  el('position').textContent=index+' / '+pagesCount
  if(hasScan)el('scanned').src='data:image/jpeg;base64,'+d.scan
  else el('scanned').removeAttribute('src')
  resetCrop()
 }
 if('message' in d)message(d.message)
 if(d.lock)active=true
 if(d.running){el('cancel').hidden=false;el('progress').hidden=false;if(d.count>1){el('progress').max=d.count;el('progress').value=d.current}else el('progress').removeAttribute('value')}
 if(d.done){
  active=false;el('progress').hidden=el('cancel').hidden=true
  // Lecture après une impression ou un entretien seulement : l'encre a pu changer.
  if(d.reread)wanted=true
 }
 sync()
 if(!awaiting)resume()
}
el('choose').onclick=el('replace').onclick=()=>send('choose',{gray:el('pMode').value==='gray'})
el('nextFile').onclick=()=>send('nextFile',{gray:el('pMode').value==='gray'})
el('clear').onclick=()=>{send('clear');removeDoc()}
el('discard').onclick=()=>send('discard')
el('back').onclick=()=>send('select',{index:index-1})
el('forward').onclick=()=>send('select',{index:index+1})
el('rotate').onclick=()=>send('rotate')
el('save').onclick=()=>send('save',{kind:el('kind').value,small:el('small').checked})
el('kind').onchange=()=>el('small').parentElement.hidden=el('kind').value==='txt'
const photo=el('photo'),selection=el('selection')
let startPoint, rectangle
function showSelection(rect){
 rectangle=rect
 selection.hidden=false
 ;['left','top','width','height'].forEach((key,i)=>selection.style[key]=rect[i]*100+'%')
 el('cropX').value=Math.round(rect[0]*100)
 el('cropY').value=Math.round(rect[1]*100)
 el('cropW').value=Math.round(rect[2]*100)
 el('cropH').value=Math.round(rect[3]*100)
 el('crop').textContent='Appliquer'
}
function resetCrop(){
 el('scanHelp').textContent=''
 photo.classList.remove('cropping')
 photo.removeAttribute('tabindex')
 photo.removeAttribute('aria-label')
 el('cropKeys').hidden=true
 selection.hidden=true
 startPoint=rectangle=null
 el('crop').textContent='Recadrer'
}
el('crop').onclick=()=>{
 if(rectangle)send('crop',{rect:rectangle})
 if(photo.classList.contains('cropping'))return resetCrop()
 photo.classList.add('cropping')
 photo.tabIndex=0
 photo.setAttribute('aria-label','Zone de recadrage : tracez un cadre ou réglez les marges ci-dessous')
 el('cropKeys').hidden=false
 el('cropX').value=5;el('cropY').value=5;el('cropW').value=90;el('cropH').value=90
 el('crop').textContent='Annuler'
 el('scanHelp').textContent='Tracez un cadre ou ajustez les pourcentages (Échap pour annuler).'
}
for(const id of ['cropX','cropY','cropW','cropH']){
 el(id).oninput=()=>{
  if(!photo.classList.contains('cropping'))return
  const x=Math.max(0,Math.min(95,num('cropX')))/100, y=Math.max(0,Math.min(95,num('cropY')))/100
  const w=Math.max(0.05,Math.min(1-x,num('cropW')/100)), h=Math.max(0.05,Math.min(1-y,num('cropH')/100))
  showSelection([x,y,w,h])
 }
}
photo.onkeydown=e=>{
 if(!photo.classList.contains('cropping'))return
 if(e.key==='Escape'){resetCrop();el('crop').focus()}
 if(e.key==='Enter'&&rectangle){send('crop',{rect:rectangle});resetCrop()}
}
function point(e){
 const r=photo.getBoundingClientRect()
 return [(e.clientX-r.left)/r.width,(e.clientY-r.top)/r.height].map(n=>Math.max(0,Math.min(1,n)))
}
photo.onpointerdown=e=>{
 if(!photo.classList.contains('cropping'))return
 photo.setPointerCapture(e.pointerId);startPoint=point(e)
}
photo.onpointermove=e=>{
 if(!startPoint)return
 const [x,y]=point(e),[a,b]=startPoint
 showSelection([Math.min(a,x),Math.min(b,y),Math.abs(a-x),Math.abs(b-y)])
}
photo.onpointerup=photo.onpointercancel=()=>startPoint=null
el('prev').onclick=()=>preview(shown-1);el('next').onclick=()=>preview(shown+1)
el('media').onchange=el('orientation').onchange=el('pMode').onchange=()=>total?preview(shown):sync()
for(const id of ['first','last','copies','sMode','dpi','scanSource'])el(id).oninput=sync
el('first').onchange=()=>{const n=num('first');if(Number.isInteger(n)&&n>=1&&n<=total)preview(n)}
el('cancel').onclick=()=>{el('cancel').disabled=true;message('Arrêt demandé…');send('cancel')}
function start(action){
 if(active||probing)return
 active=true;el('cancel').disabled=false;message('Confirmation en attente…');sync()
 send(action,{quality:num('quality'),duplex:!!el('duplex').selectedIndex,first:num('first'),last:num('last'),copies:num('copies'),dpi:num('dpi'),source:el('scanSource').value||'platen',gray:el(action==='print'?'pMode':'sMode').value==='gray'})
}
el('printNow').onclick=()=>start('print')
el('scanNow').onclick=()=>start('scan')
el('openEwsNet').onclick=()=>send('openEWS')
el('direct').onclick=()=>{
 clearTimeout(verifyTimer)
 probing=true;sync();el('directMessage').textContent='Vérification…'
 window.webkit.messageHandlers.refresh.postMessage('wifi-config')
}
