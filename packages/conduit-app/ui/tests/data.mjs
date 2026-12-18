import forms from './forms.json' with {type:'json'}

export const actor={installation:'Installation 01',admission:'reader',interface:'root'}
export const fleet={kind:'Fleet',name:'studio',id:'9007199254740993',revision:'r2',selection:'listed',
  template:false,state:'ready',running:null,isolation:null,machine:null,owner:null}
export const delay={id:'inspection-only',kind:'notice',subjects:[fleet.id],expiry:'2031-03-02T01:00:00Z',state:'pending'}
export const action={id:'pending',handle:'action-ref'}
export function observation(view,data,overrides={}) {
  return {actor,invocation:'read-id',needsChecking:0,check:null,
    outcome:{state:'succeeded',result:{view,data}},...overrides}
}
export function dashboard(items=[action]){
  return {page:'dashboard',generation:'generation',forms,missing:[],report:observation('inbox',items)}
}
export function reply(view,data,overrides={}){
  return {page:'read',generation:'generation',reference:'bound',report:observation(view,data,overrides)}
}
export const objects=reply('objects',{objects:[fleet],delays:[delay]})
export const detail=reply('detail',{id:action.id,kind:'request',state:'awaiting-enrollment',expiry:delay.expiry})
export const inspected=reply('inspection',{id:fleet.id,revision:fleet.revision,state:'ready',delays:[delay]})
export const row={source:'urn:test:one',id:'end',time:'2031-03-02T00:00:00Z',interface:'root',
  invocation:'read-id',attempt:'1',outcome:'unknown',requester:'reader',approver:null,reason:null,rule:'OPS-009'}
export function recordsPage(records=[row],next=null,gaps=[]) {
  return {page:'records',generation:'records-generation',invocation:'read-id',
    report:observation('records',{records,next,gaps,complete:!next&&!gaps.length})}
}

export function live(){
  const agent={...fleet,kind:'Agent',name:'work',owner:fleet.id,id:'worker',selection:'a',running:'True'}
  const machine={...fleet,kind:'Machine',id:'machine',name:'work',selection:'m',available:false,reachable:'unknown'}
  const outside={id:'outside',handle:'outside-ref'}
  const page=dashboard([action,action,outside])
  const list=reply('objects',{objects:[fleet,agent,machine],delays:objects.report.outcome.result.data.delays,
    pending:[{id:action.id,kind:'request',subjects:[agent.id],state:'pending'}]})
  const inspect=reply('inspection',{...inspected.report.outcome.result.data,unresolved:['unknown'],facts:[],relations:[]})
  const report=reply('records',{records:[
    {...row,invocation:'turn',subjects:[fleet.id],id:'1',outcome:'failed'},
    {...row,invocation:'turn',id:'2',outcome:'failed'},
    {...row,invocation:'unknown',id:'3'},
    {...row,invocation:'child',serving:'turn',id:'4',outcome:'succeeded'}],gaps:[],complete:true,next:null})
  const clients=reply('clients',[{name:'app',id:'reader',device:'device-p256',state:'active',last_use:null}])
  page.snapshot={reports:[list,inspect,clients,report,{...detail,report:{...detail.report,outcome:{state:'succeeded',
    result:{view:'detail',data:{...detail.report.outcome.result.data,id:'outside'}}}}}].map(r=>r.report),
    reference:'filtered',inspected:true,instances:[
      {id:'earlier',object:agent.id,state:'ended',cause:'lease-ended'},
      {id:'later',object:agent.id,state:'running'},{id:'loss',object:agent.id,state:'lost'}]}
  return page
}
