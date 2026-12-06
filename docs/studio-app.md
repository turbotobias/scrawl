# Scrawl Studio

Scrawl records; Scrawl Studio makes the video. This page says how the two are split, what happens
when you press Make, and where the code is.

## Two apps, one pair of binaries

`scripts/install-app.sh` installs `~/Applications/Scrawl Studio.app` beside Scrawl. It holds copies
of the same two binaries. Its main executable is `scrawl-helper`: started with no arguments under
the bundle id `dev.kitlangton.scrawl.studio`, it opens the desk (`helper/StudioApp.swift`) instead
of acting as Scrawl's helper. The `scrawl` beside it composes and renders (`scrawl film …`), and runs
the editor for one capture as `scrawl studio BUNDLE --serve`, whose window the desk hosts.

They pass work to each other through files:

| From | To | How |
|---|---|---|
| Scrawl's Home, **Open in Studio** | Studio | `open -a "Scrawl Studio" BUNDLE` (`studio::open_studio_app`): a new film with the capture on it |
| Scrawl's menu, **Open Last Capture in Studio…** | Studio | the same, with the latest capture |
| A shell or an agent | Studio | `scrawl film open [FILES]` (behind the window in front) |
| Scrawl's captures folder | the desk | listed under From Scrawl; a new one is offered as "Just recorded" |
| Finder | Studio | drop files on its Dock icon or Open With: a new film with them |

Without Scrawl Studio installed, Scrawl opens the editor in its own process, as before.

## The desk

A film is a folder in `~/Movies/Scrawl Studio` (`SCRAWL_FILMS_DIR` moves it; tests use that):

| File | What |
|---|---|
| `brief.json` | what you wrote, the frame, the length, the look, Loop, and what to use |
| `materials/` | copies of what you dropped (captures are referenced in place, never copied or changed) |
| `score.md` | the plan: idea, shape drawn, every beat with its length and why, the timing pass |
| `film.json` | what the renderer draws |
| `shots/` | each capture's shot in its Studio look, frames of it |
| `film.mp4` | the film |

Text dropped on the desk is added to the words; anything else is copied in. A text field, a drop
zone, three choices and Make: the button shows each step and its progress.

## The template

Make reads everything first: each capture's story (what it says and draws, the quiet cut out, the
busy parts sped through, its break), each clip's motion, each picture, a song's tempo, beats and
energy. Then it applies the video template (`~/.claude/skills/video-template`):

- **The idea** is your first sentence. Its first clause is the title when the sentence is long.
- **The form** comes from what you gave: a demo (a capture or clips), a reveal (pictures), words
  (text alone), a sting (6 s or less) or a loop.
- **The shape**: a steady stretch, one break that changes several layers at once (the camera
  punches in, the music drops), a landing that holds 1.6 s, then the ask and the name.
- **Lengths** are computed: text at 3 words a second and never under a second, a title read twice,
  0.8 s to take in a picture, every cut on the music's beat.
- **Lines** go over the footage's steady stretch, spread evenly; a short label may sit over the
  voice, a longer line waits for quiet. Lines that the footage has no room for go before it as cards
  of one length, the steady line the break then breaks. A line that fits nowhere is named in the
  notes, never squeezed in.
- **Music** is Studio's own, written to the film's tempo with its drop on the break and ducked under
  speech, or your song, laid so its drop lands on the break.

What it cannot judge is in `score.md` under "Yours to do": watch it at normal speed and mark each
beat. Change the words or the length and press Make again.

## Code

| What | Where |
|---|---|
| Reading, scoring, the plan, `score.md` | `src/studio/film.rs` |
| The renderer (one composition, Core Animation for cards, pictures and captions) | `helper/Film.swift` |
| The desk and the hosted editor | `helper/StudioApp.swift`, `helper/Studio.swift` |
| `scrawl film …` | `src/main.rs` (`FilmCommand`) |
| Opening Studio from Scrawl | `src/studio/mod.rs` (`open_studio_app`, `offered`), `src/ui.rs` (`start_studio`) |
| The bundle | `scripts/install-app.sh` |
