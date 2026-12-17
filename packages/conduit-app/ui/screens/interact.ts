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
      showingForms=false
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
    }
  }

  function accept(next:Page) {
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
    return run(async round=>{
      const prior=passive ? selected : undefined
      const formsOpen=passive && showingForms
      close()
      const next=await port.refresh()
      if(round!==epoch) return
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
      checked=new Date().toISOString()
      since??=checked
      rows=[]
      delays=[]
      selected=undefined
      showingForms=formsOpen
      const list=next.forms.find(f=>f.read==='list')
      if(list) {
        const reply=await port.submit({generation:next.generation,form:list.handle,entries:[]})
        if(round!==epoch) return
        const view=accept(reply)
        if(!view) return
        if(view.view!=='objects') throw new Error()
        rows=view.data.objects
        delays=view.data.delays
        reference=reply.reference ?? undefined
      }
      if(!rows.some(r=>r.kind==='Fleet' && r.selection && r.id===lastFleet)) lastFleet=undefined
      if(prior) {
        const current=rows.find((row):row is Place=>!!row.selection && row.kind==='Fleet' && !row.template &&
          row.id===prior.id && row.revision===prior.revision)
        if(current) {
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
            reference=reply.reference ?? undefined
            result=projection(view)
          }
        }
      }
      const active=doc.activeElement
      const region=active?.closest('[data-region]')?.getAttribute('data-region')
      render(formsOpen)
      if(!passive) focus('h1')
      else if(active?.closest('.read-form') && root.contains(active)) (active as HTMLElement).focus()
      else if(region==='identity'||!region) focus('.binding')
      else if(region==='content') focus('h1')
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
    if (!page) return
    const generation=page.generation
    void run(async round=>{
      close()
      const reply=await port.select({generation,entry:{action:action.handle}})
      if(round!==epoch) return
      const view=accept(reply)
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
      dismiss.addEventListener('click',close)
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
      rows=view.data.objects
      delays=view.data.delays
      selected=undefined
    }
    if(place) {
      if(view.view!=='inspection'||view.data.id!==place.id||view.data.revision!==place.revision) {
        return stop(response(ui,'stale','The Fleet changed. Refresh to verify the current revision.','LIF-031'))
      }
      selected=place
      lastFleet=place.id
      showingForms=false
    }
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
    if(!page?.forms.includes(form)) return
    const input={generation:page.generation,form:form.handle,entries}
    void run(async round=>{
      const reply=await port.submit(input)
      if(round===epoch) complete(reply,titles[form.read])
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
    const input=inspectionInput(place)
    if(!input) return failed({kind:'withheld-locally',rule:'IFC-033',detail:'No inspection form is available.'})
    void run(async round=>{
      const reply=await port.submit(input)
      if(round===epoch) complete(reply,'Inspect Fleet',place)
    })
  }

  function lookup(check:string) {
    if(!page) return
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

  function render(keepEdits=false) {
    const previous=keepEdits ? new Map(editors) : undefined
    editors.clear()
    const actorLabel=currentActor()
    const fleets=rows.filter((row):row is Place=>row.kind==='Fleet' && !!row.selection && !row.template)
    const last=fleets.find(f=>f.id===lastFleet)
    const body=el('main',!page?'limited':showingForms?'forms':selected?'fleet':'inbox')
    const heading=(text:string)=>el('h1','heading',{tabindex:'-1'},text)
    const queued=(shape:'card'|'row')=>waiting.map(a=>parts.queue(a,actorLabel,shape,source=>inspect(a,source)))
    function dashboard() {
      if (selected || showingForms) {void refresh(); return}
      focus('h1')
    }
    function forms() {
      if (busy) return
      showingForms=true
      selected=undefined
      result=undefined
      render()
      focus('h1')
    }
    if(!page) {
      body.appendChild(heading('Dashboard'))
      if(checked) body.appendChild(el('p','muted',{},'Last successful inbox check · '+checked))
      body.appendChild(notice ?? response(ui,'loading','Checking the active Interface.'))
    } else {
      if(showingForms) {
        body.appendChild(heading('Read forms'))
      } else if(selected) {
        const all=button('All waiting items')
        all.addEventListener('click',dashboard)
        body.appendChild(el('div','pinned',{},el('div','page-title inline',{},mark('cobalt'),heading(selected.name)),
          el('p','muted',{},'Fleet · Inbox checked '+checked),
          el('section','strip surface',{'aria-label':'Interface waiting items'},
            el('div','between',{},el('h2','label warning',{},'Interface waiting · '+waiting.length),all),...queued('row'))))
      } else {
        body.appendChild(parts.counts(waiting.length,needsChecking+missing.size,'This window · Since '+since))
        const back=button('Back to last Fleet')
        if(last) back.addEventListener('click',()=>select(last))
        body.appendChild(el('div','between scope',{},last?back:undefined,el('span','label',{},'Inbox checked '+checked)))
      }
      if(notice) body.appendChild(notice)
      for(const receipt of receipts) if(!receipt.expired()) body.appendChild(receipt.node)
      if(result) body.appendChild(result)
      for(const id of missing) body.appendChild(response(ui,'uncertain',
        'Action '+id+' left the inbox without a proved result. Check its record in the CLI.','PND-002'))
      for(const check of checks) {
        const checkButton=button('Check original request')
        checkButton.addEventListener('click',()=>lookup(check))
        body.appendChild(checkButton)
      }
      if (showingForms) {
        for(const f of page.forms) {
          if(f.read==='inspect') {
            body.appendChild(readForm(ui,f,rows,entries=>submit(f,entries)))
            continue
          }
          const prior=previous?.get(f.read)
          const editor=prior?.schema===JSON.stringify(f.root) ? prior : ordinary(f)
          editor.bind(f)
          editors.set(f.read,editor)
          body.appendChild(editor.node)
        }
      } else if(selected) {
        const members=rows.filter(row=>row.owner===selected?.id && row.kind==='Agent')
        body.appendChild(el('section','journal',{tabindex:'0','aria-label':'Fleet snapshot'},
          el('h2','label',{},'Listed Agents · Refresh for updates'),
          ...members.map(m=>el('article','entry',{},mark('cobalt'),
            el('div','',{},el('strong','',{},m.name),el('p','',{},m.running ?? 'Running condition unavailable')))),
          members.length?undefined:el('p','muted',{},'No Agents in this list.'),
          el('p','muted',{},'Live journal and enforcement status unavailable. Check the CLI before acting.')))
      } else {
        body.appendChild(waiting.length ? el('section','group',{},el('header','inline',{},mark('ember','small'),
          el('h2','subhead',{},'Interface inbox'),el('span','label',{},'Fleet links unavailable')),
          el('div','cards',{},...queued('card'))) : response(ui,'clear','No eligible actions at the last inbox check.'))
        for(const d of delays) body.appendChild(parts.delay(d))
        for(const row of rows.filter(r=>r.kind==='Fleet' && !r.template && !r.selection)) {
          body.appendChild(parts.withheld('fleet-'+rows.indexOf(row),row.name,'The Fleet identity or revision could not be verified. Refresh to check again.','LIF-031'))
        }
      }
      for(const m of page.missing) body.appendChild(parts.withheld('missing-'+m.read,titles[m.read],
        m.reason.detail+' Refresh after checking the grant.',m.reason.rule))
      if(!reference) body.appendChild(parts.withheld('records','Records',
        'No current record selection is available. Refresh the list or complete a read.','REC-008'))
    }
    root.textContent=''
    root.appendChild(frame(ui,actorLabel,body,{
      client:actor?.admission ?? 'No active client',waiting:page?waiting.length:undefined,
      fleets:page?fleets:[],selected,forms:showingForms,dashboard:page?dashboard:undefined,reads:forms,
      select,refresh:()=>refresh(true),records:page&&reference?openRecords:undefined
    }))
  }

  render()
  return {refresh:()=>refresh(), resume:()=>refresh(true), invalidate:()=>stop(response(ui,'superseded','The reader closed. Refresh to check access.','IFC-062'))}
}
