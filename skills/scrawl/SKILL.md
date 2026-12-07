---
name: scrawl
description: Read and dig into Scrawl screen captures, where someone recorded their screen while talking, clicking and drawing red marks on it. Use whenever a message contains a Scrawl capture (a line like `[scrawl 0:12 · App “Window” · /path/to/….scrawl]`, a `.scrawl` bundle path, or a contact-sheet.png from one), when the user says "look at my scrawl" or refers to something they just recorded or drew, or when you need the `scrawl` CLI to zoom into a moment, pull frames, send a capture to a session, export one as video, or record the screen yourself for a video without disturbing what the person is recording.
---

# Scrawl captures

Scrawl records someone's screen, voice, clicks and red ink, then packs the result into a `.scrawl` folder (a bundle). They send it to show you a problem instead of describing it, so the capture is the bug report. Read it closely before you answer, and don't ask them to explain again what the capture already shows. If something is unclear, look closer with `scrawl zoom` first.

## What a paste looks like

```text
[scrawl 0:33 · OpenCode “Settings” · /Users/me/Library/Application Support/scrawl/captures/scrawl-1792432139176.scrawl]
Open contact-sheet.png and frames/ in that folder before changing anything: the marks and words only make sense on the images, which can show more than the text does.
Cropped to: the activity in OpenCode (full frames in frames-full/)
- #1 (0:04) [clicked “New tab”] “Command T makes a new session, but here it should make a tab.”
- #2 (0:07) “No, it doesn't.”
- #3 (0:10) ⚑ “It says command shift B makes a new tab.”
- #4 (0:18) clicked (x 0.51, y 0.93)
```

- The first line has the length, the app and window recorded, and the bundle path.
- The next line asks you to open the images first. Do: the text is only what was said and done, and a problem can show in a frame without being marked or mentioned.
- Each `#N (M:SS)` line is a keyframe: what they did at that moment in brackets, then what they said while it was on screen. A line with no quote has the action alone.
- `⚑` means they flagged the moment on purpose. `⟨Name⟩` means the app reported a new screen. Lines starting `·` are events or values the app logged.
- Optional lines near the top: `For session:` (where Scrawl sent it), `Screen:` with app context, `Note:`, and `Cropped to:`.
- Coordinates are fractions of the captured area, from the top left (x 0.51 is just right of centre).

When you answer, refer to moments the same way, as in "#3 (0:10)", so the person can find them on the contact sheet.

## Reading a bundle

1. Look at `contact-sheet.png` in the bundle first (it's often attached already). It shows every keyframe in time order, left to right and top to bottom, each with its number `N` in a small white chip in a top corner (the `#N` in `summary.md`).
2. Read the transcript lines next to it. Speech recognition mishears names and code terms, so trust the screen when the two disagree.
3. Open `frames/frame-NN.png` for any keyframe you need at full size (`frame-03.png` is #3). When the summary says `Cropped to:`, the uncropped screens are in `frames-full/`.

What the drawings mean:

- Red strokes, circles, underlines and arrows are the person's marks, and they point at the problem. Marks drawn on the same screen all show on one keyframe. When there are several, the text numbers them in drawing order (`✎① 0:06 …`, `✎② 0:09 …`); the image shows only the ink, so use `scrawl zoom --mark` to see which ink is which.
- A ripple around the cursor shows a click or tap, and a finger trail shows a swipe.
- A glowing red trail that tapers off is the laser pointer, used to point without leaving a mark.

Other files: `scrawl.json` is the full manifest (keyframes, `marks` with shape and box, `events`, `transcript.words` with times, app `context`, and `autocrop`). `recording.mp4` or `recording.mov` and `audio.wav` are the source media. A `.media-pending` file means the video is still being copied from another Mac.

## The scrawl CLI

`scrawl` is the Scrawl app's own binary. If `command -v scrawl` finds nothing, use `/Applications/Scrawl.app/Contents/MacOS/scrawl` (or the same path under `~/Applications`), and tell the person they can put it on PATH with Install in Scrawl's Settings › Agents. It runs only on the Mac with Scrawl installed. Anywhere else, read `contact-sheet.png`, `frames/` and `scrawl.json` directly. Every command takes a bundle path, and most default to `latest`, the newest capture. Quote the path, because it usually contains `Application Support`.

### Look closer at a moment

Use `zoom` when the problem is motion (an animation, a jump, a flicker) or happens between keyframes, or when you can't tell what a mark points at:

```sh
scrawl zoom <bundle> --at 0:21                 # a time, M:SS or seconds
scrawl zoom <bundle> --at "the width changes"  # or a phrase they said
scrawl zoom <bundle> --at 0:21 --span 1 --frames 16 --full
scrawl zoom <bundle> --mark 2                  # the mark shown as ✎② in the text
scrawl zoom <bundle> --mark 1 --frame 4        # ✎① of keyframe #4, when several have a ✎①
```

It prints the path of a PNG sheet of frames around that moment, the time of each cell, and what was said. Open the PNG and look at it before you act on the feedback. `--span` is the seconds covered (default 2, a quarter of it before the moment), `--frames` the number of cells (default 12), and `--full` shows the whole screen instead of the crop. The cells are numbered from #1 within the sheet, so those numbers aren't keyframe numbers.

`--mark` takes a mark's number from the text or its id (`m2`) and centres the sheet on the time it was drawn, with only that mark's ink, drawn whole from the moment it starts. `scrawl inspect <bundle> --marks` lists every mark (`#2 ✎② 0:09 marked (2 strokes) · m2`: keyframe, number, time, shape, what it was drawn on, id), and `--marks --json` gives the same as JSON.

### Other commands

```sh
scrawl inspect <bundle>               # summary.md, the text above
scrawl inspect <bundle> --json        # scrawl.json
scrawl inspect <bundle> --marks       # the marks, numbered as in the text [--json]
scrawl frames <bundle> --from 0:04 --to 0:06 [--fps 4]   # plain PNGs of a range; prints their paths
scrawl send <bundle> --session ses_…  # queue the capture into an OpenCode session
scrawl send <bundle> --clipboard      # copy the summary text to the clipboard
scrawl export <bundle> [--out demo.mp4] [--zoom] [--crop auto|full|x,y,w,h] [--size 1920]
scrawl studio <bundle> --preset Neon                 # Studio: the recording on a device in a 3D scene
scrawl studio <bundle> --describe "a laptop on a walnut desk, light from the left, slow orbit"
scrawl studio <bundle> --still frame.png --at 4000   # the finished Studio frame at 4 s, to look at
scrawl studio <bundle> --describe "sunrise sky, oak floor, film tone"  # Studio: a photographed sky, a scanned floor
scrawl looks                                         # the skies and surfaces, and which are fetched (--fetch ID|all)
scrawl studio <bundle> --story                       # Studio: cut a story (the quiet out, busy parts sped, one break)
scrawl studio <bundle> --sound Lo-fi --mix mix.wav   # Studio: music, effects and the voice, rendered to a WAV
scrawl studio <bundle> --sound-describe "upbeat house, no melody, auto-tune my voice" --reference song.m4a
scrawl sound analyze song.m4a                        # a song's tempo, key, chords, groove and energy (JSON)
scrawl export <bundle> --studio --out demo.mp4       # the video with its Studio edit
```

- `zoom` and `frames` write into `<bundle>/zoom/`. Leave the rest of the bundle as it is, because Scrawl manages those files and cleans them up.
- `send` without `--session` goes to the session the capture was addressed to (the `For session:` line), and otherwise to the most recently active session. With a recorded destination it refuses a different `--session` unless you pass `--reroute`, so check with the person before rerouting.
- `export` writes one `.mp4` with the ink and clicks burned in and the audio in sync (default `~/Movies/Scrawl/<bundle>.mp4`). `--zoom` eases in toward the activity. `--no-ink`, `--no-clicks`, `--hevc` and `--fps` are also available.
- `studio --preset` and `--describe` change the capture's Studio edit (`studio.json`) without opening a window and print what changed; `--preset Flat` takes the 3D environment off. A description names the device (laptop, phone, display, tablet, card), colours ("a teal floor", "purple to orange backdrop"), light ("warm light from the left", "dramatic"), the world ("fog", "stars", "a grid", "no floor"), the camera ("slow orbit", "35mm", "from above") and the finish ("more bloom", "no grain"). Words it doesn't know go to Apple's on-device model when the Mac has one. Check the result with `--still` before exporting.
- A description can also name a photographed sky (small studio, warm studio, loft, clouds, sunrise, plaza, river, night sky, or `painted sky` for the gradients), a scanned floor (worn concrete, boards, dark wood, oak, plywood, limestone, terrazzo, ceramic, granite, asphalt) and the tone curve (`film tone`, `neutral tone`). They are photographs from Poly Haven (CC0), fetched once on first use (a still or an export fetches before it renders; `scrawl looks --fetch all` fetches them ahead). The sky's sun casts the shadows from where the light's direction says; look at a still with the camera low, where its own ground shows beyond the floor.
- `studio --story` cuts the capture into a short story and prints its length, its pieces and where its break is; `--no-story` goes back to the whole recording. With a story, `--still --at` is story time. Look at a few stills across the break before exporting.
- `studio --sound STYLE` (Ambient, Lo-fi, Upbeat, House, Synthwave, Cinematic, Trap, Drum & bass, Piano, Chiptune, or `None` for the recording's own audio) and `--sound-describe` set the score and the voice the same way; `--reference SONG` makes the music like that song (tempo, key, chords, groove; never its melody); `--mix OUT.wav` renders what the export will use. Don't play it aloud from a script; measure it (`scrawl sound analyze`) instead.
- Video and audio go to the Trash 7 days after a capture unless the person changed that in Settings. After that `zoom`, `frames` and `export` can't read the video, but `frames/`, the contact sheet and `scrawl.json` remain.
- `scrawl <command> --help` lists every flag, and `scrawl skill` prints this guide as the installed version knows it.

## Making a video with Scrawl Studio

Scrawl Studio makes a whole video from captures, clips, pictures, a song and a few lines, following
the video template. Use it when the person asks for a video, a demo or a clip made from captures.

```sh
scrawl film new <bundle> [clip.mov logo.png song.m4a notes.md] --words "The idea in one sentence.
A line on screen
Another line
Try it at example.com
Name" [--length 30] [--frame wide|tall|square] [--loop] [--look dusk|ocean|mint|graphite|paper]
scrawl film score <film>          # the plan alone: <film>/score.md
scrawl film make <film> [--json]  # plan and render: <film>/film.mp4
SCRAWL_DESK_RENDER=desk.png ~/Applications/"Scrawl Studio.app"/Contents/MacOS/scrawl-helper studio-app  # the desk as a picture, never shown
scrawl film list | recordings     # films, and captures to use
scrawl film open [files]          # hand them to the app (opens behind the window in front)
```

- `new` prints the film's folder; pass it to the others. Captures are read in place, never changed.
- `--before A --now B` (or files named `…before…`, `…after…`, `…now…`) makes a before and now: the two beside each other from the first frame, in step, held on the proof, silent; `--labels "ก่อน,ตอนนี้"` sets the labels in the film's language. For change log films, follow the changelog-film skill.
- `--preset NAME` has Claude Code direct it by that guide (`scrawl film presets`; `scrawl film preset add NAME PATH` adds a file or folder by reference). The words can then be a loose brief. The director's notes are `director.md`. To change a score yourself instead, edit `score.json` and run `scrawl film make <film> --score <film>/score.json`: it checks the score and says what is wrong.
- The words: the first sentence is the idea; later lines go on screen; a line that asks closes it; a
  short last line signs off. `music: …` and `look: …` lines set the sound and the world and are not
  shown.
- Read `score.md` before showing the film: the shape, each beat's length and why, and "Left out"
  notes for lines that had no room. Look at frames across the break (`ffmpeg -ss T -i film.mp4
  -frames:v 1 f.png`). Don't play it aloud; the person does the timing pass in its table.

## Recording the screen yourself

To film something for a video or a check, record with `scrawl record`. Scrawl itself records it (the running app, or a small recorder it starts when the app isn't running), beside whatever the person is recording and beside up to five other `scrawl record` runs, each into its own bundle. Never press their shortcut, start a second Scrawl or restart the app to get a recording: that ends or loses theirs.

```sh
scrawl record --window "Simulator" --duration 20 --out /path/to/take.scrawl
scrawl record --duration 600 --out /path/to/take.scrawl &   # then `kill -INT $!` ends it, and the bundle is still built
scrawl live                                                  # what is recording and building right now
scrawl export /path/to/take.scrawl --out take.mp4
```

- Pass `--out` and use that path afterwards. `latest` is the newest capture of anyone, and several recordings may be running.
- It records without sound, and the app's own "latest" and Home pass over it. Only one recording has the microphone, and that is the person's: leave `--mic` to them.
- `--iphone` exits 75 while the phone is in use, and ends early when the person starts recording it. Exit 75 means busy, or a take cut short (stderr says which, and the bundle holds what was recorded): record again rather than working around it.
- Several `scrawl record` runs at once are whole: Scrawl records them all in one process, because two processes of one Scrawl binary recording the screen end each other's videos without an error. Don't build a way around it.
- `--window` takes part of a window title or app name, and fails when no window on screen matches (`scrawl windows` lists them). Without it the whole display under the pointer is recorded, with everything the person has on it: prefer a window.
