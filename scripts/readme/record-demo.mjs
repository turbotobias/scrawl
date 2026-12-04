#!/usr/bin/env node
// Records the made-up checkout (demo-app.html) as two capture bundles for the README's videos, so
// nothing personal is ever filmed: `before.scrawl` with the pointer drawn into the video, as the
// original Scrawl records it, and `now.scrawl` without it plus the pointer track Studio draws from
// (`cursor.json`), as this fork records for Studio. Same 8 s, same moves and clicks, the same
// made-up narration.
//
//   node scripts/readme/record-demo.mjs <out-dir>
//
// Headless Chromium (the Playwright in ../pace, as the changelog's videos use; nothing installed
// here), 1440 × 900 at 2×, 30 fps, each frame a screenshot; homebrew's ffmpeg encodes.
import { execFileSync } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { chromium } from './playwright.mjs'

const out = resolve(process.argv[2] ?? 'readme-demo')
const here = dirname(new URL(import.meta.url).pathname)
const W = 1440
const H = 900
const FPS = 30
const SECONDS = 8
// made up: a fixed time, so the bundle's name and Home's "made" line never say when it was filmed
const MADE = 1_796_300_000_000

// The macOS-style arrow, drawn here so no system artwork is copied: 28 × 40 pt, tip at (5, 4).
const ARROW = `<svg xmlns="http://www.w3.org/2000/svg" width="28" height="40" viewBox="0 0 28 40">
  <filter id="s" x="-50%" y="-50%" width="200%" height="200%"><feDropShadow dx="0" dy="1.2" stdDeviation="1.1" flood-opacity="0.35"/></filter>
  <path filter="url(#s)" d="M5 4 L5 28.5 L10.6 23 L14.6 32.4 L18.6 30.7 L14.7 21.6 L22.3 21.6 Z" fill="#000" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/>
</svg>`
const arrow = { src: `data:image/svg+xml;base64,${Buffer.from(ARROW).toString('base64')}`, w: 28, h: 40, hx: 5, hy: 4 }

const ease = (u) => (u <= 0 ? 0 : u >= 1 ? 1 : u * u * u * (u * (u * 6 - 15) + 10))

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: W, height: H }, deviceScaleFactor: 2 })
const url = pathToFileURL(join(here, 'demo-app.html')).href
await page.goto(url)
const box = async (sel) => page.locator(sel).boundingBox()
const plus = await box('#plus')
const pay = await box('#pay')
const total = await box('#total span:last-child')
const centre = (b, dx = 0.5, dy = 0.5) => [b.x + b.width * dx, b.y + b.height * dy]

// where the pointer goes: [arrive at, x, y], eased between with a slight arc
const stops = [
  [0.0, 560, 520],
  [0.9, 560, 520],
  [2.0, ...centre(plus)],
  [3.0, ...centre(plus, 0.6, 0.7)],
  [4.1, ...centre(pay, 0.86, 0.5)],
  [5.4, ...centre(pay, 0.84, 0.56)],
  [6.4, ...centre(total, 0.5, 0.6)],
  [SECONDS, ...centre(total, 0.55, 0.62)],
]
const clicks = [
  [2.25, ...centre(plus)],
  [4.5, ...centre(pay, 0.86, 0.5)],
]
const at = (t) => {
  const i = Math.max(0, stops.findIndex(([s]) => s > t) - 1)
  const [t0, x0, y0] = stops[i]
  const [t1, x1, y1] = stops[Math.min(i + 1, stops.length - 1)]
  const u = ease(t1 > t0 ? (t - t0) / (t1 - t0) : 1)
  const arc = Math.sin(Math.PI * u) * Math.min(40, Math.hypot(x1 - x0, y1 - y0) * 0.08)
  const len = Math.hypot(x1 - x0, y1 - y0) || 1
  return [x0 + (x1 - x0) * u - ((y1 - y0) / len) * arc, y0 + (y1 - y0) * u + ((x1 - x0) / len) * arc]
}

const frames = SECONDS * FPS
const film = async (dir, withPointer) => {
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(dir, { recursive: true })
  await page.goto(url)
  let next = 0
  for (let i = 0; i < frames; i++) {
    const t = i / FPS
    const [x, y] = at(t)
    await page.mouse.move(x, y)
    while (next < clicks.length && clicks[next][0] <= t) {
      await page.mouse.down()
      await page.mouse.up()
      next++
    }
    if (withPointer) await page.evaluate(([x, y, s]) => window.pointer(x, y, s), [x, y, arrow])
    await page.screenshot({ path: join(dir, `${String(i).padStart(4, '0')}.jpg`), type: 'jpeg', quality: 94 })
  }
}

const said = [
  [0.5, 'okay'], [0.8, 'so'], [1.0, 'when'], [1.2, 'I'], [1.35, 'add'], [1.6, 'a'], [1.7, 'second'], [2.1, 'loaf'],
  [2.6, 'the'], [2.75, 'total'], [3.1, "doesn't"], [3.4, 'change,'], [3.9, 'and'], [4.1, 'the'], [4.25, 'pay'],
  [4.5, 'button'], [4.85, 'runs'], [5.1, 'out'], [5.25, 'of'], [5.35, 'its'], [5.55, 'card'], [6.0, 'right'],
  [6.3, 'here'],
]
const words = said.map(([t, text], i) => ({
  t0: Math.round(t * 1000),
  t1: Math.round((said[i + 1]?.[0] ?? t + 0.4) * 1000) - 40,
  text,
}))
const text = said.map(([, w]) => w).join(' ')

const bundle = (name, pointerTrack) => {
  const dir = join(out, `${name}.scrawl`)
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(dir, { recursive: true })
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-framerate', String(FPS), '-i', join(out, `frames-${name}`, '%04d.jpg'),
    '-c:v', 'libx264', '-crf', '14', '-preset', 'slow', '-pix_fmt', 'yuv420p', join(dir, 'recording.mp4')])
  // Home's card and the contact sheet: the moment the Pay button is pressed
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-i', join(out, `frames-${name}`, `${String(Math.round(4.6 * FPS)).padStart(4, '0')}.jpg`),
    '-vf', 'scale=1440:-2', join(dir, 'contact-sheet.png')])
  const samples = []
  for (let i = 0; i < frames; i++) {
    const [x, y] = at(i / FPS)
    samples.push([Math.round((i * 1000) / FPS), +(x / W).toFixed(5), +(y / H).toFixed(5)])
  }
  const json = {
    version: 1,
    id: `scrawl-${MADE}-${name}`,
    createdAtMs: MADE,
    durationMs: SECONDS * 1000,
    target: {
      mode: 'window', app: 'Safari', bundleId: 'com.apple.Safari', windowTitle: 'Checkout — Fernhill Bakery',
      displayId: 1, frame: { x: 0, y: 0, width: W, height: H, scale: 2 },
    },
    transcript: {
      source: 'demo', text,
      segments: [{ t0: words[0].t0, t1: words.at(-1).t1, text }],
      words,
    },
    strokes: [], marks: [],
    events: clicks.map(([t, x, y]) => ({ kind: 'click', t: Math.round(t * 1000), x: +(x / W).toFixed(5), y: +(y / H).toFixed(5), button: 'left' })),
    keyframes: [],
    contactSheet: 'contact-sheet.png',
    video: 'recording.mp4',
    cursor: samples,
  }
  writeFileSync(join(dir, 'scrawl.json'), JSON.stringify(json, null, 1))
  if (pointerTrack) {
    mkdirSync(join(dir, 'cursors'))
    writeFileSync(join(dir, 'cursor.json'), JSON.stringify({
      hz: FPS, frame: [W, H],
      samples: samples.map(([t, x, y]) => [t, x, y, 0]),
      shapes: [{ file: 'cursors/0.png', size: [arrow.w, arrow.h], hotspot: [arrow.hx, arrow.hy] }],
    }))
  }
  return dir
}

await film(join(out, 'frames-before'), true)
await film(join(out, 'frames-now'), false)
// the arrow as Studio's pointer picture, at 10×, like a recorded cursor
const arrowPage = await browser.newPage({ viewport: { width: arrow.w, height: arrow.h }, deviceScaleFactor: 10 })
await arrowPage.setContent(`<body style="margin:0;background:transparent">${ARROW}</body>`)
const before = bundle('before', false)
const now = bundle('now', true)
await arrowPage.screenshot({ path: join(now, 'cursors', '0.png'), omitBackground: true })
await browser.close()
console.log(JSON.stringify({ before, now }))
