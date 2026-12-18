import {evidence,members,turns,range} from './snapshot.ts'
import {describe,dock,positions,readiness,recordButton,recordFacts} from './inspect.ts'
import {elements} from '../components/dom.ts'
import {frame,keyboard,type Place} from '../components/frame.ts'
import {activity} from '../components/activity.ts'
import {response,local,explanation,revoked,bindingLost,failure} from '../components/response.ts'
import {readForm,titles} from '../forms.ts'
import type {Action,Delay,Entry,Form,Identity,ObjectRow,Open,Page,Selection,Submission,View} from '../display.ts'

type Dashboard = Extract<Page,{page:'dashboard'}>
type Result = Extract<Page,{page:'read'}>
export type MainPort = {
  refresh():Promise<Dashboard>
  select(input:Selection):Promise<Result>
  submit(input:Submission):Promise<Result>
  records(input:Open):Promise<void>
}

export function sameActor(a:Identity,b:Identity) {
  return a.installation===b.installation && a.interface===b.interface && a.admission===b.admission
}

export function interact(root:HTMLElement, port:MainPort) {
  const doc=root.ownerDocument
  const ui=elements(doc)
  const {el,button,mark}=ui
  const parts=activity(ui)
  let page: Dashboard|undefined
  let actor: Identity|undefined
  let rows:ObjectRow[]=[]
  let delays:Delay[]=[]
  let waiting:Action[]=[]
  const missing=new Set<string>()
  const checks=new Set<string>()
  let needsChecking=0
  let selected:Place|undefined
  let lastFleet:string|undefined
  let checked:string|undefined
  let data=evidence()
  let settings=false
  let filter=''
  let showEnded=false
  let queuedRefresh=false
  let viewKey=''
  let staleDraft=false
  const position=positions()
  const retiredDrafts=new Map<string,HTMLElement>()
  let since:string|undefined
  let reference:string|undefined
  let showingForms=false
  let result:HTMLElement|undefined
  let notice:HTMLElement|undefined
  let opener:HTMLButtonElement|undefined
  type Receipt=ReturnType<typeof parts.receipt>
  let receipts:Receipt[]=[]
  function retireLinks() {
    receipts=receipts.filter(receipt=>!receipt.expired())
    for(const receipt of receipts) {
      const link=receipt.node.querySelector('button')
      if(link) link.parentNode?.removeChild(link)
    }
  }
  let busy=false
  let epoch=0

  function reset() {
    page=undefined
    actor=undefined
    waiting=[]
    editors.clear()
    retiredDrafts.clear()
    staleDraft=false
    position.clear()
    viewKey=''
    needsChecking=0
    data=evidence()
    filter=''
    settings=showEnded=queuedRefresh=false
    missing.clear()
    checks.clear()
    rows=[]
    delays=[]
    selected=undefined
    lastFleet=undefined
    checked=undefined
    since=undefined
    result=reference=opener=undefined
    for(const receipt of receipts) receipt.cancel()
    receipts=[]
    showingForms=false
  }
  function close() {
    const dock=root.querySelector('.dock')
    if (!dock) return
    dock.parentNode?.removeChild(dock)
    opener?.setAttribute('aria-pressed','false')
    if(opener && root.contains(opener)) opener.focus()
    else root.querySelector('h1')?.focus()
    opener=undefined
  }
  keyboard(root,close)
  const currentActor=()=>({installation:actor?.installation ?? 'No installation',
    actingAs:actor?.interface ?? 'No Interface',selectionOnly:!!actor&&!page})
  function focus(selector:string) {root.querySelector<HTMLElement>(selector)?.focus()}
  function stop(message:HTMLElement) {
    ++epoch
    reset()
    notice=message
    render()
    focus('.message')
  }

  function failed(reason:unknown) {
    const why=failure(reason)
    if (bindingLost(why)) return stop(local(ui,why))
    reference=undefined
    retireLinks()
    result=undefined
    if (why.kind==='local-unavailable'||why.rule==='LIF-031') {
      page=undefined
      selected=undefined
      rows=[]
    }
    notice=local(ui,why)
    render()
    focus('.message')
  }

  async function run(work:(round:number)=>Promise<void>) {
    if (busy) return
    busy=true
    const round=++epoch
    root.setAttribute('aria-busy','true')
    try {await work(round)} catch(error) {
      if(round===epoch) failed(error)
    } finally {
      busy=false
      root.removeAttribute('aria-busy')
      if(queuedRefresh && round===epoch){queuedRefresh=false;void refresh(true)}
    }
  }

  function accept(next:Page,action?:Action) {
    const {report}=next
    if ((actor && !sameActor(actor,report.actor)) ||
      (next.page==='read' && next.generation!==page?.generation)) {
      stop(response(ui,'superseded','The active reader changed. Refresh before inspecting anything.','IFC-062'))
      return
    }
    const outcome=report.outcome
    if (revoked(outcome) && outcome.state!=='succeeded') {
      stop(explanation(ui,outcome))
      return
    }
    actor=report.actor
    needsChecking=report.needsChecking
    if(report.check) checks.add(report.check)
    if(outcome.state!=='succeeded') {
      notice=explanation(ui,outcome)
      if(action && outcome.state==='local' && outcome.result.kind==='action-unavailable'){
        waiting=waiting.filter(a=>a!==action)
        data.details.delete(action.id)
        data.pending.delete(action.id)
        render()
        focus('.message')
        return
      }
      retireLinks()
      reference=undefined
      result=undefined
      if(next.page==='dashboard'||outcome.state==='conflict'||outcome.state==='unavailable'||
        (outcome.state==='local' && ['IFC-061','LIF-031'].includes(outcome.result.rule))) {
        page=selected=undefined
        rows=[]
      }
      render()
      focus('.message')
      return
    }
    return outcome.result
  }

  function refresh(passive=false) {
    if(busy){queuedRefresh=true;return}
    return run(async round=>{
      const prior=passive ? selected : undefined
      const formsOpen=passive && showingForms
      close()
      const next=await port.refresh()
      if(round!==epoch) return
      if(next.checks) {checks.clear();for(const handle of next.checks) checks.add(handle)}
      const inbox=accept(next)
      if(!inbox) return
      if(next.page!=='dashboard'||inbox.view!=='inbox') throw new Error()
      page=next
      notice=result=reference=undefined
      retireLinks()
      const fresh=new Map(inbox.data.map(a=>[a.id,a]))
      for(const prior of waiting) if(!fresh.has(prior.id)) missing.add(prior.id)
      for(const id of fresh.keys()) missing.delete(id)
      waiting=[...fresh.values()]
      checked=new Date().toISOString().slice(0,19).replace('T',' ')+' UTC'
      since??=checked
      rows=[]
      delays=[]
      selected=undefined
      showingForms=formsOpen
      const list=next.forms.find(f=>f.read==='list')
      data=evidence(next.snapshot)
      if(next.snapshot) {
        for(const report of next.snapshot.reports){
          if(!sameActor(next.report.actor,report.actor))return stop(response(ui,'superseded','The selected client changed.','IFC-062'))
          const outcome=report.outcome
          if(outcome.state!=='succeeded'){
            if(revoked(outcome))return stop(explanation(ui,outcome))
            notice=explanation(ui,outcome)
          }
        }
        rows=data.listed??[]
        delays=[...data.delays.values()].filter(d=>!fresh.has(d.id))
        reference=next.snapshot.reference??undefined
        if(!data.clients)settings=false
      } else if(list) {
        const reply=await port.submit({generation:next.generation,form:list.handle,entries:[]})
        if(round!==epoch) return
        const view=accept(reply)
        if(!view) return
        if(view.view!=='objects') throw new Error()
        rows=view.data.objects
        delays=view.data.delays
        reference=reply.reference ?? undefined
      }
      for(const read of editors.keys()) if(!next.forms.some(f=>f.read===read)){
        editors.delete(read)
        retiredDrafts.delete(read)
      }
      staleDraft=retiredDrafts.size>0
      if(!rows.some(r=>r.kind==='Fleet' && r.selection && r.id===lastFleet)) lastFleet=undefined
      if(prior) {
        const current=rows.find((row):row is Place=>!!row.selection && row.kind===prior.kind && !row.template &&
          row.id===prior.id && row.revision===prior.revision)
        if(current) {
          const observed=data.inspections.get(current.id)
          if(observed && observed.revision===current.revision){
            selected=current
          }else{
          const inspection=inspectionInput(current)
          if(inspection) {
            const reply=await port.submit(inspection)
            if(round!==epoch) return
            const view=accept(reply)
            if(!view) return
            if(view.view!=='inspection'||view.data.id!==current.id||view.data.revision!==current.revision) {
              return stop(response(ui,'stale','The Fleet changed. Refresh to verify its revision.','LIF-031'))
            }
            selected=current
            data.inspections.set(current.id,view.data)
            reference=reply.reference ?? undefined
            result=projection(view)
          }
          }
        }
      }
      const active=doc.activeElement
      const region=active?.closest('[data-region]')?.getAttribute('data-region')
      render()
      if(!passive) focus('h1')
      else if(active?.closest('.read-form') && root.contains(active)) (active as HTMLElement).focus()
      else if(region==='identity'||!region) focus('.binding')
      else if(region==='content'){
        if(!root.contains(doc.activeElement)||!doc.activeElement?.hasAttribute('data-stable'))focus('h1')
      }
      else focus('[data-region="'+region+'"] button')
    })
  }

  function openRecords() {
    if(page && reference) {
      const input={generation:page.generation,reference}
      void run(()=>port.records(input))
    }
  }

  function inspect(action:Action,source:HTMLButtonElement) {
    if (!page || !waiting.includes(action)) return
    const generation=page.generation
    void run(async round=>{
      close()
      const reply=await port.select({generation,entry:{action:action.handle}})
      if(round!==epoch) return
      const view=accept(reply,action)
      if(!view) return
      if(view.view!=='detail'||view.data.id!==action.id) throw new Error()
      opener=source
      const d=view.data
      const aside=el('aside','inspector',{'aria-label':'Inspector','data-region':'inspector'},
        ui.identity(currentActor()),el('div','subject',{},mark('ember','large'),
          el('div','',{},el('div','label',{},'Viewing · Action'),el('h2','subhead',{tabindex:'-1'},d.id))),
        parts.facts([['Kind',d.kind],['Expires',d.expiry],['State',d.state]]),
        parts.withheld('review','Review',d.state==='awaiting-enrollment'
          ? 'A qualifying signing key is required. Check enrollment with the owner.'
          : 'Native review is unavailable in this build. Use the CLI to review the action.','PND-002 · D-74'))
      const dismiss=button('Close inspector')
      ui.onClick(dismiss,close)
      root.querySelector('.frame')!.appendChild(el('div','dock',{open:''},dismiss,aside))
      focus('.inspector h2')
    })
  }

  function projection(view:View) {
    const pane=el('section','details surface projection',{'aria-label':'Read result'},
      el('h2','subhead',{tabindex:'-1'},'Read result'))
    switch(view.view) {
      case 'objects':
        for(const row of view.data.objects) pane.appendChild(el('article','entry',{},mark('cobalt'),
          el('div','',{},el('strong','',{},row.kind+' · '+row.name+(row.template?' · Template':'')),
            parts.facts([['ID',row.id],['Revision',row.revision],['State',row.state],['Owner',row.owner],
              ['Machine',row.machine],['Running',row.running],['Declared isolation',row.isolation]]))))
        if(!view.data.objects.length) pane.appendChild(el('p','',{},'No visible objects matched.'))
        for(const d of view.data.delays) pane.appendChild(parts.delay(d))
        break
      case 'inspection':
        pane.appendChild(parts.facts([['ID',view.data.id],['Revision',view.data.revision],['State',view.data.state]]))
        pane.appendChild(describe(ui,view.data,rows,data,select))
        for(const d of view.data.delays) pane.appendChild(parts.delay(d))
        break
      case 'store':
        pane.appendChild(parts.facts([['Bytes',view.data.bytes],['Warning at',view.data.threshold],
          ['Warning',view.data.warning?'Yes':'No']]))
        break
      case 'issues':
        for(const issue of view.data) pane.appendChild(parts.facts([['Issue',issue.identifier],
          ['State',issue.closed?'Closed':'Open'],['Updated',issue.updatedAt]]))
        if(!view.data.length) pane.appendChild(el('p','',{},'No visible issues matched.'))
        break
      case 'lookup':
        pane.appendChild(parts.facts([['Invocation',view.data.invocation],['Attempt',view.data.attempt],
          ['Outcome',view.data.outcome ?? 'Needs checking']]))
        break
      default: throw new Error()
    }
    return pane
  }

  function complete(reply:Result, title:string, place?:Place, check?:string) {
    const view=accept(reply)
    if(!view) return
    notice=undefined
    if(view.view==='objects') {
      // A filtered form result replaces selection handles. Do not join it to
      // another list's inspections, placements or grant destinations.
      data=evidence()
      settings=false
      rows=view.data.objects
      delays=view.data.delays
      selected=undefined
    }
    if(place) {
      if(view.view!=='inspection'||view.data.id!==place.id||view.data.revision!==place.revision) {
        return stop(response(ui,'stale','The Fleet changed. Refresh to verify the current revision.','LIF-031'))
      }
      selected=place
      settings=false
      if(place.kind==='Fleet')lastFleet=place.id
      showingForms=false
    }
    if(view.view==='inspection')data.inspections.set(view.data.id,view.data)
    result=projection(view)
    reference=reply.reference ?? undefined
    retireLinks()
    let message=title+' · Read succeeded'
    let invocation=reply.report.invocation
    if(view.view==='lookup') {
      const end=view.data.outcome
      if(end==='succeeded'||end==='failed') {
        if(check) checks.delete(check)
        showingForms=false
        message='Original request · '+end
        invocation=view.data.invocation
      } else invocation=null
    }
    if(invocation) receipts.unshift(parts.receipt(currentActor(),message,invocation,reference?openRecords:undefined))
    render()
    focus(check && !showingForms && waiting.length ? '.pick' : 'h1')
  }

  function submit(form:Form,entries:Entry[]) {
    if(!page?.forms.includes(form)||busy) return
    const input={generation:page.generation,form:form.handle,entries}
    void run(async round=>{
      const reply=await port.submit(input)
      if(round===epoch){
        if(reply.report.outcome.state==='succeeded')editors.delete(form.read)
        complete(reply,titles[form.read])
      }
    })
  }

  function inspectionInput(place:Place) {
    const form=page?.forms.find(f=>f.read==='inspect')
    const control=form?.root.control
    const slot=control && typeof control==='object' && 'object' in control && control.object.find(f=>f.control==='selection')
    if(page && form && slot) return {generation:page.generation,form:form.handle,
      entries:[{field:slot.handle,value:{selection:place.selection}}]}
  }

  function select(place:Place) {
    if(!rows.includes(place)||!place.selection||busy)return
    close()
    const input=inspectionInput(place)
    if(!input) return failed({kind:'withheld-locally',rule:'IFC-033',detail:'No inspection form is available.'})
    void run(async round=>{
      const reply=await port.submit(input)
      if(round===epoch) complete(reply,'Inspect '+place.kind,place)
    })
  }

  function lookup(check:string) {
    if(!page||!checks.has(check)) return
    const generation=page.generation
    void run(async round=>{
      const reply=await port.select({generation,entry:{check}})
      if(round===epoch) complete(reply,'Check',undefined,check)
    })
  }

  // An ordinary editor holds only field edits. Refresh must replace its form
  // handle. Inspection captures listed selections, so always build it anew.
  function ordinary(form:Form) {
    let current=form
    const node=readForm(ui,form,[],entries=>submit(current,entries))
    return {node,schema:JSON.stringify(form.root),bind:(next:Form)=>{current=next}}
  }
  const editors=new Map<Form['read'],ReturnType<typeof ordinary>>()

  function reason(action:Action){
    const item=data.details.get(action.id)??data.pending.get(action.id)
    return item?item.kind+' · '+(item.state==='awaiting-enrollment'?'Awaiting enrollment':item.state):'Eligible action · Interface'
  }
  function inboxFor(place?:Place){
    if(!place||!page?.snapshot)return waiting
    return waiting.filter(a=>{
      const subjects=data.pending.get(a.id)?.subjects??[]
      return subjects.includes(place.id)||(place.kind==='Fleet'&&members(rows,place.id,subjects))
    })
  }
  function rowState(row:ObjectRow){
    const life=row.state??'Unknown'
    if(row.kind==='Machine'){
      const observed=data.inspections.get(row.id)
      const current=readiness(row,observed)
      return '◉ '+(observed?.state??life)+' · Available '+current.available+' · Reachable '+current.reachable
    }
    if(row.kind==='Agent'||row.kind==='Resource')return '◉ '+life+' · Run '+(row.running??'unknown')
    if(row.kind==='Interface'&&row.id===actor?.interface)return '◉ '+life+' · '+(data.clients?.find(c=>c.id===actor?.admission)?.state??'admission unknown')
    if(row.kind==='Conduit')return '◉ '+(life==='ready'?'Open':life)
    if(row.kind==='Fleet'&&row.selection){
      const waits=inboxFor(row as Place)
      const blocked=data.inspections.get(row.id)?.facts?.some(f=>f.name==='blocked'&&f.value==='true')
      return ['◉ '+life,blocked?'Blocked':'',...waits.map(a=>a.id+' · '+reason(a))].filter(Boolean).join(' · ')
    }
    return '◉ '+life
  }
  function clients(){
    if(!page||!data.clients||busy)return
    close()
    selected=result=undefined
    showingForms=false
    settings=true
    render()
    focus('h1')
  }
  function showDetail(source:HTMLButtonElement,detail:HTMLElement){
    if(!page||busy)return
    close()
    opener=source
    source.setAttribute('aria-pressed','true')
    root.querySelector('.frame')?.appendChild(dock(ui,detail,close))
    focus('.inspector h2')
  }
  function palette(){
    if(!page||busy)return
    const current=page
    const search=el('input','search',{type:'search',id:'search',autocomplete:'off'})
    const results=el('div','inspect-group')
    const entries:[string,()=>void][]=[['Dashboard',()=>{selected=result=undefined;showingForms=settings=false;render();focus('h1')}]]
    if(data.clients)entries.push(['Connected clients',clients])
    if(reference)entries.push(['Records',openRecords])
    if(waiting.length) {
      const action=waiting[0]!
      entries.push(['Next waiting · '+action.id,()=>inspect(action,root.querySelector<HTMLButtonElement>('.pick')??root.querySelector<HTMLButtonElement>('.tools button')!)])
    }
    for(const row of rows)if(row.selection)entries.push([row.kind+' · '+row.name+' · '+row.id,()=>select(row as Place)])
    for(const form of current.forms)entries.push([titles[form.read],()=>{
      if(form.read==='store-size'){submit(form,[]);return}
      settings=false
      selected=result=undefined
      showingForms=true
      render()
      const node=root.querySelector<HTMLElement>('[aria-label="'+titles[form.read]+'"]')
      node?.querySelector<HTMLElement>('input,select,button')?.focus()
    }])
    function update(){
      results.textContent=''
      for(const [label,go] of entries)if(label.toLowerCase().includes(search.value.toLowerCase())){
        const pick=button(label)
        ui.onClick(pick,()=>{
          if(current!==page||busy||!root.contains(pick))return
          close()
          go()
        })
        results.appendChild(pick)
      }
    }
    const trigger=Array.from(root.querySelectorAll<HTMLButtonElement>('.tools button')).find(b=>b.textContent==='Command')
    if(!trigger)return
    showDetail(trigger,el('section','',{},el('h2','subhead',{tabindex:'-1'},'Command'),
      el('label','label',{for:'search'},'Search loaded objects, places, waiting items and available reads'),search,results))
    search.addEventListener('input',update)
    update()
    search.focus()
  }
  root.addEventListener('keydown',e=>{
    if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'){e.preventDefault();palette()}
  })
  function counts(body:HTMLElement){
    const box=el('section','tallies',{'aria-label':'Dashboard filters'})
    const checking=page?.snapshot?data.unresolved.size:needsChecking+missing.size
    function metric(id:string,label:string,n:number,scope:string,coverage:boolean|undefined) {
      const amount=coverage||n?String(n):'—'
      const text=coverage===undefined?'Unavailable':coverage?'Complete':'Partial'
      const pick=el('button','metric '+(id==='checking'?'check-count':''),{type:'button',
        'aria-pressed':String(filter===id),'data-filter':id,'data-stable':'metric-'+id},
        el('strong','',{},label+' ',el('span',id==='waiting'?'waiting':'',{},amount)),
        el('small','',{},scope+' · '+text),el('small','checked',{},checked))
      ui.onClick(pick,()=>{
        if(!root.contains(pick)||busy)return
        filter=filter===id?'':id
        render()
        focus('[data-filter="'+id+'"]')
      })
      box.appendChild(pick)
    }
    metric('waiting','Waiting on you',waiting.length,'Eligible actions · Interface',true)
    metric('checking','Needs checking',checking,page?.snapshot?'Invocations · inspected objects':'This window · Since '+since,page?.snapshot?data.inspected:true)
    metric('running','Running',data.running.length,'Instances · visible runs',data.known?true:undefined)
    metric('failed','Failed',data.failed.length,'Attempts · filtered Records',data.failedComplete)
    metric('ended','Ended',data.ended.length,'Instances · loaded range',data.known?data.complete:undefined)
    body.appendChild(el('header','group',{},el('h1','heading',{tabindex:'-1'},'Dashboard'),box))
  }
  function recordStep(row:typeof data.records[number]){
    return recordButton(ui,row,false,source=>{
      if(data.records.includes(row))showDetail(source,recordFacts(ui,row))
    })
  }
  function work(body:HTMLElement){
    if(filter==='waiting')return
    const add=(row:typeof data.records[number])=>body.appendChild(recordStep(row))
    if(!filter||filter==='checking'){
      for(const id of data.unresolved){
        const linked=data.historical.get(id)
        if(linked)add(linked)
        else body.appendChild(el('p','',{},'Unresolved invocation · '+id+' · Record unavailable in this range'))
      }
    }
    if(!filter || filter==='failed')for(const row of data.failed)add(row)
    if(!filter){
      for(const row of data.historical.values())if(!row.invocation||!data.unresolved.has(row.invocation)){
        body.appendChild(el('h2','label',{},'Historical unknown · current state unverified'))
        add(row)
      }
      const toggle=button((showEnded?'Hide':'Show')+' ended work')
      ui.onClick(toggle,()=>{showEnded=!showEnded;render();focus('.end-filter')})
      toggle.classList.add('end-filter')
      if(data.ended.length)body.appendChild(toggle)
    }
    for(const run of data.instances){
      if(filter?run.state!==filter:!showEnded&&run.state==='ended')continue
      const object=rows.find(r=>r.id===run.object)
      const item=button((object?.name??run.object)+' · '+run.id+' · '+run.state+' · '+(run.state==='ended'?run.cause??'Cause unavailable':''))
      item.setAttribute('data-stable',run.id)
      ui.onClick(item,()=>{
        if(data.instances.includes(run))showDetail(item,el('section','details',{},el('h2','subhead',{tabindex:'-1'},run.id),
          parts.facts([['State',run.state],['End cause',run.state==='ended'?run.cause:null],['Message',run.message]])))
      })
      body.appendChild(item)
    }
    if(!filter)for(const row of rows.filter(r=>!r.template&&(r.kind==='Agent'||r.kind==='Resource')&&!rows.some(o=>o.id===r.owner))){
      const item=button(row.name+' · '+rowState(row))
      if(row.selection)ui.onClick(item,()=>select(row as Place))
      else item.disabled=true
      body.appendChild(item)
    }
    if(!data.known)body.appendChild(el('p','muted',{},'Instance counts unavailable. This list supplies no Instance IDs.'))
    body.appendChild(el('p','muted',{},range(data.records)+' · '+(data.complete?'Complete for this selection':'Partial coverage')))
  }
  function objectActivity(body:HTMLElement,place:Place){
    const info=data.inspections.get(place.id)
    if(info){
      const detail=button('Inspect '+place.kind)
      detail.setAttribute('data-stable',place.id)
      ui.onClick(detail,()=>{
        if(selected===place && data.inspections.get(place.id)===info)showDetail(detail,projection({view:'inspection',data:info}))
      })
      body.appendChild(detail)
      if(!result && !['Fleet','Agent'].includes(place.kind))body.appendChild(projection({view:'inspection',data:info}))
    }
    const {groups,separate}=turns(data.records,place.kind,place.id)
    const area=el('section','group',{'aria-label':'Activity'},el('h2','label',{},'Activity · '+checked),
      el('p','muted',{},range(data.records)+' · '+(data.complete?'Filtered':'Partial · history may have gaps')))
    for(const [id,steps] of groups){
      area.appendChild(el('details','surface steps',{'data-turn':id},el('summary','',{'data-stable':'turn-'+id},'Invocation '+id+' · '+steps.length+' steps'),...steps.map(recordStep)))
    }
    if(separate.length)area.appendChild(el('section','',{},el('h3','label',{},'Unlinked evidence'),...separate.map(recordStep)))
    if(!groups.size&&!separate.length)area.appendChild(el('p','muted',{},'No linked evidence in the loaded range.'))
    body.appendChild(area)
  }

  function render() {
    if(viewKey)position.save(root.querySelector('.content'),viewKey)
    viewKey=selected?JSON.stringify([selected.kind,selected.id,selected.revision]):showingForms?'forms':settings?'settings':'dashboard'
    const previous=new Map(editors)
    const actorLabel=currentActor()
    const fleets=rows.filter((row):row is Place=>row.kind==='Fleet' && !!row.selection && !row.template)
    const last=fleets.find(f=>f.id===lastFleet)
    const body=el('main',!page?'limited':showingForms?'forms':selected?'fleet':'inbox')
    const heading=(text:string)=>el('h1','heading',{tabindex:'-1'},text)
    const queued=(shape:'card'|'row')=>inboxFor(selected).map(a=>parts.queue(a,actorLabel,shape,source=>inspect(a,source),reason(a)))
    function dashboard() {
      if(selected||showingForms||settings){
        selected=result=undefined
        showingForms=settings=false
        render()
      }
      focus('h1')
    }
    function forms() {
      if (busy) return
      settings=false
      showingForms=true
      selected=undefined
      result=undefined
      render()
      focus('h1')
    }
    if(!page) {
      body.appendChild(heading('Dashboard'))
      if(checked) body.appendChild(el('p','muted',{},'Stale · Last successful inbox check · '+checked))
      body.appendChild(notice ?? response(ui,'loading','Checking the active Interface.'))
    } else {
      if(settings){
        body.appendChild(heading('Connected clients'))
        for(const c of data.clients??[]){
          body.appendChild(el('section','details surface',{},el('h2','subhead',{},c.name),
            parts.facts([['Client ID',c.id],['Interface',actor?.interface??null],['Device',c.device],['State',c.state],
              ['Admitted','Time unavailable under CLT-005'],['Last used',c.last_use??'Never']])))
        }
      }else if(showingForms) {
        body.appendChild(heading('Read forms'))
      } else if(selected) {
        const all=button('All waiting items')
        ui.onClick(all,dashboard)
        body.appendChild(el('div','pinned',{},el('div','page-title inline',{},mark('cobalt'),heading(selected.name)),
          el('p','muted',{},selected.kind+' · Inbox checked '+checked),
          el('section','strip surface',{'aria-label':'Interface waiting items'},
            el('div','between',{},el('h2','label warning',{},'Interface waiting · '+inboxFor(selected).length),all),...queued('row'))))
      } else {
        counts(body)
        const back=button('Back to last Fleet')
        if(last) ui.onClick(back,()=>select(last))
        body.appendChild(el('div','between scope',{},last?back:undefined,el('span','label',{},'Inbox checked '+checked)))
      }
      if(notice) body.appendChild(notice)
      for(const receipt of receipts) if(!receipt.expired()) body.appendChild(receipt.node)
      if(result) body.appendChild(result)
      if(!filter)for(const id of missing) body.appendChild(response(ui,'uncertain',
        'Action '+id+' left the inbox without a proved result. Check its record in the CLI.','PND-002'))
      if(!filter||(!page.snapshot&&filter==='checking'))for(const check of checks) {
        const checkButton=button('Check original request')
        ui.onClick(checkButton,()=>lookup(check))
        body.appendChild(checkButton)
      }
      if(settings){
        body.appendChild(el('p','muted',{},'Client status is read-only. Use the CLI for admission changes.'))
      } else if (showingForms) {
        for(const f of page.forms) {
          if(f.read==='inspect') {
            body.appendChild(readForm(ui,f,rows,entries=>submit(f,entries)))
            continue
          }
          const prior=previous?.get(f.read)
          if(prior && prior.schema!==JSON.stringify(f.root)){
            retiredDrafts.set(f.read,prior.node)
            staleDraft=true
          }
          const editor=prior?.schema===JSON.stringify(f.root) ? prior : ordinary(f)
          editor.bind(f)
          editors.set(f.read,editor)
          body.appendChild(editor.node)
        }
        if(staleDraft){
          const discard=button('Discard incompatible drafts')
          ui.onClick(discard,()=>{retiredDrafts.clear();staleDraft=false;render()})
          body.insertBefore(el('section','surface',{},el('p','',{},'The schema changed. The old edits were set aside and cannot be sent.'),discard),body.firstChild)
        }
      } else if(selected) {
        const members=rows.filter(row=>row.owner===selected?.id && !row.template)
        objectActivity(body,selected)
        if(selected.kind==='Fleet' || selected.kind==='Pool')body.appendChild(el('section','journal',{tabindex:'0','aria-label':'Fleet snapshot'},
          el('h2','label',{},selected.kind==='Fleet'?'Listed Agents · Refresh for updates':'Listed Resources'),
          ...members.map(m=>el('article','entry',{},mark('cobalt'),
            el('div','',{},el('strong','',{},m.name),el('p','',{},m.running ?? 'Running condition unavailable')))),
          members.length?undefined:el('p','muted',{},'No members in this list.'),
          el('p','muted',{},'Live journal and enforcement status unavailable. Check the CLI before acting.')))
      } else {
        if(!filter || filter==='waiting')body.appendChild(waiting.length ? el('section','group',{},el('header','inline',{},mark('ember','small'),
          el('h2','subhead',{},'Interface inbox'),el('span','label',{},data.pending.size?'Visible subjects only':'Fleet links unavailable')),
          el('div','cards',{},...queued('card'))) : response(ui,'clear','No eligible actions at the last inbox check.'))
        if(!filter)for(const d of delays) body.appendChild(parts.delay(d))
        work(body)
        for(const row of rows.filter(r=>r.kind==='Fleet' && !r.template && !r.selection)) {
          body.appendChild(parts.withheld('fleet-'+rows.indexOf(row),row.name,'The Fleet identity or revision could not be verified. Refresh to check again.','LIF-031'))
        }
      }
      for(const m of page.missing) body.appendChild(parts.withheld('missing-'+m.read,titles[m.read],
        m.reason.detail+' Refresh after checking the grant.',m.reason.rule))
      if(page.snapshot&&!data.clients)body.appendChild(parts.withheld('client-list','Connected clients',
        'Client status needs the current root management route and a successful list-clients.v1 reply.','CLT-005'))
      if(!reference) body.appendChild(parts.withheld('records','Records',
        'No current record selection is available. Refresh the list or complete a read.','REC-008'))
    }
    root.textContent=''
    root.appendChild(frame(ui,actorLabel,body,{
      client:actor?.admission ?? 'No active client',waiting:page?waiting.length:undefined,
      objects:page?rows:[],selected,forms:showingForms,dashboard:page?dashboard:undefined,reads:forms,
      state:rowState,settings,clients:page&&data.clients?clients:undefined,command:page?palette:undefined,
      select,refresh:()=>refresh(true),records:page&&reference?openRecords:undefined
    }))
    position.restore(body,viewKey)
  }

  render()
  return {refresh:()=>refresh(), resume:()=>refresh(true), invalidate:()=>stop(response(ui,'superseded','The reader closed. Refresh to check access.','IFC-062'))}
}
