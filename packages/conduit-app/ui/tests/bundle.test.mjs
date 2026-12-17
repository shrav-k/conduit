import {test} from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync,readdirSync} from 'node:fs'

test('locked package sources and integrity',()=>{
  const lock=JSON.parse(readFileSync('package-lock.json'))
  for(const [path,pkg] of Object.entries(lock.packages)) {
    if(path==='') {
      for(const v of Object.values({...pkg.dependencies,...pkg.devDependencies})) assert.match(v,/^\d+\.\d+\.\d+$/)
    } else {
      assert.match(pkg.resolved,/^https:\/\/registry\.npmjs\.org\//)
      assert.match(pkg.integrity,/^sha512-/)
    }
  }
})

test('only the bundled entry points, style sheet and per-window calls ship',()=>{
  assert.deepEqual(readdirSync('dist').sort(),['index.html','main.js','reader.css','records.html','records.js'])
  for(const file of readdirSync('dist')) {
    const source=readFileSync('dist/'+file,'utf8')
    assert.doesNotMatch(source,/innerHTML|outerHTML|insertAdjacentHTML|document\.write|eval\(|new Function|https?:|fetch\(|XMLHttpRequest|WebSocket|localStorage|sessionStorage|data-go=|2099-|PRIVATE|walkthrough|demo-|REPORT-7|test-results|playwright|__TAURI__\b|__TAURI_INTERNALS__\s*=/)
    if(file==='records.js') assert.doesNotMatch(source,/submit_read|select_entry|open_records|"refresh"/)
    if(file==='main.js') assert.doesNotMatch(source,/records_page/)
  }
})
