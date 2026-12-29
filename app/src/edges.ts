/** Whether the page goes on above and below what can be seen. The styles soften the edge there, each in its own way. */
export function tellEdges() {
  const page = document.getElementById('page')
  if (!page) return
  const root = document.documentElement
  root.toggleAttribute('data-above', page.scrollTop > 2)
  root.toggleAttribute('data-below', page.scrollTop + page.clientHeight < page.scrollHeight - 2)
}

// Scrolling does not bubble
document.addEventListener('scroll', tellEdges, { capture: true, passive: true })
window.addEventListener('resize', tellEdges)
