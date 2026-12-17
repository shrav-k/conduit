// The CLI also requests a video encoder. Ask this locked Playwright release's
// own installer for the headless shell alone and leave other caches intact.
import {createRequire} from 'node:module'

const {registry} = createRequire(import.meta.url)('playwright-core/lib/coreBundle').registry
await registry.install([registry.findExecutable('chromium-headless-shell')], {gc:false})
