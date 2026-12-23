import type {Entry, Field, Form, Input, ObjectRow, Read} from './display.ts'
import type {Elements} from './components/dom.ts'

export const titles: Record<Read,string> = {
  list:'List objects', inspect:'Inspect object', 'store-size':'Store size',
  issues:'List issues', issue:'Read issue'
}

// Match Rust's decimal round trip, including exponent notation and trailing zeros.
function decimal(text:string) {
  const [mantissa,exponent='0']=text.split(/[eE]/)
  const [whole,fraction='']=mantissa!.split('.')
  const digits=whole!.replace(/^-/,'')+fraction
  const nonzero=digits.replace(/0+$/,'')
  if(!nonzero) return '0'
  const power=Number(exponent)+digits.length-nonzero.length-fraction.length
  return (text.startsWith('-')?'-':'')+nonzero.replace(/^0+/,'')+'e'+power
}

function problem(field: Field, value: Input): string | undefined {
  for (const limit of field.limits) {
    if (value === 'null') continue
    if ('text' in value) {
      const text = value.text
      const size = Array.from(text).length
      if (limit.enum && !limit.enum.includes(text)) return 'Choose a listed value.'
      if (limit.minLength != null && size < limit.minLength) return 'Enter at least ' + limit.minLength + ' characters.'
      if (limit.maxLength != null && size > limit.maxLength) return 'Enter at most ' + limit.maxLength + ' characters.'
      if (limit.pattern && !new RegExp(limit.pattern,'u').test(text)) return 'Use the required pattern ' + limit.pattern
      if (limit.excludedPattern && new RegExp(limit.excludedPattern,'u').test(text)) return 'Remove text matching ' + limit.excludedPattern
    }
    if ('number' in value) {
      const n = Number(value.number)
      if (limit.minimum != null && n < limit.minimum) return 'Enter at least ' + limit.minimum
      if (limit.maximum != null && n > limit.maximum) return 'Enter at most ' + limit.maximum
      if (limit.exclusiveMinimum != null && n <= limit.exclusiveMinimum) return 'Enter more than ' + limit.exclusiveMinimum
      if (limit.exclusiveMaximum != null && n >= limit.exclusiveMaximum) return 'Enter less than ' + limit.exclusiveMaximum
    }
    if ('array' in value) {
      const n = value.array.length
      if (limit.minItems != null && n < limit.minItems) return 'Add items to reach ' + limit.minItems
      if (limit.maxItems != null && n > limit.maxItems) return 'Remove items to stay within ' + limit.maxItems
      if (limit.uniqueItems && new Set(value.array.map(v=>JSON.stringify(v))).size !== n) return 'Remove duplicate items.'
    }
    if ('object' in value && typeof field.control === 'object' && 'object' in field.control) {
      const selected = field.control.object.filter(f=>value.object.some(e=>e.field === f.handle))
      const complete = (set:string[])=>set.every(name=>selected.some(f=>f.name === name))
      if (limit.excludedSet && complete(limit.excludedSet)) return 'Omit at least one of these fields · ' + limit.excludedSet.join(', ')
      if (limit.exclusiveSets && limit.exclusiveSets.filter(complete).length !== 1) {
        return 'Complete exactly one group · ' + limit.exclusiveSets.map(s=>s.join(' + ')).join(' or ')
      }
    }
  }
}

type Editor = {node: HTMLElement, read: () => Input | undefined}

// Controls capture the issued field number. No names, routes or descriptor metadata
// are reconstructed from the DOM. Rust validates the complete submission again.
export function readForm(ui: Elements, form: Form, rows: ObjectRow[], submit: (entries: Entry[]) => void) {
  const {el, button} = ui
  const title = titles[form.read]
  const pane = el('section','details surface read-form',{'aria-label':title}, el('h2','subhead',{},title))
  let serial = 0
  let invalid: HTMLElement | undefined
  let remaining = 0
  let bytes = 0

  function editor(field: Field, label: string): Editor {
    const id = 'field-' + form.read + '-' + ++serial
    const root = field === form.root
    const box = el('fieldset','field',{}, el('legend','',{},label + (root ? '' : field.required ? ' · Required' : ' · Optional')))
    const error = el('p','error',{id:id+'-error',role:'alert'})
    const inner = el('div','values')
    const attrs = {id, 'aria-describedby':error.id, 'aria-required':String(field.required)}
    let target: HTMLElement = box
    box.setAttribute('tabindex','-1')
    box.setAttribute('aria-describedby',error.id)
    const control = field.control
    const presence = el('select','',{id:id+'-presence'})
    function option(value:string, text:string) {return el('option','',{value},text)}
    if (!field.required) presence.appendChild(option('omit','Omit'))
    presence.appendChild(option('value','Provide value'))
    if (field.nullable) presence.appendChild(option('null','Send null'))
    if (!field.required || field.nullable) {
      box.appendChild(el('label','',{for:presence.id},label + ' presence'))
      box.appendChild(presence)
      const update = () => {inner.hidden = presence.value !== 'value'; error.textContent = ''}
      presence.addEventListener('change',update)
      update()
    }
    box.appendChild(inner)
    box.appendChild(error)

    function fail(why:string) {
      error.textContent = 'IFC-065 · ' + why
      target.setAttribute('aria-invalid','true')
      invalid ??= target
      return undefined
    }
    function scalar<T extends HTMLSelectElement|HTMLInputElement>(input:T) {
      target = input
      inner.appendChild(el('label','',{for:id},label))
      inner.appendChild(input)
      return input
    }

    let encode: () => Input | undefined
    if (typeof control === 'object' && 'object' in control) {
      const children = control.object.map(f=>({field:f.handle, edit:editor(f,f.name)}))
      for (const child of children) inner.appendChild(child.edit.node)
      if (!children.length) inner.appendChild(el('p','muted',{},'No parameters required.'))
      encode = () => ({object: children.flatMap(({field,edit})=>{
        const value = edit.read()
        return value === undefined ? [] : [{field,value}]
      })})
    } else if (typeof control === 'object' && 'array' in control) {
      const items: Editor[] = []
      const add = button('Add item')
      inner.appendChild(add)
      ui.onClick(add,()=>{
        if (items.length >= 1024 || field.limits.some(l=>l.maxItems != null && items.length >= l.maxItems)) {
          fail('The array is full. Remove an item before adding another.')
          return
        }
        const item = editor(control.array,'Item ' + (serial + 1))
        items.push(item)
        const remove = button('Remove item')
        ui.onClick(remove,()=>{
          items.splice(items.indexOf(item),1)
          inner.removeChild(item.node)
          add.focus()
        })
        item.node.appendChild(remove)
        inner.insertBefore(item.node,add)
        item.node.focus()
      })
      encode = ()=>({array:items.flatMap(item=>item.read() ?? [])})
    } else if (typeof control === 'object') {
      const choices = 'one-of' in control ? control['one-of'] : control['any-of']
      const which = scalar(el('select','',attrs,...choices.map((f,i)=>option(String(i),f.name || 'Option '+(i+1)))))
      let current: Editor
      const choose = () => {
        if (current) inner.removeChild(current.node)
        const branch = choices[Number(which.value)]!
        current = editor(branch,branch.name || 'Value')
        inner.appendChild(current.node)
      }
      which.addEventListener('change',choose)
      choose()
      encode = () => {
        const value = current.read()
        return value === undefined ? undefined : {alternative:{field:choices[Number(which.value)]!.handle,value}}
      }
    } else if (control === 'null') {
      inner.appendChild(el('span','',{},'Null'))
      encode = () => 'null'
    } else if (control === 'boolean') {
      const input = scalar(el('select','',attrs,option('','Choose'),option('true','True'),option('false','False')))
      encode = () => input.value ? {boolean:input.value==='true'} : fail('Choose True or False.')
    } else if (control === 'selection') {
      const choices = rows.filter(r=>r.selection)
      const input = scalar(el('select','',attrs,option('','Select a listed object'),
        ...choices.map((row,i)=>option(String(i),row.kind+' · '+row.name+' · '+row.id))))
      encode = () => {
        const selection = input.value !== '' && choices[Number(input.value)]?.selection
        return selection ? {selection} : fail('Choose a current object. Refresh the list if it is empty.')
      }
    } else {
      const choices = field.limits.find(l=>l.enum)?.enum
      if (choices) {
        const input = scalar(el('select','',attrs,option('','Choose'),...choices.map((s,i)=>option(String(i),s))))
        encode = ()=>input.value === '' ? fail('Choose a listed value.') : {text:choices[Number(input.value)]!}
      } else {
        const input = scalar(el('input','',{...attrs,type:'text',autocomplete:'off',spellcheck:'false'}))
        encode = () => {
          const text = input.value
          bytes += new TextEncoder().encode(text).length
          if (bytes > 65536) return fail('Shorten the input to 64 KiB in total.')
          if (control === 'text') return {text}
          const integer = /^-?(0|[1-9]\d*)$/
          const number = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/
          if (text.length>64 || !(control==='integer' ? integer : number).test(text) ||
            Math.abs(Number(text)) > Number.MAX_SAFE_INTEGER ||
            (control==='number' && decimal(text)!==decimal(String(Number(text))))) {
            return fail(control==='integer' ? 'Enter a safe whole number.' : 'Enter a number in the supported range.')
          }
          return {number:text}
        }
      }
    }
    return {node:box, read() {
      target.removeAttribute('aria-invalid')
      error.textContent = ''
      if (!field.required && presence.value === 'omit') return
      if (--remaining < 0) return fail('Remove items to stay within 1,024 values.')
      if (field.nullable && presence.value === 'null') return 'null'
      const value = encode()
      if (value === undefined) return
      const why = problem(field,value)
      return why ? fail(why) : value
    }}
  }
  const root = editor(form.root,'Parameters')
  const run = button('Run read','primary')
  ui.onClick(run,()=>{
    remaining = 1024
    bytes = 0
    invalid = undefined
    const value = root.read()
    const first = invalid as HTMLElement | undefined
    if (first) first.focus()
    else if (value && value !== 'null' && 'object' in value) submit(value.object)
  })
  pane.appendChild(root.node)
  pane.appendChild(run)
  return pane
}
