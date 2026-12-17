import assert from 'node:assert/strict'
import {test} from 'node:test'
import {createDocument} from 'domino'
import {interact} from '../screens/interact.ts'
import {records} from '../screens/records.ts'
import {elements} from '../components/dom.ts'
import {receiptVisible} from '../components/keyboard.ts'
import {readForm} from '../forms.ts'
import forms from './forms.json' with {type:'json'}
import {dashboard,action,objects,detail,inspected,row,recordsPage,reply,fleet} from './data.mjs'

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
