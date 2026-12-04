// Draws the README's before-and-now videos in the changelog's look (turbotobias.com's
// `scripts/changelog/compose.mjs`): paper, two panes side by side, Before on the left in a quiet pill
// and Now on the right in ink with a green dot, each pane rounded with a soft shadow, and the finger
// as its own layer: a soft disc that presses and rings where it lands. The end crossfades back to
// the first frame, so it loops (`fade: 0` for a scene that comes back to its first frame by itself).
//
// `compose({ out, labels: [label, label], size: [w, h], frames, fade, scene })`: `scene(i, t)` returns, per
// pane, `{ layers: [{ src, sx, sy, sw, sh, dx, dy, dw, dh, alpha? }], finger?: { x, y, press, alpha },
// rings?: [{ x, y, k }] }` in pane coordinates (`src` an image file; `s*` its pixels, omitted for
// all of it). Writes `<out>.mp4` (H.264), `<out>.webp` (animated, for the README to show inline)
// and `<out>-poster.webp`. Chromium draws (Playwright, see playwright.mjs); ffmpeg, img2webp and
// cwebp are homebrew's.
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { chromium } from './playwright.mjs'

const MARGIN = 28
const GAP = 24
const LABEL = 80
const FADE = 0.35

const draw = async ({ size, panes, fadeTo, colors }) => {
  const canvas = (window.__canvas ??= Object.assign(document.body.appendChild(document.createElement('canvas')), size))
  const ctx = canvas.getContext('2d')
  const images = (window.__images ??= new Map())
  const image = (url) => {
    if (!images.has(url)) {
      const img = new Image()
      img.src = url
      images.set(url, img.decode().then(() => img))
      if (images.size > 48) images.delete(images.keys().next().value)
    }
    return images.get(url)
  }
  const rounded = (x, y, w, h, r) => {
    ctx.beginPath()
    ctx.roundRect(x, y, w, h, r)
  }
  const paint = async (panes) => {
    ctx.globalAlpha = 1
    ctx.fillStyle = colors.paper
    ctx.fillRect(0, 0, size.width, size.height)
    for (const pane of panes) {
      ctx.font = '650 34px -apple-system, "Inter", system-ui, sans-serif'
      const now = pane.tone === 'now'
      const w = ctx.measureText(pane.label).width + (now ? 78 : 52)
      rounded(pane.x, pane.label_y, w, 58, 29)
      ctx.fillStyle = now ? colors.ink : '#e3ddd5'
      ctx.fill()
      if (now) {
        ctx.fillStyle = '#7cc35b'
        ctx.beginPath()
        ctx.arc(pane.x + 31, pane.label_y + 29, 9, 0, Math.PI * 2)
        ctx.fill()
      }
      ctx.fillStyle = now ? '#f6f1e9' : '#6a6159'
      ctx.textBaseline = 'middle'
      ctx.fillText(pane.label, pane.x + (now ? 52 : 26), pane.label_y + 30)
      ctx.save()
      ctx.shadowColor = 'rgb(48 37 29 / 0.16)'
      ctx.shadowBlur = 28
      ctx.shadowOffsetY = 10
      rounded(pane.x, pane.y, pane.w, pane.h, 24)
      ctx.fillStyle = '#fff'
      ctx.fill()
      ctx.restore()
      ctx.save()
      rounded(pane.x, pane.y, pane.w, pane.h, 24)
      ctx.clip()
      ctx.imageSmoothingQuality = 'high'
      for (const layer of pane.layers) {
        const img = await image(layer.src)
        ctx.globalAlpha = layer.alpha ?? 1
        ctx.drawImage(
          img,
          layer.sx ?? 0, layer.sy ?? 0, layer.sw ?? img.naturalWidth, layer.sh ?? img.naturalHeight,
          pane.x + layer.dx, pane.y + layer.dy, layer.dw, layer.dh,
        )
      }
      ctx.globalAlpha = 1
      for (const ring of pane.rings ?? []) {
        ctx.strokeStyle = `rgb(48 37 29 / ${0.45 * (1 - ring.k)})`
        ctx.lineWidth = 3
        ctx.beginPath()
        ctx.arc(pane.x + ring.x, pane.y + ring.y, 14 + ring.k * 26, 0, Math.PI * 2)
        ctx.stroke()
      }
      if (pane.finger) {
        const { x, y, press, alpha } = pane.finger
        ctx.globalAlpha = alpha
        ctx.shadowColor = 'rgb(0 0 0 / 0.22)'
        ctx.shadowBlur = 16
        ctx.shadowOffsetY = 5
        ctx.fillStyle = `rgb(40 36 32 / ${0.14 + press * 0.14})`
        ctx.beginPath()
        ctx.arc(pane.x + x, pane.y + y, 22 * (1 - press * 0.18), 0, Math.PI * 2)
        ctx.fill()
        ctx.shadowColor = 'transparent'
        ctx.strokeStyle = 'rgb(255 255 255 / 0.9)'
        ctx.lineWidth = 2.5
        ctx.stroke()
        ctx.globalAlpha = 1
      }
      ctx.restore()
      ctx.strokeStyle = 'rgb(48 37 29 / 0.08)'
      ctx.lineWidth = 1.5
      rounded(pane.x, pane.y, pane.w, pane.h, 24)
      ctx.stroke()
    }
  }
  await paint(panes)
  if (fadeTo) {
    // the end fades into the first frame, so the loop has no seam
    const end = ctx.getImageData(0, 0, size.width, size.height)
    await paint(fadeTo.panes)
    const first = ctx.getImageData(0, 0, size.width, size.height)
    const k = fadeTo.k
    for (let i = 0; i < end.data.length; i++) end.data[i] = end.data[i] * (1 - k) + first.data[i] * k
    ctx.putImageData(end, 0, 0)
  }
  return canvas.toDataURL('image/jpeg', 0.93)
}

export const compose = async ({ out, labels = ['Before', 'Now'], size: [w, h], frames, fps = 30, fade = FADE, scene, webpWidth = 1120, webpFps = 20 }) => {
  const size = { width: MARGIN * 2 + w * 2 + GAP, height: MARGIN + LABEL + h + MARGIN }
  const place = (i) => ({ x: MARGIN + i * (w + GAP), y: MARGIN + LABEL, w, h, label_y: MARGIN })
  const tmp = mkdtempSync(join(tmpdir(), 'scrawl-readme-'))
  writeFileSync(join(tmp, 'index.html'), '<!doctype html><body style="margin:0">')
  const browser = await chromium.launch({ args: ['--allow-file-access-from-files'] })
  const page = await browser.newPage()
  await page.goto(pathToFileURL(join(tmp, 'index.html')).href)
  const panesAt = (i) =>
    scene(i, i / fps).map((pane, index) => ({
      ...place(index),
      label: labels[index],
      tone: index === 1 ? 'now' : 'before',
      ...pane,
      layers: pane.layers.map((layer) => ({ ...layer, src: pathToFileURL(layer.src).href })),
    }))
  const fading = Math.round(fade * fps)
  const first = panesAt(0)
  const dir = join(tmp, 'frames')
  mkdirSync(dir)
  for (let i = 0; i < frames; i++) {
    const k = i >= frames - fading ? (i - (frames - fading) + 1) / fading : 0
    const url = await page.evaluate(draw, {
      size,
      panes: panesAt(i),
      fadeTo: k > 0 ? { panes: first, k } : null,
      colors: { paper: '#f4f1ec', ink: '#30251d' },
    })
    writeFileSync(join(dir, `${String(i).padStart(4, '0')}.jpg`), Buffer.from(url.split(',')[1], 'base64'))
  }
  await browser.close()
  const ff = (...args) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...args])
  ff('-framerate', String(fps), '-i', join(dir, '%04d.jpg'), '-c:v', 'libx264', '-crf', '20', '-preset', 'slow',
    '-pix_fmt', 'yuv420p', '-movflags', '+faststart', `${out}.mp4`)
  // the README's inline copy: smaller and fewer frames, still under a few MB
  const small = join(tmp, 'small')
  mkdirSync(small)
  ff('-i', `${out}.mp4`, '-vf', `fps=${webpFps},scale=${webpWidth}:-2:flags=lanczos`, join(small, '%04d.png'))
  const pngs = execFileSync('ls', [small]).toString().trim().split('\n').map((f) => join(small, f))
  execFileSync('img2webp', ['-loop', '0', '-lossy', '-q', '72', '-m', '6', '-d', String(Math.round(1000 / webpFps)), ...pngs, '-o', `${out}.webp`])
  execFileSync('cwebp', ['-quiet', '-q', '82', join(dir, '0000.jpg'), '-o', `${out}-poster.webp`])
  rmSync(tmp, { recursive: true, force: true })
  return { width: size.width, height: size.height, frames }
}

/** eased 0 → 1 between `a` and `b` */
export const ease = (t, a, b) => {
  const u = Math.min(1, Math.max(0, (t - a) / (b - a)))
  return u * u * (3 - 2 * u)
}

/**
 * A finger that moves through `stops` (`[t, x, y]`), presses at each of `taps` (seconds) and
 * leaves a ring there; it fades in on its first stop and out after its last.
 */
export const finger = (stops, taps, t) => {
  const i = Math.max(0, stops.findIndex(([s]) => s > t) - 1)
  const [t0, x0, y0] = stops[i]
  const [t1, x1, y1] = stops[Math.min(i + 1, stops.length - 1)]
  const u = t1 > t0 ? ease(t, t0, t1) : 1
  const press = Math.max(0, ...taps.map((tap) => 1 - Math.abs(t - tap) / 0.12))
  const alpha = Math.min(ease(t, stops[0][0], stops[0][0] + 0.25), 1 - ease(t, stops.at(-1)[0], stops.at(-1)[0] + 0.3))
  const rings = taps
    .filter((tap) => t >= tap && t < tap + 0.6)
    .map((tap) => {
      const j = Math.max(0, stops.findIndex(([s]) => s > tap) - 1)
      return { ...where(stops, tap, j), k: (t - tap) / 0.6 }
    })
  return { finger: { x: x0 + (x1 - x0) * u, y: y0 + (y1 - y0) * u, press, alpha }, rings }
}

const where = (stops, t, i) => {
  const [t0, x0, y0] = stops[i]
  const [t1, x1, y1] = stops[Math.min(i + 1, stops.length - 1)]
  const u = t1 > t0 ? ease(t, t0, t1) : 1
  return { x: x0 + (x1 - x0) * u, y: y0 + (y1 - y0) * u }
}
