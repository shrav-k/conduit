import tokens from './tokens.json' with { type: 'json' }

export {tokens}
export type Mark = keyof typeof tokens.mark

// The JSON records logical pixels, em tracking, unitless line heights and milliseconds.
// Keep toolkit syntax and the scalable web type conversion in this adapter.
export function tokenSheet(): string {
  const vars: string[] = []
  function group(prefix: string, entries: Record<string, string | number>, unit = '') {
    for (const [name, value] of Object.entries(entries)) {
      vars.push(`  --${prefix}-${name}: ${value}${unit};`)
    }
  }
  group('color', tokens.color)
  for (const [name, colors] of Object.entries(tokens.mark)) group(name, Object.fromEntries(colors.entries()))
  for (const [name, fonts] of Object.entries(tokens.type.family)) group('font', {[name]:fonts.join(', ')})
  for (const [name, px] of Object.entries(tokens.type.size)) group('type', {[name]:px / 16}, 'rem')
  group('weight', tokens.type.weight)
  group('line', tokens.type.line)
  group('tracking', tokens.type.tracking, 'em')
  group('space', tokens.space, 'px')
  group('radius', tokens.radius, 'px')
  group('size', tokens.size, 'px')
  group('motion', tokens.motion, 'ms')
  return ':root {\n' + vars.join('\n') + '\n}\n'
}

export function styles(css: string): string {
  // Custom properties cannot be used in media query conditions.
  const sheet = tokenSheet() + css.replaceAll('OVERLAY_WIDTH', tokens.size.overlayAt + 'px')
  const definitions = new Set([...sheet.matchAll(/(--[\w-]+)\s*:/g)].map(m => m[1]))
  for (const [, name] of sheet.matchAll(/var\((--[\w-]+)/g)) {
    if (!definitions.has(name)) throw new Error('Undefined token ' + name)
  }
  return sheet
}
