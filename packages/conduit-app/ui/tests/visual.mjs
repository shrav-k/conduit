// One browser, in-memory document requests only. The test host lives outside dist.
import {chromium} from 'playwright'
import assert from 'node:assert/strict'
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs'
import {live,objects,detail,inspected,recordsPage,reply} from './data.mjs'

const now=new Date('2031-03-02T00:05:00Z')
const origin='https://reader.invalid/'
const fonts=[
  ['Inter','@fontsource-variable/inter/files/inter-latin-wght-normal','100 900'],
  ['JetBrains Mono','@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-wght-normal','100 800'],
  ['Noto Math','@fontsource/noto-sans-math/files/noto-sans-math-latin-400-normal','400'],
  ['Symbols Two','@fontsource/noto-sans-symbols-2/files/noto-sans-symbols-2-symbols-400-normal','400']
].map(([name,file,weight])=>({name,weight,bytes:readFileSync('node_modules/'+file+'.woff2').toString('base64')}))
const launch=()=>chromium.launch({args:['--single-process','--in-process-gpu','--disable-gpu','--force-color-profile=srgb']})
const directory='test-results'
mkdirSync(directory,{recursive:true})
const first=new Map()
const policy=JSON.parse(readFileSync('../tauri.conf.json')).app.security.csp

async function run(browser,width,compare) {
  const context=await browser.newContext({viewport:{width,height:839},deviceScaleFactor:2,locale:'en-US',
    timezoneId:'UTC',colorScheme:'dark',reducedMotion:'reduce',serviceWorkers:'block'})
  const surprises=[]
  await context.route('**/*',route=>{
    const request=route.request()
    const file=request.url().slice(origin.length)
    if(request.url().startsWith(origin) && request.method()==='GET' &&
      ['index.html','records.html','main.js','records.js','reader.css'].includes(file)) {
      const type=file.endsWith('html')?'text/html; charset=utf-8':file.endsWith('js')?'text/javascript':'text/css'
      return route.fulfill({body:readFileSync('dist/'+file),contentType:type,headers:{'Content-Security-Policy':policy}})
    }
    surprises.push(request.resourceType())
    return route.abort('blockedbyclient')
  })
  await context.routeWebSocket(/.*/,socket=>{surprises.push('socket');return socket.close()})
  context.on('weberror',e=>surprises.push(e.error().message))
  context.on('console',msg=>{if(msg.type()==='error') surprises.push(msg.text())})
  const page=await context.newPage()
  context.on('page',()=>surprises.push('popup'))
  page.setDefaultTimeout(3500)
  await page.clock.install({time:new Date(now.getTime()-60000)})
  await page.clock.pauseAt(now)
  const snapshot=live()
  const agent=reply('inspection',{...inspected.report.outcome.result.data,id:'worker',
    facts:[],unresolved:[],relations:[]})
  snapshot.snapshot.reports.push(agent.report)
  await page.addInitScript(data=>{
    document.addEventListener('securitypolicyviolation',()=>console.error('Policy violation'))
    window.calls=[]
    window.__TAURI_INTERNALS__={invoke:async(name,body)=>{
      window.calls.push([name,body])
      if(name==='refresh') return data.dashboard
      if(name==='submit_read') return body.entries[0]?.value?.selection==='a'?data.agent:data[body.form]
      if(name==='select_entry') return data.detail
      if(name==='records_page') return data.records
      if(name==='open_records') return null
      throw Error('Unexpected command')
    }}
  },{dashboard:snapshot,agent,list:objects,inspect:inspected,detail,records:recordsPage(),
    issue:reply('issues',[{identifier:'REPORT-7',closed:false,updatedAt:now.toISOString()}])})
  async function visit(file){
    await page.goto(origin+file)
    await page.evaluate(async fonts=>{
      for(const {name,weight,bytes} of fonts) {
        const face=new FontFace(name,Uint8Array.fromBase64(bytes),{weight})
        document.fonts.add(await face.load())
      }
      const style=document.documentElement.style
      style.setProperty('--font-sans','Inter, "Symbols Two", Noto Math')
      style.setProperty('--font-mono','"JetBrains Mono", "Symbols Two", Noto Math')
      await document.fonts.ready
    },fonts)
    assert.deepEqual(await page.evaluate(()=>[Date.now(),navigator.language,Intl.DateTimeFormat().resolvedOptions().timeZone,
      devicePixelRatio,matchMedia('(prefers-reduced-motion: reduce)').matches]),[now.getTime()+(file==='records.html'?80021:0),'en-US','UTC',2,true])
  }
  async function capture(id){
    const name=width+'-'+id
    const aria=await page.locator('body').ariaSnapshot()
    assert(await page.evaluate(()=>['dragover','drop'].every(name=>
      !document.body.dispatchEvent(new Event(name,{bubbles:true,cancelable:true})))),'HTML drops must be blocked')
    assert(await page.evaluate(()=>{
      const ids=Array.from(document.querySelectorAll('[id]'),e=>e.id)
      return new Set(ids).size===ids.length &&
        Array.from(document.querySelectorAll('input,select'),e=>e.labels?.length===1).every(Boolean)
    }),'Every control needs a unique label target')
    assert.match(aria,/Installation 01 · Acting as root/)
    assert.doesNotMatch(aria,/PRIVATE|requestToken|promptRef|answerState/)
    const overflow=await page.evaluate(()=>Array.from(document.querySelectorAll('body,.frame,.rail,.content,.queue,.receipt,.field,.record,.inspector,.strip'))
      .filter(e=>e.scrollWidth>e.clientWidth+1).map(e=>e.className))
    assert.deepEqual(overflow,[],name+' horizontal overflow')
    const pixels=await page.screenshot({animations:'disabled'})
    if(compare) {
      assert.equal(aria,first.get(name).aria)
      assert(pixels.equals(first.get(name).pixels),name+' changed within one environment')
    }else{
      first.set(name,{pixels,aria})
      writeFileSync(directory+'/'+name+'.png',pixels)
      writeFileSync(directory+'/'+name+'.aria.yml',aria+'\n')
    }
  }
  async function tabTo(selector) {
    for(let i=0;i<40;i++) {
      if(await page.locator(selector+':focus').count()) return
      await page.keyboard.press('Tab')
    }
    assert.fail('Unreachable by keyboard · '+selector)
  }
  const press=key=>page.keyboard.press(key)
  await visit('index.html')
  await page.locator('.waiting').waitFor()
  await capture('01-dashboard')
  await tabTo('.rail-group .place')
  await press('Enter')
  await page.locator('.strip').waitFor()
  await capture('04-fleet')
  assert.deepEqual(await page.evaluate(()=>window.calls.at(-1)),['submit_read',
    {generation:'generation',form:'inspect',entries:[{field:2,value:{selection:'listed'}}]}])
  await tabTo('main button[data-stable="9007199254740993"]')
  await press('Enter')
  await page.locator('.inspector h2:focus').waitFor()
  await capture('04-fleet-detail')
  await press('Escape')
  await page.locator('main button[data-stable="9007199254740993"]:focus').waitFor()
  await tabTo('.pick')
  await press('Enter')
  await page.locator('.inspector h2:focus').waitFor()
  await page.getByRole('button',{name:'Close inspector'}).click({trial:true})
  await capture('04-inspector')
  await press('Escape')
  await page.locator('.pick:focus').waitFor()
  await tabTo('.steps summary')
  await press('Enter')
  await press('Tab')
  const currentStep=()=>page.evaluate(()=>[document.querySelector('.steps')?.open,
    document.activeElement.getAttribute('data-stable'),document.activeElement.matches('.record')])
  const step=[true,JSON.stringify(['urn:test:one','1']),true]
  assert.deepEqual(await currentStep(),step)
  const refreshes=()=>page.evaluate(()=>window.calls.filter(([name])=>name==='refresh').length)
  const before=await refreshes()
  await page.clock.runFor(60001)
  assert.equal(await refreshes(),before+1)
  assert.deepEqual(await currentStep(),step)
  await tabTo('.rail-group .child')
  await press('Enter')
  await tabTo('main button[data-stable="worker"]')
  await press('Enter')
  await page.locator('.inspector h2:focus').waitFor()
  await capture('04-agent-detail')
  await press('Escape')
  await page.locator('main button[data-stable="worker"]:focus').waitFor()
  await tabTo('.segment:nth-child(2)')
  await press('Enter')
  const kind=page.getByRole('combobox',{name:'kind',exact:true})
  const presence=page.getByRole('combobox',{name:'kind presence'})
  assert.equal(await presence.inputValue(),'omit')
  await presence.selectOption('value')
  await kind.selectOption({label:'Fleet'})
  await page.getByRole('region',{name:'List objects'}).getByRole('button').click()
  assert.deepEqual(await page.evaluate(()=>window.calls.at(-1)),['submit_read',
    {generation:'generation',form:'list',entries:[{field:1,value:{text:'Fleet'}}]}])
  await page.getByRole('region',{name:'List objects'}).getByRole('button').click()
  assert.deepEqual(await page.evaluate(()=>window.calls.at(-1)),['submit_read',
    {generation:'generation',form:'list',entries:[]}])
  await page.clock.runFor(10010)
  const issue=page.getByRole('region',{name:'Read issue',exact:true})
  const input=issue.getByRole('textbox')
  await input.fill('-invalid')
  await issue.getByRole('button').click()
  assert(await input.evaluate(el=>el===document.activeElement && el.getAttribute('aria-invalid')==='true'))
  assert.equal(await page.evaluate(()=>window.calls.some(([,b])=>b?.form==='issue')),false)
  await input.fill('REPORT-7')
  await press('Tab')
  await press('Enter')
  await page.locator('.projection').waitFor()
  const calls=await page.evaluate(()=>window.calls)
  assert.deepEqual(calls.at(-1),['submit_read',{generation:'generation',form:'issue',entries:[{field:1,value:{text:'REPORT-7'}}]}])
  await capture('11-receipt')
  const link=page.locator('.receipt button')
  await link.hover()
  await page.clock.runFor(10010)
  await link.focus()
  await page.mouse.move(1,1)
  assert(await link.isVisible())
  await press('Enter')
  assert.deepEqual(await page.evaluate(()=>window.calls.at(-1)),['open_records',{generation:'generation',reference:'bound'}])
  await press('Tab')
  assert.equal(await page.locator('.receipt').count(),0)
  await visit('records.html')
  await tabTo('.record')
  await press('Enter')
  await page.locator('.details h2:focus').waitFor()
  await capture('records')
  await page.locator('.record-body code').evaluate(el=>{el.textContent='r'.repeat(400)})
  await capture('wrap')
  await press('Escape')
  await page.locator('.record:focus').waitFor()
  assert.deepEqual(surprises,[])
  // Exercise the detector independently of CSP. The route is aborted before network access.
  await page.goto('about:blank')
  await page.evaluate(()=>fetch('https://blocked.invalid/control').catch(()=>{}))
  assert(surprises.includes('fetch'),'outbound control was not detected')
  await context.close()
}
for(const width of [1440,1024]) for(const compare of [false,true]) {
  const browser=await launch()
  try {
    assert.equal(browser.version(),'160.0.8195.19')
    await run(browser,width,compare)
  } finally {await browser.close()}
}
console.log('PASS · '+first.size+' PNG/ARIA pairs reproduced · keyboard, wrapping, receipts, zero unexpected requests and blocked outbound control')
