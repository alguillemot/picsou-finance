import { useEffect, useRef, useState } from 'react'
import { scrollParent } from '@/lib/scroll-parent'

/**
 * Whether a sticky line has left its place, read from a marker where it rests: the line draws a
 * rule under itself only then, over the content that passes beneath it.
 */
export function useStuck(active = true) {
  const marker = useRef<HTMLDivElement>(null)
  const [stuck, setStuck] = useState(false)
  useEffect(() => {
    const el = marker.current
    if (!active || !el || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(
      ([entry]) => setStuck(!entry.isIntersecting && entry.boundingClientRect.top < (entry.rootBounds?.top ?? 0)),
      { root: scrollParent(el) },
    )
    observer.observe(el)
    return () => observer.disconnect()
  }, [active])
  return [marker, active && stuck] as const
}
