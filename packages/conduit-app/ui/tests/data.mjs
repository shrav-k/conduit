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
