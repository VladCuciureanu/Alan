/** An update ends Alan and starts the new one. If he was on before, the new one switches on again, once. */
const KEY = 'on-before-update'
/** Later, the user has started him for some other reason. */
const PATIENCE = 5 * 60_000

export const noteOn = (version: string) => localStorage.setItem(KEY, JSON.stringify({ version, at: Date.now() }))
export const forgetOn = () => localStorage.removeItem(KEY)

/** Whether this start is the one after the update. Asking takes the note away. */
export function takeNote(version: string) {
  const text = localStorage.getItem(KEY)
  forgetOn()
  if (!text) return false
  try {
    const note = JSON.parse(text) as { version: string; at: number }
    const past = Date.now() - note.at
    return note.version !== version && past >= 0 && past < PATIENCE
  } catch {
    return false
  }
}
