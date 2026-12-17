import {build} from 'esbuild'
import {mkdirSync,readFileSync,readdirSync,writeFileSync} from 'node:fs'
import {styles} from './components/tokens.ts'

mkdirSync('dist',{recursive:true})
const assets=['index.html','records.html','reader.css','main.js','records.js']
const css=['components/base.css','components/frame.css','components/activity.css','screens/reader.css']
writeFileSync('dist/reader.css',styles(css.map(f=>readFileSync(f,'utf8')).join('\n')))
for(const name of ['main','records']) {
  const result=await build({entryPoints:[name+'.ts'],bundle:true,format:'esm',target:'safari17',
    minify:true,metafile:true,outfile:'dist/'+name+'.js'})
  if(Object.keys(result.metafile.inputs).some(file=>! /^(components\/|screens\/|forms\.ts$|main\.ts$|records\.ts$|node_modules\/@tauri-apps\/api\/)/.test(file))) {
    throw Error('Bundle rejected because an input falls outside the reader modules.')
  }
  const html='<!doctype html><html lang="en"><head><meta charset="utf-8">'+
    '<meta name="viewport" content="width=device-width, initial-scale=1">'+
    '<title>Conduit</title><link rel="stylesheet" href="reader.css">'+
    '<script type="module" src="'+name+'.js"></script></head><body></body></html>\n'
  writeFileSync('dist/'+(name==='main'?'index':name)+'.html',html)
}
if(readdirSync('dist').sort().join()!==assets.sort().join()) throw Error('Bundle rejected because it contains unexpected assets.')
console.log('Bundled '+assets.join(', '))
