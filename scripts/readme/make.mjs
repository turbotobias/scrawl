#!/usr/bin/env node
// Makes the README's before-and-now videos in docs/fork/: the original Scrawl (kitlangton/scrawl,
// built from `upstream/main`) on the left and this fork on the right, from the same made-up capture
// (record-demo.mjs), so nothing personal is ever filmed.
//
//   git worktree add --detach "$TMPDIR/scrawl-upstream" upstream/main
//   (cd "$TMPDIR/scrawl-upstream" && cargo build --offline)        # the original's scrawl + scrawl-helper
//   cargo build --offline                                           # this fork's
//   node scripts/readme/make.mjs --upstream "$TMPDIR/scrawl-upstream/target/debug" [--work DIR]
//
// - studio: the original's `scrawl export --zoom` and this fork's `scrawl export --studio`.
// - live-words: the recording capsule, drawn offscreen by `cargo test pill_film` (Metal), without
//   and with the waveform and the words.
// - home: Settings as each opens (`scrawl-helper settings --render`), with made-up captures for
//   Home; the picture goes closer to the latest one, Copy is pressed, and it comes back to where it
//   began, so the loop has no seam.
// Each: `<name>.mp4`, `<name>.webp` (shown inline) and `<name>-poster.webp`. Open a few frames of
// each before committing them.
import { execFileSync } from 'node:child_process'
import { mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { compose, ease, finger } from './compose.mjs'

const args = process.argv.slice(2)
const flag = (name, fallback) => {
  const i = args.indexOf(`--${name}`)
  return i === -1 ? fallback : args[i + 1]
}
const here = dirname(new URL(import.meta.url).pathname)
const repo = resolve(here, '../..')
const upstream = flag('upstream')
if (!upstream) {
  console.error('usage: make.mjs --upstream <the original build’s target/debug> [--work DIR] [--only studio,live-words,home]')
  process.exit(2)
}
const work = resolve(flag('work', join(tmpdir(), 'scrawl-readme')))
const only = flag('only', 'studio,live-words,home').split(',')
const out = join(repo, 'docs/fork')
const fork = join(repo, 'target/debug')
const run = (cmd, argv, env = {}) => execFileSync(cmd, argv, { cwd: repo, maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'inherit'], env: { ...process.env, ...env } }).toString()
const frames = (dir) => readdirSync(dir).filter((f) => /\.(jpg|png)$/.test(f)).sort().map((f) => join(dir, f))
const fresh = (dir) => {
  rmSync(dir, { recursive: true, force: true })
  mkdirSync(dir, { recursive: true })
  return dir
}
/** the source rectangle of a `w × h` picture that covers a pane of `pw × ph`, from `top` down */
const cover = (w, h, pw, ph, top = 0) => {
  const k = Math.max(pw / w, ph / h)
  const sw = pw / k
  const sh = ph / k
  return { sx: (w - sw) / 2, sy: Math.min(top, h - sh), sw, sh, dx: 0, dy: 0, dw: pw, dh: ph }
}

const demo = join(work, 'demo')
run('node', [join(here, 'record-demo.mjs'), demo])
const PANE = [800, 512]

if (only.includes('studio')) {
  const before = join(work, 'studio-before.mp4')
  const now = join(work, 'studio-now.mp4')
  run(join(upstream, 'scrawl'), ['export', join(demo, 'before.scrawl'), '--zoom', '--out', before])
  run(join(fork, 'scrawl'), ['export', join(demo, 'now.scrawl'), '--studio', '--out', now])
  const decode = (file, dir) => {
    run('ffmpeg', ['-v', 'error', '-y', '-i', file, '-vf', 'fps=30', '-q:v', '2', join(fresh(dir), '%04d.jpg')])
    return frames(dir)
  }
  const a = decode(before, join(work, 'studio-before'))
  const b = decode(now, join(work, 'studio-now'))
  const size = (file) => run('ffprobe', ['-v', 'error', '-select_streams', 'v', '-show_entries', 'stream=width,height', '-of', 'csv=p=0', file]).trim().split(',').map(Number)
  const [aw, ah] = size(before)
  const [bw, bh] = size(now)
  await compose({
    out: join(out, 'studio'),
    size: PANE,
    frames: Math.min(a.length, b.length),
    scene: (i) => [
      { layers: [{ src: a[i], ...cover(aw, ah, ...PANE) }] },
      { layers: [{ src: b[i], ...cover(bw, bh, ...PANE) }] },
    ],
  })
}

if (only.includes('live-words')) {
  const film = fresh(join(work, 'pill'))
  run('cargo', ['test', '-j', '3', '--offline', 'pill_film', '--', '--ignored'], { SCRAWL_PILL_FILM: film })
  const a = frames(join(film, 'before'))
  const b = frames(join(film, 'now'))
  // behind the capsule, the top of the made-up page it's recording, at the same 2×
  const page = join(demo, 'frames-now', '0000.jpg')
  const pane = [800, 300]
  const capsule = { sx: 240, sy: 0, sw: 800, sh: 300, dx: 0, dy: 0, dw: 800, dh: 300 }
  const back = { src: page, sx: 1240, sy: 0, sw: 800, sh: 300, dx: 0, dy: 0, dw: 800, dh: 300 }
  await compose({
    out: join(out, 'live-words'),
    size: pane,
    frames: Math.min(a.length, b.length),
    webpWidth: 1000,
    scene: (i) => [
      { layers: [back, { src: a[i], ...capsule }] },
      { layers: [back, { src: b[i], ...capsule }] },
    ],
  })
}

if (only.includes('home')) {
  const dir = fresh(join(work, 'home'))
  const shot = (name, at, file) =>
    run('ffmpeg', ['-v', 'error', '-y', '-ss', String(at), '-i', file, '-frames:v', '1', '-vf', 'scale=1440:-2', join(dir, `${name}.png`)])
  shot('plus', 2.1, join(demo, 'now.scrawl', 'recording.mp4'))
  shot('zoom', 1, join(demo, 'now.scrawl', 'recording.mp4'))
  const now = Date.now()
  const minute = 60_000
  const cards = [
    ['Safari', 'the pay button runs out of its card right here', join(demo, 'now.scrawl', 'contact-sheet.png'), 8, 4, 2],
    ['Safari', "when I add a second loaf the total doesn't change", join(dir, 'plus.png'), 12, 3, 26],
    ['Safari', null, join(dir, 'zoom.png'), 21, 5, 95],
    ['Safari', 'this list jumps when I scroll back up', join(dir, 'plus.png'), 15, 4, 300],
    ['iPhone', 'the sheet covers the keyboard', null, 9, 2, 1500],
    ['Terminal', 'this error after the build', null, 30, 6, 3000],
  ]
  const recent = cards.map(([title, words, thumbnail, seconds, keyframes, ago], i) => ({
    path: `/tmp/demo-${i}.scrawl`, createdAtMs: now - ago * minute, title, words, durationMs: seconds * 1000,
    frames: keyframes, thumbnail, sentTo: null, video: true,
  }))
  const times = Array.from({ length: 36 }, (_, k) => now - ((k * 7919) % 300) * 3_600_000 * 0.8)
  const home = { recent, times, total: 64, studio: true, improve: true, copied: null, opening: null }
  const render = (name, helper, state) => {
    const to = join(dir, name)
    const argv = ['settings', '--render', to]
    if (state) {
      writeFileSync(`${to}.json`, JSON.stringify(state))
      argv.push('--home', `${to}.json`)
    }
    run(join(helper, 'scrawl-helper'), argv)
    return readdirSync(to).filter((f) => f.endsWith(state ? '-home-light.png' : '-general-light.png')).map((f) => join(to, f))[0]
  }
  const general = render('original', upstream, null)
  const plain = render('home', fork, home)
  const copied = render('copied', fork, { ...home, copied: recent[0].path })
  // Settings renders are 1240 × 984 (896 for the original's General), two pixels to the point.
  // Both panes open on all of Settings. Then the right one goes twice as close, to the latest
  // capture and half of the one beside it; Copy is pressed there and shows its tick for the 2 s the
  // app does (`COPIED_FOR`); and the picture comes back to where it began, which is the loop's seam.
  const wide = cover(1240, 984, ...PANE)
  const close = { sx: 420, sy: 441, sw: 620, sh: (620 * PANE[1]) / PANE[0] }
  const T = { closer: [1.4, 2.4], tap: 3.3, back: [5.3, 6.1], end: 6.5 }
  // a zoom at an even rate, about the one point the two rectangles share
  const camera = (t) => {
    const u = ease(t, ...T.closer) - ease(t, ...T.back)
    const sw = wide.sw * (close.sw / wide.sw) ** u
    const r = (sw - wide.sw) / (close.sw - wide.sw)
    return { ...wide, sx: wide.sx + (close.sx - wide.sx) * r, sy: wide.sy + (close.sy - wide.sy) * r, sw, sh: (sw * PANE[1]) / PANE[0] }
  }
  const ticked = (t) => t >= T.tap + 0.05 && t < T.tap + 0.05 + 2
  // the finger, placed in the close picture: in over the card, onto Copy, and off below once it has pressed
  const on = (x, y) => [((x - close.sx) * PANE[0]) / close.sw, ((y - close.sy) * PANE[1]) / close.sh]
  const copy = on(504, 786)
  const hand = (t) => finger([[2.3, ...on(640, 700)], [3.0, ...copy], [3.5, ...copy], [3.85, copy[0] + 70, copy[1] + 70]], [T.tap], t)
  await compose({
    out: join(out, 'home'),
    size: PANE,
    frames: Math.round(T.end * 30),
    fade: 0,
    scene: (i, t) => [
      { layers: [{ src: general, ...cover(1240, 896, ...PANE) }] },
      { layers: [{ src: ticked(t) ? copied : plain, ...camera(t) }], ...hand(t) },
    ],
  })
}
console.log(`made ${only.join(', ')} in ${out}`)
