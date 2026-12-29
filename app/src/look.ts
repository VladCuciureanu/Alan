/** How the window looks: one of three styles, a color, and light or dark. Each PC keeps its own choice. */
import { backend } from './backend.ts'

/** The window calls them Classic, Plastic and Glass. These are the names that each PC has stored, so they stay. */
export const STYLES = ['classic', 'shell', 'display'] as const
export const COLORS = ['system', 'blue', 'pine', 'plum', 'cherry', 'copper', 'graphite'] as const
export const MODES = ['system', 'light', 'dark'] as const

export const look = {
  style: kept('style', STYLES),
  color: kept('color', COLORS),
  mode: kept('mode', MODES),
}
export type Look = typeof look

function kept<T extends string>(name: string, all: readonly [T, ...T[]]): T {
  const value = localStorage.getItem(`look-${name}`) as T
  return all.includes(value) ? value : all[0]
}

const root = document.documentElement
const night = matchMedia('(prefers-color-scheme: dark)')

function apply() {
  root.dataset.style = look.style
  root.dataset.color = look.color
  root.dataset.mode = look.mode === 'system' ? (night.matches ? 'dark' : 'light') : look.mode
}

export function choose<K extends keyof Look>(name: K, value: Look[K]) {
  look[name] = value
  localStorage.setItem(`look-${name}`, value)
  apply()
}

/**
 * The hue of a color, and how much color it has next to Hamachi's blue. The styles choose the lightness themselves, so
 * that text stays readable on any of them.
 */
export function tint(color: string): { hue: number; strength: number } | null {
  const parts = /^#([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(color)?.slice(1)
  if (!parts) return null
  const [r, g, b] = parts.map((part) => {
    const c = parseInt(part, 16) / 255
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  }) as [number, number, number]
  // https://bottosson.github.io/posts/oklab/
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  const x = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const y = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  const hue = (Math.atan2(y, x) * 180) / Math.PI
  return { hue: Math.round((hue + 360) % 360), strength: Math.round(Math.min(1.25, Math.hypot(x, y) / 0.12) * 100) / 100 }
}

/** The top and the bottom of the program's icon, in the window's color. White on both stays readable. */
export function iconColors() {
  const style = getComputedStyle(root)
  const [hue, strength] = ['--h', '--c'].map((name) => style.getPropertyValue(name).trim() || '0')
  const canvas = Object.assign(document.createElement('canvas'), { width: 1, height: 1 })
  const paint = canvas.getContext('2d', { willReadFrequently: true })!
  return [`oklch(0.62 ${0.13 * Number(strength)} ${hue})`, `oklch(0.43 ${0.1 * Number(strength)} ${hue})`].map((color) => {
    paint.fillStyle = color
    paint.fillRect(0, 0, 1, 1)
    return [...paint.getImageData(0, 0, 1, 1).data.slice(0, 3)]
  })
}

async function readAccent(changed: () => void) {
  const found = tint((await backend.accent().catch(() => null)) ?? '')
  if (!found) return
  root.style.setProperty('--system-h', String(found.hue))
  root.style.setProperty('--system-c', String(found.strength))
  changed()
}

/** `changed`: the system has told its color. */
export function startLook(changed: () => void) {
  apply()
  night.addEventListener('change', apply)
  // The user may have come from the system's settings
  window.addEventListener('focus', () => void readAccent(changed))
  void readAccent(changed)
}
