import * as Dialog from "@radix-ui/react-dialog"
import { ChevronLeft, ChevronRight, Expand, ImageOff, X } from "lucide-react"
import { useLayoutEffect, useRef, useState } from "react"
import { safeImageUrl } from "../lib/listing"
import type { Listing } from "../types"

export function Gallery({ listing, onFullscreen }: { listing: Listing["listing"]; onFullscreen: (open: boolean) => void }) {
  const [index, setIndex] = useState(0)
  const [failed, setFailed] = useState<string[]>([])
  const [full, setFull] = useState(false)
  useLayoutEffect(() => {
    if (!full) return
    onFullscreen(true)
    return () => onFullscreen(false)
  }, [full, onFullscreen])
  const start = useRef<[number, number] | null>(null)
  const swiped = useRef(false)
  const urls = (listing.photos ?? []).map(safeImageUrl).filter((url): url is string => !!url)
  const fallback = safeImageUrl(listing.image_url)
  if (!urls.length && fallback) urls.push(fallback)
  const photos = [...new Set(urls)].filter(url => !failed.includes(url))
  const at = Math.min(index, photos.length - 1)
  const change = (step: number) => setIndex((at + photos.length + step) % photos.length)

  function view(large: boolean) {
    if (!photos.length) return <div className="gallery missing"><ImageOff size={28} />Фото недоступно</div>
    const image = <img src={photos[at]} alt={listing.title} referrerPolicy="no-referrer" draggable={false}
      onError={() => setFailed(old => [...old, photos[at]])} />
    return <div className="gallery"
      onTouchStart={event => {
        swiped.current = false
        const touch = event.touches[0]
        start.current = event.touches.length === 1 ? [touch.clientX, touch.clientY] : null
      }}
      onTouchEnd={event => {
        if (!start.current || photos.length < 2) return
        const touch = event.changedTouches[0]
        const dx = touch.clientX - start.current[0]
        const dy = touch.clientY - start.current[1]
        start.current = null
        if (Math.abs(dx) < 36 || Math.abs(dx) <= Math.abs(dy)) return
        swiped.current = true
        change(dx < 0 ? 1 : -1)
      }}
      onKeyDown={event => {
        if (event.key === "ArrowRight") change(1)
        if (event.key === "ArrowLeft") change(-1)
      }}>
      {large ? image : <button className="open-photo" aria-label="Открыть фото на весь экран" onClick={() => {
        if (!swiped.current) setFull(true)
        swiped.current = false
      }}>{image}<Expand size={17} /></button>}
      {photos.length > 1 && <>
        <button className="icon-btn photo-prev" aria-label="Предыдущее фото" onClick={() => change(-1)}><ChevronLeft /></button>
        <button className="icon-btn photo-next" aria-label="Следующее фото" onClick={() => change(1)}><ChevronRight /></button>
        <span className="counter" aria-live="polite">{at + 1} / {photos.length}</span>
      </>}
    </div>
  }
  return <>
    {view(false)}
    <Dialog.Root open={full} onOpenChange={setFull}>
      <Dialog.Portal>
        <Dialog.Content className="lightbox">
          <Dialog.Title className="sr-only">Фотографии</Dialog.Title>
          <Dialog.Description className="sr-only">{listing.title}</Dialog.Description>
          <Dialog.Close asChild><button className="icon-btn close-detail" aria-label="Закрыть фото"><X /></button></Dialog.Close>
          {view(true)}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  </>
}
