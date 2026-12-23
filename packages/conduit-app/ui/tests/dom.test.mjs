import assert from 'node:assert/strict'
import {test} from 'node:test'
import {createDocument} from 'domino'
import {interact} from '../screens/interact.ts'
import {records} from '../screens/records.ts'
import {elements} from '../components/dom.ts'
import {receiptVisible} from '../components/keyboard.ts'
import {readForm} from '../forms.ts'
import forms from './forms.json' with {type:'json'}
import {live,dashboard,action,objects,detail,inspected,row,recordsPage,reply,fleet} from './data.mjs'

const tick=()=>new Promise(resolve=>setImmediate(resolve))
function dom(){
  const doc=createDocument()
  let active=doc.body
  const make=doc.createElement.bind(doc)
  Object.defineProperty(doc,'activeElement',{get:()=>active})
  Object.defineProperty(doc,'createElement',{value:(...args)=>{
    const node=make(...args)
    Object.defineProperty(node,'focus',{value:()=>{active=node}})
    return node
  }})
  const one=selector=>{
    const node=doc.querySelector(selector)
    assert(node,'Missing '+selector)
    return node
  }
  const key=key=>{
    const event=doc.createEvent('Event')
    event.initEvent('keydown',true,true)
    Object.assign(event,{key})
    active.dispatchEvent(event)
  }
  return {doc,root:doc.body,one,key}
}
function reader(overrides={}){
  const host=dom()
  const app=interact(host.root,{
    refresh:async()=>dashboard(),
    submit:async input=>input.form==='list'?objects:inspected,
    select:async()=>detail,records:async()=>{},
    ...overrides
  })
  return {...host,...app}
}

test('one inbox, distinct delays, keyboard return and no stale Fleet restoration',async()=>{
  let listed=true
  const host=reader({refresh:async()=>dashboard([action,action]),submit:async input=>
    input.form==='list'?(listed?objects:reply('objects',{objects:[],delays:[]})):inspected})
  const {doc,root,one,key}=host
  await host.refresh()
  assert.equal(one('.waiting').textContent,'1')
  assert.match(one('.check-count').textContent,/Needs checking 0/)
  assert(!one('.delay').querySelector('button'))
  one('.rail-group .place').click()
  await tick()
  assert.match(one('.strip').textContent,/Interface waiting · 1/)
  const source=one('.pick')
  source.click()
  await tick()
  assert(doc.activeElement===one('.inspector h2'))
  assert.match(one('.inspector').textContent,/awaiting-enrollment/)
  const denied=one('[aria-disabled="true"]')
  assert(!denied.disabled)
  assert.match(one('#'+denied.getAttribute('aria-describedby')).textContent,/PND-002/)
  denied.click()
  key('Escape')
  assert(doc.activeElement===source)
  assert(!root.querySelector('.inspector'))
  await host.refresh()
  assert.match(root.textContent,/Back to last Fleet/)
  listed=false
  await host.refresh()
  assert.doesNotMatch(root.textContent,/Back to last Fleet|studio/)
  host.invalidate()
})

test('disappearing IDs stay unresolved and offline suppresses counts',async()=>{
  const sequence=[dashboard(),dashboard([])]
  const h=reader({refresh:async()=>{
    if(!sequence.length) throw new Error('PRIVATE')
    return sequence.shift()
  }})
  await h.refresh()
  await h.refresh()
  assert.equal(h.one('.waiting').textContent,'0')
  assert.match(h.one('.check-count').textContent,/Needs checking 1/)
  assert.match(h.root.textContent,/without a proved result/)
  assert(!h.root.querySelector('.receipt'))
  await h.refresh()
  assert.match(h.root.textContent,/Offline.*|Last successful inbox check/)
  assert.doesNotMatch(h.root.textContent,/PRIVATE|Needs checking|studio/)
})

test('invalidation and wrong generations discard late content',async()=>{
  let release
  const h=reader({refresh:()=>new Promise(resolve=>{release=resolve})})
  const pending=h.refresh()
  h.invalidate()
  release(dashboard())
  await pending
  assert.doesNotMatch(h.root.textContent,/studio|pending/)
  for(const changed of [{...objects,generation:'old'},
    {...objects,report:{...objects.report,actor:{...objects.report.actor,admission:'other'}}}]) {
    const h=reader({submit:async()=>changed})
    await h.refresh()
    assert.match(h.root.textContent,/Superseded/)
    assert.doesNotMatch(h.root.textContent,/studio|pending/)
  }
})

test('text remains inert and local selection failures discard the inspection',async()=>{
  const h=reader({submit:async input=>input.form==='list'?
    reply('objects',{objects:[{...fleet,name:'<img src=x onerror=alert(1)>'}],delays:[]}):
    reply('inspection',{...inspected.report.outcome.result.data,revision:'previous'})})
  await h.refresh()
  assert(!h.root.querySelector('img'))
  assert.match(h.root.textContent,/<img/)
  h.one('.rail-group .place').click()
  await tick()
  assert.match(h.root.textContent,/Stale/)
  assert(!h.root.querySelector('.projection'))
})

test('receipt duration and hover or focus independently retain it',()=>{
  assert(receiptVisible(9999,false,false))
  assert(receiptVisible(10001,true,false))
  assert(receiptVisible(10001,false,true))
  assert(!receiptVisible(10001,false,false))
})

test('Records preserve source and ID, gaps and bound continuation',async()=>{
  const {root,one}=dom()
  const app=records(root,async input=>{
    if(!input) return recordsPage([row],'more')
    assert.deepEqual(input,{generation:'records-generation',next:'more'})
    return recordsPage([row,{...row,source:'urn:test:two'}],null,[{source:row.source,ids:[],cause:'unavailable'}])
  })
  await app.load()
  one('.record').click()
  assert.match(one('.details').textContent,/outcome is unknown/)
  await app.load()
  assert.equal(root.querySelectorAll('.record').length,2)
  assert.match(root.textContent,/History gap/)
  assert.doesNotMatch(root.textContent,/Complete for this selection/)
  app.invalidate()
  assert.doesNotMatch(root.textContent,/urn:test/)
})

test('generated validation focuses and describes the rejected field, preserving numeric text',()=>{
  for(const [name,bad,good,value] of [['issues','9007199254740993','12',{number:'12'}],
      ['issue','-bad','REPORT-7',{text:'REPORT-7'}]]) {
    const {doc,root,one}=dom()
    let sent
    root.appendChild(readForm(elements(doc),forms.find(f=>f.read===name),[],entries=>{sent=entries}))
    const input=one('input')
    input.value=bad
    one('button.primary').click()
    assert(doc.activeElement===input)
    assert.equal(input.getAttribute('aria-invalid'),'true')
    assert.match(one('#'+input.getAttribute('aria-describedby')).textContent,/IFC-065/)
    assert.equal(sent,undefined)
    input.value=good
    one('button.primary').click()
    assert.deepEqual(sent,[{field:1,value}])
  }
})

test('a complete excluded set blocks submission even when a field is null',()=>{
  const {doc,root,one}=dom()
  const object=['first','second'].map((name,i)=>({name,handle:i+1,control:'text',required:false,nullable:true,limits:[]}))
  const form={handle:'pair',read:'list',root:{handle:0,required:true,control:{object},limits:[{excludedSet:['first','second']}]}}
  const sent=[]
  root.appendChild(readForm(elements(doc),form,[],entries=>sent.push(entries)))
  const [first,second]=Array.from(root.querySelectorAll('select'))
  first.value='value'
  second.value='null'
  one('button.primary').click()
  assert.match(root.textContent,/IFC-065 · Omit at least one of these fields · first, second/)
  assert.deepEqual(sent,[])
  first.value='omit'
  one('button.primary').click()
  assert.deepEqual(sent,[[{field:2,value:'null'}]])
})

test('nested controls transmit only bound fields, with omission distinct from null and empty text',()=>{
  const {doc,root,one}=dom()
  const field=(handle,name,control,required=true,nullable=false)=>({handle,name,control,required,nullable,limits:[]})
  const group=field(1,'group',{object:[field(2,'note','text',false,true),field(3,'values',{array:field(4,'','integer')})]})
  const form={handle:'nested',read:'list',root:field(0,'',{object:[group]})}
  let sent
  root.appendChild(readForm(elements(doc),form,[],entries=>{sent=entries}))
  const presence=one('select')
  function choose(value) {
    presence.value=value
    const change=doc.createEvent('Event')
    change.initEvent('change',true,true)
    presence.dispatchEvent(change)
    one('button.primary').click()
  }
  const values={field:3,value:{array:[]}}
  choose('omit')
  assert.deepEqual(sent,[{field:1,value:{object:[values]}}])
  choose('null')
  assert.deepEqual(sent,[{field:1,value:{object:[{field:2,value:'null'},values]}}])
  choose('value')
  assert.deepEqual(sent,[{field:1,value:{object:[{field:2,value:{text:''}},values]}}])
  one('button.secondary').click()
  const inputs=root.querySelectorAll('input')
  inputs[1].value='17'
  one('button.primary').click()
  assert.deepEqual(sent[0].value.object[1],{field:3,value:{array:[{number:'17'}]}})
})

test('a lookup needs proof before announcing a result',async()=>{
  const lost=reply('issues',[],{needsChecking:1,check:'bound',outcome:{state:'local',
    result:{kind:'uncertain',rule:'IFC-080',detail:'Reply lost.'}}})
  let proof=null
  const h=reader({
    submit:async input=>input.form==='list'?objects:lost,
    select:async input=>{
      assert.deepEqual(input.entry,{check:'bound'})
      return reply('lookup',{invocation:'original',attempt:'2',outcome:proof},{needsChecking:proof?0:1})
    }
  })
  await h.refresh()
  h.one('.segment:nth-child(2)').click()
  h.one('[aria-label="Store size"] .primary').click()
  await tick()
  const check=()=>Array.from(h.root.querySelectorAll('button')).find(b=>b.textContent==='Check original request')
  check().click()
  await tick()
  assert(!h.root.querySelector('.receipt'))
  proof='succeeded'
  check().click()
  await tick()
  assert.match(h.one('.receipt').textContent,/Original request · succeeded/)
  assert(h.doc.activeElement===h.one('.pick'))
  assert.equal(check(),undefined)
  h.invalidate()
})

test('cold startup has no assumed actor, grants or synthetic fallback',async()=>{
  const h=reader({refresh:async()=>{throw {kind:'local-unavailable',rule:'IFC-061',detail:'No connection.'}}})
  await h.refresh()
  assert.match(h.one('.identity').textContent,/No installation · Acting as No Interface/)
  assert.match(h.one('.rail').textContent,/Dashboard/)
  assert.match(h.one('.message').textContent,/Offline.*No connection.*Refresh.*IFC-061/)
  assert(!h.root.querySelector('.waiting,.queue,.receipt,.rail-group,.read-form'))
})

test('frozen admission clears the inspector, issuer, counts and pending selections',async()=>{
  const h=reader({select:async()=>reply('detail',{},{
    outcome:{state:'frozen',result:{status:401,title:'Frozen',detail:'Access ended.',rule:'IFC-062'}}
  })})
  await h.refresh()
  h.one('.pick').click()
  await tick()
  assert.match(h.one('.message').textContent,/frozen.*IFC-062/i)
  assert.doesNotMatch(h.root.textContent,/studio|pending|Installation 01/)
  assert(!h.root.querySelector('.waiting,.queue,.receipt,.inspector'))
})

test('an unread reply allows another read, while a replaced socket clears the view',async()=>{
  let reason={kind:'unread',rule:'IFC-067',detail:'Read again.'}
  const h=reader({select:async()=>reply('detail',{},{
    outcome:{state:'local',result:reason}
  })})
  await h.refresh()
  h.one('.pick').click()
  await tick()
  assert.match(h.one('.message').textContent,/Read incomplete.*Read again.*IFC-067/)
  assert.match(h.one('.check-count').textContent,/Needs checking 0/)
  assert.doesNotMatch(h.root.textContent,/Check original request/)
  reason={kind:'replaced',rule:'IFC-061',detail:'Verify the installation and reconnect.'}
  h.one('.pick').click()
  await tick()
  assert.match(h.one('.message').textContent,/Connection changed.*reconnect.*IFC-061/)
  assert.doesNotMatch(h.root.textContent,/studio|pending|Installation 01/)
  assert(!h.root.querySelector('.waiting,.queue,.receipt,.inspector'))
})

test('a failed first read identifies the selection without claiming a verified caller or loaded pages',async()=>{
  for(const page of [dashboard(),recordsPage()]) {
    page.report.outcome={state:'local',result:{kind:'unread',rule:'IFC-067',detail:'Read again.'}}
    const h=page.page==='records'?dom():reader({refresh:async()=>page})
    if(page.page==='records') await records(h.root,async()=>page).load()
    else await h.refresh()
    assert.match(h.one('.identity').textContent,/Installation 01 · Selected Interface · root/)
    h.one('.binding').click()
    assert.match(h.one('.client').textContent,/reader/)
    assert.doesNotMatch(h.root.textContent,/Acting as|matching records|Loaded pages|Complete for|Needs checking/)
  }
})

test('an Interface mismatch keeps its rule and the operation lookup',async()=>{
  const mismatch=kind=>({state:'local',result:{kind,rule:'IFC-062',detail:'Reply discarded.'}})
  let checked
  const h=reader({
    submit:async input=>input.form==='list'?objects:reply('issues',[],{
      needsChecking:1,check:'bound',outcome:mismatch('uncertain')}),
    select:async input=>{
      checked=input.entry
      return reply('lookup',{}, {outcome:mismatch('unread')})
    }
  })
  await h.refresh()
  h.one('.segment:nth-child(2)').click()
  h.one('[aria-label="Store size"] .primary').click()
  await tick()
  assert.match(h.one('.message').textContent,/Needs checking.*IFC-062/)
  const check=()=>Array.from(h.root.querySelectorAll('button')).find(b=>b.textContent==='Check original request')
  check().click()
  await tick()
  assert.deepEqual(checked,{check:'bound'})
  assert.match(h.one('.message').textContent,/Read incomplete.*IFC-062/)
  assert(check())
  h.invalidate()
})

test('focus preserves ordinary edits only for matching forms and never carries selections forward',async()=>{
  let next=structuredClone(dashboard())
  let sent
  const h=reader({refresh:async()=>next,submit:async input=>{
    if(input.form==='list') return {...objects,generation:next.generation}
    sent=input
    return {...reply('issues',[]),generation:next.generation}
  }})
  await h.refresh()
  h.one('.segment:nth-child(2)').click()
  const issue=()=>h.one('[aria-label="Read issue"] input')
  const inspect=()=>h.one('[aria-label="Inspect object"] select')
  const unselected=inspect().value
  inspect().value='0'
  assert.notEqual(inspect().value,unselected)
  issue().value='REPORT-7'
  issue().focus()
  next=structuredClone(next)
  next.generation='fresh'
  next.forms.find(f=>f.read==='issue').handle='new-form'
  await h.resume()
  assert.equal(issue().value,'REPORT-7')
  assert(h.doc.activeElement===issue())
  assert.equal(inspect().value,unselected)
  h.one('[aria-label="Inspect object"] .primary').click()
  assert.equal(sent,undefined)
  assert.match(h.one('[aria-label="Inspect object"]').textContent,/Choose a current object/)
  h.one('[aria-label="Read issue"] .primary').click()
  await tick()
  assert.deepEqual(sent,{generation:'fresh',form:'new-form',entries:[{field:1,value:{text:'REPORT-7'}}]})
  issue().value='REPORT-8'
  next=structuredClone(next)
  next.forms.find(f=>f.read==='issue').root.control.object[0].limits[0].maxLength=3
  await h.resume()
  assert.equal(issue().value,'')
  assert.match(h.root.textContent,/schema changed/)
  named(h.root,'Discard incompatible drafts').click()
  assert.doesNotMatch(h.root.textContent,/schema changed/)
  issue().value='ABC'
  next=structuredClone(next)
  next.report.actor.admission='other'
  await h.resume()
  assert(!h.root.querySelector('input'))
  assert.match(h.one('.message').textContent,/Superseded/)
})

test('Read forms is the current view and Dashboard is no longer the current page',async()=>{
  const h=reader()
  await h.refresh()
  assert.match(h.one('[aria-current="page"]').textContent,/Dashboard/)
  h.one('.segment:nth-child(2)').click()
  assert(!h.root.querySelector('.rail [aria-current="page"]'))
  assert.equal(h.one('[aria-pressed="true"]').textContent,'Read forms')
})

test('number controls reject underflow and rounding without rejecting equivalent decimal notation',()=>{
  const {doc,root,one}=dom()
  const form=structuredClone(forms.find(f=>f.read==='issues'))
  Object.assign(form.root.control.object[0],{control:'number',required:true,limits:[]})
  const sent=[]
  root.appendChild(readForm(elements(doc),form,[],entries=>sent.push(entries[0].value.number)))
  const enter=text=>{one('input').value=text;one('button.primary').click()}
  for(const text of ['1e-400','-1e-400','1.0000000000000001','9007199254740990.9']) enter(text)
  assert.deepEqual(sent,[])
  const valid=['0.1','1.2500e+1','-0.025','0e-400']
  for(const text of valid) enter(text)
  assert.deepEqual(sent,valid)
})

function named(root,label){
  const button=Array.from(root.querySelectorAll('button')).find(x=>x.textContent.includes(label))
  assert(button,'Missing button '+label)
  return button
}

test('five different populations, hidden ends, typed clients and a Fleet-less wait',async()=>{
  const page=live()
  let sends=0
  const h=reader({refresh:async()=>page,submit:async()=>{sends++;return inspected}})
  await h.refresh()
  for(const [id,n] of [['waiting',2],['running',1],['failed',1],['checking',1],['ended',1]]){
    const metric=()=>h.one('[data-filter="'+id+'"]')
    assert.equal(metric().querySelector('strong span').textContent,String(n))
    metric().click()
    const main=h.one('main')
    assert.equal(main.querySelectorAll('.queue').length,id==='waiting'?2:0)
    assert.equal(main.querySelectorAll('.record').length,['checking','failed'].includes(id)?1:0)
    if(id==='running')assert.match(main.textContent,/later/)
    if(id==='ended')assert.match(main.textContent,/earlier.*lease-ended/)
    metric().click()
  }
  assert.match(h.one('main').textContent,/Awaiting enrollment.*later.*loss/)
  assert.doesNotMatch(h.root.textContent,/earlier|lease-ended/)
  named(h.root,'Show ended').click()
  assert.match(h.root.textContent,/earlier.*lease-ended/)
  named(h.root,'Hide ended').click()
  assert.equal(sends,0)
  named(h.root,'Connected clients').click()
  assert.match(h.one('main').textContent,/app.*reader.*root.*device-p256.*active.*CLT-005.*Never/)
  assert.doesNotMatch(h.one('main').textContent,/Remove/)
  named(h.root,'studio').click()
  await tick()
  assert.match(h.one('.strip').textContent,/request.*pending/)
  assert.doesNotMatch(h.one('.strip').textContent,/outside|inspection-only/)
  assert.match(h.one('.steps').textContent,/turn · 3 steps/)
  assert.doesNotMatch(h.one('.steps').textContent,/unknown/)
  named(h.root,'Inspect Fleet').click()
  h.key('Escape')
  assert.equal(h.doc.activeElement.textContent,'Inspect Fleet')
  page.snapshot.reports[3].outcome.result.data.complete=false
  page.snapshot.reports[3].outcome.result.data.records=[]
  await h.refresh()
  assert.match(h.one('[data-filter=failed]').textContent,/—.*Partial/)
  assert.match(h.one('[data-filter=ended]').textContent,/Partial/)
  h.invalidate()
})

test('palette binds same names by ID, revokes old results and waits for parameters',async()=>{
  let page=live()
  const sent=[]
  const h=reader({refresh:async()=>page,submit:async input=>{
    sent.push(input)
    return reply('inspection',{...inspected.report.outcome.result.data,id:'machine'})
  }})
  await h.refresh()
  const search=()=>{
    named(h.root,'Command').click()
    const input=h.one('.search')
    input.value='work'
    const event=h.doc.createEvent('Event')
    event.initEvent('input',true,true)
    input.dispatchEvent(event)
  }
  search()
  const stale=named(h.one('.inspector'),'Agent · work')
  h.key('Escape')
  named(h.root,'Command').click()
  const oldForm=named(h.one('.inspector'),'Read issue')
  page=live()
  await h.refresh()
  stale.click()
  oldForm.click()
  assert(!h.root.querySelector('.read-form'))
  assert.equal(sent.length,0)
  search()
  const choice=named(h.one('.inspector'),'Machine · work')
  assert.equal(sent.length,0)
  choice.click()
  await tick()
  assert.deepEqual(sent[0].entries,[{field:2,value:{selection:'m'}}])
  named(h.root,'Command').click()
  named(h.one('.inspector'),'Read issue').click()
  assert.equal(h.doc.activeElement,h.one('[aria-label="Read issue"] input'))
  assert.equal(sent.length,1)
  h.invalidate()
})

test('unread inbox keeps a draft through recovery but never across a revoked generation',async()=>{
  let page=structuredClone(dashboard())
  const h=reader({refresh:async()=>page,submit:async()=>({...objects,generation:page.generation})})
  await h.refresh()
  named(h.root,'Read forms').click()
  const field=()=>h.one('[aria-label="Read issue"] input')
  field().value='REPORT-7'
  const old=h.one('[aria-label="Read issue"] .primary')
  page=structuredClone(dashboard())
  page.report.outcome={state:'local',result:{kind:'unread',rule:'IFC-067',detail:'Read again.'}}
  await h.resume()
  assert.match(h.root.textContent,/Stale.*Last successful inbox check/)
  assert(!h.root.querySelector('input'))
  old.click()
  page=structuredClone(dashboard())
  page.generation='new'
  await h.resume()
  assert.equal(field().value,'REPORT-7')
  page.report.outcome={state:'paused',result:{status:401,rule:'CNF-006',title:'Paused',detail:'Root review required.'}}
  await h.resume()
  assert.doesNotMatch(h.root.textContent,/REPORT-7|studio|pending/)
  assert.match(h.root.textContent,/paused.*CNF-006/i)
  page=structuredClone(dashboard())
  await h.refresh()
  named(h.root,'Read forms').click()
  assert.equal(field().value,'')
})

test('Records inspector closes to source and ID, and access loss clears both pages',async()=>{
  const h=dom()
  const app=records(h.root,async next=>next?{...recordsPage(),invocation:null,report:{...recordsPage().report,
    outcome:{state:'frozen',result:{status:401,rule:'CLT-004',title:'Frozen',detail:'Explicit thaw required.'}}}}:
    recordsPage([row,{...row,source:'second'}],'more'))
  await app.load()
  h.root.querySelectorAll('.record')[1].click()
  h.key('Escape')
  assert(!h.root.querySelector('.inspector'))
  assert.match(h.doc.activeElement.textContent,/second/)
  h.one('.record').click()
  await app.load()
  assert.match(h.root.textContent,/CLT-004/)
  assert.doesNotMatch(h.root.textContent,/urn:test|second|read-id/)
})

const freeze={state:'frozen',result:{status:401,rule:'CLT-004',title:'Frozen',detail:'Explicit thaw required.'}}

test('retired Dashboard Records and Instance openers cannot restore a frozen view',async()=>{
  const page=live()
  const h=reader({refresh:async()=>page})
  await h.refresh()
  const stale=[h.one('.record'),named(h.root,'later')]
  page.report.outcome=freeze
  await h.resume()
  for(const item of stale){
    item.click()
    assert.match(h.root.textContent,/CLT-004/)
    assert.doesNotMatch(h.root.textContent,/urn:test|later/)
    assert(!h.root.querySelector('.inspector'))
  }
})

test('retired Records opener cannot redisplay a row after a freeze',async()=>{
  const h=dom()
  const app=records(h.root,async next=>next?{...recordsPage(),report:{...recordsPage().report,outcome:freeze}}:
    recordsPage([row],'more'))
  await app.load()
  const stale=h.one('.record')
  await app.load()
  stale.click()
  assert.match(h.root.textContent,/CLT-004/)
  assert.doesNotMatch(h.root.textContent,/urn:test|read-id/)
  assert(!h.root.querySelector('.inspector'))
})

test('refreshed and replaced views reject detached rows even for reused IDs',async()=>{
  let calls=0
  const page=live()
  const h=reader({refresh:async()=>page,submit:async()=>{calls++;return inspected}})
  await h.refresh()
  const stale=[h.one('.record'),named(h.root,'later'),named(h.one('.rail'),'studio')]
  await h.resume()
  for(const button of stale)button.click()
  assert(!h.root.querySelector('.inspector'))
  assert.equal(calls,0)
  named(h.one('.rail'),'studio').click()
  await tick()
  const detail=named(h.root,'Inspect Fleet')
  const step=h.one('.steps .record')
  named(h.root,'Dashboard').click()
  detail.click()
  step.click()
  assert(!h.root.querySelector('.inspector'))
  h.invalidate()
})

test('Records rejects a changed invocation on a matching successful generation',async()=>{
  const h=dom()
  const app=records(h.root,async next=>next?{...recordsPage(),invocation:null}:recordsPage([row],'more'))
  await app.load()
  await app.load()
  assert.match(h.root.textContent,/Superseded.*IFC-062/)
  assert.doesNotMatch(h.root.textContent,/urn:test|read-id/)
})

test('Machine changed between list and fresh inspection, then recovered',async()=>{
  const page=live()
  const machine=page.snapshot.reports[0].outcome.result.data.objects[2]
  Object.assign(machine,{available:true,reachable:'true'})
  const observed=up=>reply('inspection',{id:machine.id,revision:machine.revision,state:'ready',delays:[],
    facts:[{name:'Available',value:String(up)},{name:'Reachable',value:String(up)},
      ...up?[]:[{name:'Blocking host',value:'host-offline'}]],relations:[],unresolved:[]})
  const h=reader({refresh:async()=>page,submit:async()=>observed(false)})
  await h.refresh()
  named(h.one('.rail'),'Available true').click()
  await tick()
  assert.match(h.one('.projection').textContent,/Effective availabilityfalseReachablefalse.*host-offline/)
  assert.doesNotMatch(h.root.textContent,/availabilitytrue|Reachabletrue|Available true/)
  assert.match(h.one('.rail').textContent,/Available false/)
  Object.assign(machine,{available:false,reachable:'false'})
  page.snapshot.reports.push(observed(true).report)
  await h.resume()
  assert.match(h.one('.projection').textContent,/Effective availabilitytrueReachabletrue/)
  assert.match(h.one('.rail').textContent,/Available true/)
  assert.doesNotMatch(h.root.textContent,/host-offline|Reachablefalse|Available false/)
  page.snapshot.reports.pop()
  Object.assign(machine,{available:true,reachable:'true'})
  await h.resume()
  assert.match(h.one('.rail').textContent,/Available false · Reachable false/)
  assert.match(h.one('.projection').textContent,/Effective availabilityfalseReachablefalse/)
  assert.equal(Array.from(h.one('.projection').querySelectorAll('dt')).filter(n=>n.textContent==='Reachable').length,1)
  h.invalidate()
})

test('a new Fleet revision does not inherit expanded turns',async()=>{
  let page=structuredClone(live())
  const h=reader({refresh:async()=>page,submit:async()=>reply('inspection',page.snapshot.reports[1].outcome.result.data)})
  await h.refresh()
  named(h.one('.rail'),'studio').click()
  await tick()
  h.one('.steps').setAttribute('open','')
  h.one('.steps .record').focus()
  page=structuredClone(live())
  page.snapshot.reports[0].outcome.result.data.objects[0].revision='r3'
  page.snapshot.reports[1].outcome.result.data.revision='r3'
  await h.resume()
  assert(!h.root.querySelector('.steps'))
  named(h.one('.rail'),'studio').click()
  await tick()
  assert(!h.one('.steps').hasAttribute('open'))
  h.invalidate()
})

test('Fleet refresh restores only an authorized source and ID inside its expanded turn',async()=>{
  const page=live()
  const h=reader({refresh:async()=>structuredClone(page)})
  await h.refresh()
  named(h.one('.rail'),'studio').click()
  await tick()
  h.one('.steps').setAttribute('open','')
  const original=h.one('.steps .record')
  original.focus()
  const history=page.snapshot.reports[3].outcome.result.data.records
  history.unshift({...history[0],source:'urn:test:other'})
  await h.resume()
  assert(h.one('.steps').hasAttribute('open'))
  assert.equal(h.doc.activeElement.getAttribute('data-stable'),original.getAttribute('data-stable'))
  assert(h.root.contains(h.doc.activeElement))
  history.splice(1,1)
  await h.resume()
  assert.equal(h.doc.activeElement,h.one('h1'))
  h.invalidate()
})

test('stale inspection handlers cannot open while the view is being replaced',async()=>{
  let release
  let page=live()
  const h=reader({refresh:async()=>page})
  await h.refresh()
  const old=[h.one('.record'),named(h.root,'later')]
  page=new Promise(resolve=>{release=resolve})
  const pending=h.resume()
  for(const button of old)button.click()
  assert(!h.root.querySelector('.inspector'))
  release(live())
  await pending
  for(const button of old){
    h.root.appendChild(button)
    button.click()
    assert(!h.root.querySelector('.inspector'))
  }
  const stale=h.one('.record')
  page=live()
  page.report.outcome={state:'local',result:{kind:'unread',rule:'IFC-067',detail:'Unread inbox'}}
  await h.resume()
  h.root.appendChild(stale)
  stale.click()
  assert(!h.root.querySelector('.inspector'))
})

test('a replaced object and a newer inspection retire old Inspect buttons',async()=>{
  const page=live()
  const h=reader({refresh:async()=>page,submit:async()=>structuredClone(inspected)})
  await h.refresh()
  named(h.one('.rail'),'studio').click()
  await tick()
  const old=named(h.root,'Inspect Fleet')
  named(h.one('.rail'),'studio').click()
  await tick()
  h.root.appendChild(old)
  old.click()
  assert(!h.root.querySelector('.inspector'))
  const current=named(h.root,'Inspect Fleet')
  named(h.root,'Dashboard').click()
  h.root.appendChild(current)
  current.click()
  assert(!h.root.querySelector('.inspector'))
  h.invalidate()
})

test('Records row handlers require the active page after a continuation',async()=>{
  const h=dom()
  let release
  const app=records(h.root,async next=>next?new Promise(resolve=>{release=resolve}):recordsPage([row],'more'))
  await app.load()
  const old=h.one('.record')
  const pending=app.load()
  old.click()
  assert(!h.root.querySelector('.inspector'))
  release(recordsPage([{...row,id:'later'}]))
  await pending
  h.root.appendChild(old)
  old.click()
  assert(!h.root.querySelector('.inspector'))
})

test('action expiry keeps the other wait and Records available through Refresh',async()=>{
  let count=0
  const h=reader({refresh:async()=>{count++;return live()},select:async()=>reply('detail',null,{
    outcome:{state:'local',result:{kind:'action-unavailable',rule:'PND-009',detail:'Outcome unknown.'}}
  })})
  await h.refresh()
  h.one('.pick').click()
  await tick()
  assert.match(h.one('.message').textContent,/Refused.*PND-009/)
  assert.equal(h.one('.waiting').textContent,'1')
  assert.match(h.one('.pick').textContent,/outside/)
  assert(named(h.one('.tools'),'Records'))
  named(h.root,'Refresh').click()
  await tick()
  assert.equal(count,2)
  assert.equal(h.one('.waiting').textContent,'2')
  h.invalidate()
})

test('Records refusal requires a matching generation and actor',async()=>{
  for(const foreign of ['generation','actor']){
    const h=dom()
    const refused=recordsPage()
    refused.invocation=null
    refused.report.outcome=freeze
    if(foreign==='actor')refused.report.actor={...refused.report.actor,admission:'other'}
    else refused.generation='retired'
    const app=records(h.root,async next=>next?refused:recordsPage([row],'more'))
    await app.load()
    await app.load()
    assert.match(h.root.textContent,/Superseded.*IFC-062/)
    assert.doesNotMatch(h.root.textContent,/CLT-004|urn:test/)
  }
})

test('refresh coalesces overlapping focus changes and discards a mixed snapshot',async()=>{
  let release,calls=0
  const h=reader({refresh:async()=>{
    calls++
    if(calls===1)return new Promise(resolve=>{release=resolve})
    const p=live()
    p.snapshot.reports[0]={...p.snapshot.reports[0],actor:{...p.report.actor,admission:'other'}}
    return p
  }})
  const first=h.refresh()
  h.resume()
  h.resume()
  release(live())
  await first
  await tick()
  assert.equal(calls,2)
  assert.match(h.root.textContent,/Superseded/)
  assert.doesNotMatch(h.root.textContent,/studio|pending|worker/)
})

test('parallel grants, hidden consumers and isolated drill-down authority',async()=>{
  const page=live()
  const rows=page.snapshot.reports[0].outcome.result.data.objects
  const resource={...fleet,id:'store',kind:'Resource',name:'Files',owner:'p',selection:'files',machine:'machine'}
  const grant=id=>({id,consumer:'worker',target:'store',state:'ready',name:id,protocol:'mcp',operations:['list'],provenance:['default'],end:null})
  const links=[grant('first'),grant('second')]
  rows.push(resource,{...fleet,id:'p',kind:'Pool',name:'Team',selection:'pool'},
    ...links.map(g=>({...fleet,kind:'Conduit',id:g.id,name:g.name,selection:g.id})))
  const inspect=o=>reply('inspection',{id:o.id,revision:o.revision,state:o.state,delays:[],pending:[],inventory:true,
    relations:o.kind==='Resource'?[...links,{...grant('hidden'),consumer:'hidden-consumer'}]:o.kind==='Agent'?links:[],
    facts:o.kind==='Machine'?[{name:'Blocking host',value:'guest-host',time:'then',source:'provider'}]:[],unresolved:[]})
  page.snapshot.reports.push(...rows.map(o=>inspect(o).report))
  const requests=[]
  const h=reader({refresh:async()=>page,submit:async input=>{
    const id=input.entries[0].value.selection
    requests.push(id)
    return inspect(rows.find(o=>o.selection===id))
  }})
  await h.refresh()
  const follow=async (scope,label)=>{named(h.one(scope),label).click();await tick()}
  await follow('.rail','Files')
  assert.match(h.one('.projection').textContent,/Used by 1 Agent and others you can’t see/)
  assert(!Array.from(h.root.querySelectorAll('button')).some(b=>b.textContent.includes('hidden-consumer')))
  await follow('.projection','first · first')
  await follow('.projection','Consumer')
  await follow('.projection','second · second')
  await follow('.projection','Target')
  assert.deepEqual(requests,['files','first','a','second','files'])
  await follow('.rail','Available unknown')
  assert.match(h.one('.projection').textContent,/Placement.*Current runs unavailable.*guest-host.*provider.*then/)
  assert.match(h.one('.projection').textContent,/Files/)
  h.invalidate()
})

test('partial failed attempts and old unknowns never create current totals',async()=>{
  const page=live()
  const history=page.snapshot.reports[3].outcome.result.data
  history.records=[{...row,id:'unidentified',outcome:'failed',attempt:null},{...row,id:'refused',outcome:null,reason:'refused'},row]
  page.snapshot.reports[1].outcome.result.data.unresolved=[]
  page.snapshot.instances=null
  const h=reader({refresh:async()=>page})
  await h.refresh()
  assert.match(h.one('[data-filter=checking]').textContent,/Needs checking 0/)
  assert.match(h.one('[data-filter=failed]').textContent,/—.*Partial/)
  assert.match(h.one('[data-filter=running]').textContent,/—.*Unavailable/)
  assert.match(h.root.textContent,/Historical unknown/)
  h.invalidate()
})

test('only a linked attempt contributes to a turn and refusal is separate',async()=>{
  const page=live()
  const history=page.snapshot.reports[3].outcome.result.data
  history.records.push({...row,id:'separate',fleet:fleet.id,invocation:null},
    {...row,id:'outside',fleet:'another',serving:'turn',invocation:'foreign'},
    {...row,id:'refusal',outcome:'failed',reason:'refused',invocation:'refused'})
  const h=reader({refresh:async()=>page,submit:async()=>inspected})
  await h.refresh()
  assert.match(h.one('[data-filter=failed]').textContent,/Failed 1/)
  named(h.root,'studio').click()
  await tick()
  assert.match(h.one('.steps').textContent,/turn · 3 steps/)
  assert.doesNotMatch(h.one('.steps').textContent,/foreign|separate/)
  assert.match(h.one('main').textContent,/Unlinked evidence.*separate/)
  page.report.outcome.result.data=[]
  await h.resume()
  assert.match(h.one('.strip').textContent,/waiting · 0/)
  assert.doesNotMatch(h.one('.rail').textContent,/request/)
  assert.match(h.one('main').textContent,/left the inbox without a proved result/)
  h.invalidate()
})

test('an incomplete inspection cannot prove zero and an old lookup cannot send',async()=>{
  const page=live()
  page.snapshot.inspected=false
  page.snapshot.reports[1].outcome.result.data.unresolved=[]
  page.checks=['old']
  let calls=0
  const h=reader({refresh:async()=>page,select:async()=>{calls++;return detail}})
  await h.refresh()
  assert.match(h.one('[data-filter=checking]').textContent,/—.*Partial/)
  const lookup=named(h.root,'Check original request')
  page.checks=['next']
  await h.resume()
  lookup.click()
  assert.equal(calls,0)
  h.invalidate()
})

test('only ended work stays discoverable and revealing it is passive',async()=>{
  const page=live()
  page.snapshot.instances=page.snapshot.instances.slice(0,1)
  page.snapshot.reports[3].outcome.result.data.gaps=[{source:'missing',ids:[],cause:'purged'}]
  let sends=0
  const h=reader({refresh:async()=>page,submit:async()=>{sends++}})
  await h.refresh()
  assert.match(h.one('[data-filter=ended]').textContent,/Ended 1.*Partial/)
  assert.doesNotMatch(h.one('main').textContent,/earlier/)
  named(h.root,'Show ended').click()
  named(h.root,'earlier').click()
  assert.match(h.one('.inspector').textContent,/lease-ended/)
  h.key('Escape')
  named(h.root,'Hide ended').click()
  assert.equal(sends,0)
  assert.doesNotMatch(h.one('main').textContent,/earlier/)
  h.invalidate()
})
