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

### Working on the desk

| What | How |
|---|---|
| Stop a Make | the ■ beside the button, or ⌘.; it stops the director's `claude` and `ffmpeg` too. Quitting while one runs asks first |
| Another film while one is made | choose it; the Make button says another is being made, with **Show It** and **Stop**. The result lands on its own film |
| Order of what's in a film | drag a tile onto another, or Move Earlier / Later in its menu; footage is numbered when there's more than one |
| A file moved or deleted | its tile says **Missing** with **Find It…**; Make won't start until it's found or taken out |
| The same recording twice | not added again; the sidebar marks the ones in this film |
| An empty film | Make is off until there are words or something to use; New Film reuses an empty one instead of leaving another folder |
| A finished film | Open, Share…, Save a Copy…, drag it out, Show in Finder, the score, the director's notes; a note when the film changed since |
| Films you don't want | Move to Trash… in a film's menu (or File); its recordings stay where they are |
| Many films | the filter above the sidebar narrows films and recordings |
| Editors | one window per recording; opening shows a spinner on the row, and a second open brings it to the front |

Behind other apps the desk stops looking for new films and recordings, and catches up when it
comes back. `SCRAWL_DESK_RENDER=desk.png` (with `SCRAWL_FILMS_DIR`, and `SCRAWL_DESK_FILM` for the
film shown) draws the desk to a picture without showing it, for checking its layout.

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

## Before and now

For a change log: give the film the same screen before a change and after it, and Studio makes a
before and now. Use `--before` and `--now`, files named with `before`, `after` or `now`, or **Use as
the Before / Now** on a thing on the desk.

- **From the first frame**, with no card in front: side by side, or one above the other when that
  shows them larger, so a tall phone screen goes across and a wide page goes down. Each sits in a
  rounded window on the look, with its label above it, in your language (`--labels "ก่อน,ตอนนี้"`,
  or the desk's Labels row).
- **In step**: each plays in real time, and the shorter holds its last frame. Then both hold the
  proof for 0.7 s, and it ends there. It is silent unless you give it a song, and with **Loop** the
  end cuts back to the start.
- **Words** go below the pair, never over what changed. One line stays up for the whole film; more
  lines share the time.
- A director (a preset) gets the pair as `side` shots in `score.json`. The **Changelog** preset
  (`~/.claude/skills/changelog-film`) holds the rules for change log films.

## Presets

A preset is a guide for making films, and with one chosen Claude Code directs the film by it. A
preset is a file or a folder: the video template skill with its references, a style guide, a brand
book, notes on what your films are for, a folder of example frames. Studio keeps where it is, never
a copy, so every Make reads it as it is then. When the video template changes, the next film follows.

**Video template** is built in when Claude Code has the skill (`~/.claude/skills/video-template`).
Add your own with the **+** beside Preset on the desk or `scrawl film preset add NAME PATH`. The list
is `film-presets.json` beside Scrawl's config, and it holds names and paths only.

With a preset, Make:

1. Drafts the film by Studio's rules, as without one: `score.md`, `score.json`, `read.json`.
2. Runs `claude -p` in the film's folder. It gets the preset (where to start in a folder and every
   file in it), your words as the brief, what Studio read, the draft, and the form of
   `score.json`. It can read, write in the folder, and run `scrawl film` and `ffmpeg`. It has no
   MCP servers and keeps no session.
3. The director rewrites `score.json` and renders it with `scrawl film make . --score score.json`.
   That command checks the score first: shots out of order, a piece past a clip's end, a card too
   short to read. It looks at frames, renders again if it needs to (three renders at most), and
   writes `director.md`: what it changed and why, and what a person still has to judge.
4. The button shows what it is doing ("Reading SKILL.md", "Rendering the director's cut"). When it
   can't finish (Claude Code not signed in, no `claude`, 20 minutes gone), the film is made from
   Studio's own draft and the notes say why.

With a preset your words can be anything a director would take: the idea, who it is for, what to
show, how long, how it ends. Studio's rules read them line by line; the director reads them as a
brief. `SCRAWL_FILM_AGENT` names another command and `SCRAWL_FILM_MODEL` a model.

## Code

| What | Where |
|---|---|
| Reading, scoring, the plan, `score.md`, checking a score | `src/studio/film.rs` |
| Presets and the director | `src/studio/director.rs` |
| The renderer (one composition, Core Animation for cards, pictures and captions) | `helper/Film.swift` |
| The desk and the hosted editor | `helper/StudioApp.swift`, `helper/Studio.swift` |
| `scrawl film …` | `src/main.rs` (`FilmCommand`) |
| Opening Studio from Scrawl | `src/studio/mod.rs` (`open_studio_app`, `offered`), `src/ui.rs` (`start_studio`) |
| The bundle | `scripts/install-app.sh` |
