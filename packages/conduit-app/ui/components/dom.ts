import type {Mark} from './tokens.ts'

type Child = Node | string | undefined
type Attributes = Record<string, string | undefined>
export type Identity = {installation: string, actingAs: string, selectionOnly?:boolean}
export type Tone = 'neutral' | 'success' | 'warning' | 'error' | 'info' | 'unknown'

export function elements(doc: Document) {
  function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string,
    attrs: Attributes = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
    const node = doc.createElement(tag)
    if (className) node.className = className
    for (const [name, value] of Object.entries(attrs)) {
      if (value !== undefined) node.setAttribute(name, value)
    }
    for (const child of children) {
      if (child !== undefined) node.appendChild(typeof child === 'string' ? doc.createTextNode(child) : child)
    }
    return node
  }

  function button(label: string, style: 'primary' | 'secondary' | 'plain' = 'secondary', attrs: Attributes = {}) {
    return el('button', 'control ' + style, {type:'button', ...attrs}, label)
  }

  function mark(kind: Mark, size: 'small' | 'medium' | 'large' = 'medium') {
    return el('span', 'mark ' + kind + ' ' + size, {'aria-hidden':'true'})
  }

  function identity(actor: Identity) {
    return el('span', 'identity', {},
      el('bdi', 'installation', {}, actor.installation), actor.selectionOnly?' · Selected Interface · ':' · Acting as ',
      el('bdi', 'actor', {}, actor.actingAs))
  }

  function status(text: string, tone: Tone) {
    return el('span', 'status ' + tone, {},
      el('span', 'indicator', {'aria-hidden':'true'}, tone === 'unknown' ? '?' : undefined), text)
  }

  // Retained buttons from a replaced render must never reopen their old view.
  function onClick(item:HTMLButtonElement, activate:()=>void) {
    item.addEventListener('click',()=>{if(doc.contains(item))activate()})
  }

  return {el, button, mark, identity, status, onClick}
}
export type Elements = ReturnType<typeof elements>
