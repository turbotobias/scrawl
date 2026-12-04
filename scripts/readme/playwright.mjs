// The Playwright the changelog's videos use (../pace's), with its browsers: nothing is installed for
// the README's videos. `PLAYWRIGHT_CORE` points elsewhere.
import { createRequire } from 'node:module'
import { homedir } from 'node:os'
import { join } from 'node:path'

process.env.PLAYWRIGHT_BROWSERS_PATH ||= join(homedir(), '.cache/pace/playwright')
const require = createRequire(import.meta.url)
export const { chromium } = require(
  process.env.PLAYWRIGHT_CORE ?? join(homedir(), 'code/pace/node_modules/.pnpm/playwright-core@1.63.0/node_modules/playwright-core'),
)
