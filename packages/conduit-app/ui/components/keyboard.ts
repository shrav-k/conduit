import {tokens} from './tokens.ts'

// Pure helpers for a host with permission to change focus. No global key bindings.
export const regions = ['identity', 'places', 'views', 'command', 'content', 'inspector'] as const
export type Region = typeof regions[number]

export function regionAfter(current: Region, reverse: boolean, hasInspector: boolean): Region {
  const count = regions.length - (hasInspector ? 0 : 1)
  const index = regions.indexOf(current)
  return regions[(index + (reverse ? -1 : 1) + count) % count] ?? 'identity'
}

export function groupIndex(key: string, current: number, count: number): number | undefined {
  if (count < 1) return undefined
  switch (key) {
    case 'Home': return 0
    case 'End': return count - 1
    case 'ArrowRight':
    case 'ArrowDown': return (current + 1) % count
    case 'ArrowLeft':
    case 'ArrowUp': return (current + count - 1) % count
    default: return undefined
  }
}

export function receiptVisible(elapsedMs: number, hovered: boolean, focusWithin: boolean) {
  return elapsedMs < tokens.motion.receiptMinimum || hovered || focusWithin
}
