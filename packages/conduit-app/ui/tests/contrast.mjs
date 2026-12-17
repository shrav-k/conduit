import assert from 'node:assert/strict'
import {tokens} from '../components/tokens.ts'

function luminance(hex) {
  assert.match(hex, /^#[0-9a-f]{6}$/i)
  return [0.2126, 0.7152, 0.0722].reduce((sum, coefficient, index) => {
    const channel = parseInt(hex.slice(1 + index * 2, 3 + index * 2), 16) / 255
    return sum + coefficient * (channel <= 0.04045
      ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4)
  }, 0)
}

function ratio(a, b) {
  const x = luminance(tokens.color[a]), y = luminance(tokens.color[b])
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}
assert.equal(ratio('primary', 'canvas'), 21)
assert.equal(ratio('text', 'text'), 1)

// Include both stripe stops, every hover/selected fill and every charcoal elevation.
// The offset leaves an outer band of dark backing even around a white button.
const backgrounds = ['canvas', 'rail', 'surface', 'raised', 'selected', 'pressed', 'stripe']
const checks = [
  ['text', 4.5, ['text', 'secondary', 'muted', 'success', 'warning', 'error', 'info', 'primary']],
  ['focus', 3, ['focus', 'primary']],
  // Active access cell, reported condition ring and numeric meter fills.
  ['edge', 3, ['edge', 'primary', 'text', 'info', 'warning']]
]
let total = 0
for (const [label, minimum, colors] of checks) {
  const pairs = colors.flatMap(color => backgrounds.map(background => [color, background]))
  if (label === 'text') pairs.push(['onPrimary', 'primary'], ['onPrimary', 'error'])
  let worst = Infinity
  for (const [fg, bg] of pairs) {
    const score = ratio(fg, bg)
    assert(score >= minimum, `${fg} on ${bg} is ${score.toFixed(3)}:1, below ${minimum}:1`)
    worst = Math.min(worst, score)
    total++
  }
  console.log(`${label} • lowest ${worst.toFixed(3)}:1 • required ${minimum}:1`)
}
console.log(`PASS • ${total} token contrast pairs • text ≥ 4.5:1 • focus and edges ≥ 3:1`)
