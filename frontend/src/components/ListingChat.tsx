import * as Dialog from "@radix-ui/react-dialog"
import { ArrowUp, ArrowUpRight, ChevronLeft, Globe2, LoaderCircle, MessageCircle, Plus, RotateCcw, X } from "lucide-react"
import { useEffect, useRef, useState } from "react"
import type { Listing, PetCard } from "../types"
import { ApiError, type Request } from "../hooks/useSession"
import { price, safeImageUrl } from "../lib/listing"
import { telegramWebApp } from "../telegram"

type Reply = {
  answer: string; thread: string | null; web_status: "off" | "found" | "unavailable"
  sources: { title: string; url: string; evidence: string }[]
}
type Turn = { question: string; reply?: Reply; error?: string; expired?: boolean }

function questions(item: Listing | PetCard) {
  if ("olx_id" in item) return ["Что известно про лоток и прививки?", "Какие условия передачи?", "Что уточнить у хозяина?"]
  const title = item.listing.title
  const gpu = item.market?.product_type === "gpu" || /видеокарт|\b(?:rtx|gtx|rx)\s*\d/i.test(title)
  const first = gpu ? /radeon|amd|\brx\s*\d/i.test(title) ? "Какой аналог у NVIDIA?" : "Какой аналог у AMD?"
    : "Какие плюсы и минусы?"
  return [first, "Стоит ли брать за эту цену?", gpu ? "Что проверить перед покупкой?" : "Что спросить у продавца?"]
}

function allowedSource(url: string) {
  return /^https:\/\/en\.wikipedia\.org\/\?curid=\d+$/.test(url) ||
    url === "https://www.tomshardware.com/reviews/gpu-hierarchy,4388.html"
}

function Message({ reply }: { reply: Reply }) {
  return <div className="chat-reply">
    <p>{reply.answer}</p>
    {reply.web_status === "unavailable" && <small>Не удалось найти источник для этой карточки. Ответ без проверки в интернете.</small>}
    {!!reply.sources.length && <details>
      <summary><Globe2 size={15}/> Источники ({reply.sources.length})</summary>
      {reply.sources.filter(s => allowedSource(s.url)).map(source => <div key={source.url}>
        <a href={source.url} target="_blank" rel="noopener noreferrer" onClick={e => {
          const app = telegramWebApp()
          if (app?.initData && app.openLink) { e.preventDefault(); app.openLink(source.url) }
        }}>{source.title} <ArrowUpRight size={15}/></a>
        <p>{source.evidence}</p>
      </div>)}
    </details>}
  </div>
}

export function ListingChat({ item, token, request, onOpen }: {
  item: Listing | PetCard; token: string; request: Request; onOpen?: (open: boolean) => void
}) {
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState("")
  const [web, setWeb] = useState(!("olx_id" in item))
  const [turns, setTurns] = useState<Turn[]>([])
  const controller = useRef<AbortController | null>(null)
  const scroll = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLTextAreaElement>(null)
  const thread = useRef<string | null>(null)
  const isPet = "olx_id" in item
  const target = isPet ? { kind: "pet", card_id: item.id } : { kind: "goods", listing_id: item.id, run_id: item.run_id }
  const photo = safeImageUrl(item.listing.image_url ?? item.listing.photos?.[0])
  const last = turns.at(-1)
  const waiting = !!last && !last.error && !last.reply
  const quick = questions(item)

  useEffect(() => () => controller.current?.abort(), [])
  useEffect(() => {
    if (!open) return
    onOpen?.(true)
    return () => onOpen?.(false)
  }, [open, onOpen])
  useEffect(() => {
    if (!open) return
    const id = requestAnimationFrame(() => {
      const box = scroll.current
      if (box) box.scrollTop = box.scrollHeight
    })
    return () => cancelAnimationFrame(id)
  }, [turns, open])
  function reset() {
    controller.current?.abort()
    controller.current = null
    thread.current = null
    setTurns([]); setDraft("")
  }
  async function ask(value: string, retry = false) {
    const question = value.trim()
    if (!question || controller.current || question.length > 500) return
    const ctl = new AbortController()
    controller.current = ctl
    const before = (retry ? turns.slice(0,-1) : turns).slice(-29)
    setTurns([...before, { question }])
    setDraft("")
    input.current?.blur()
    const timeout = setTimeout(() => ctl.abort(), 60000)
    try {
      const reply = await request<Reply>("/api/chat", token, { method: "POST", signal: ctl.signal,
        body: JSON.stringify({ target, question, web, thread: thread.current }) })
      if (controller.current !== ctl) return
      if (reply.thread) thread.current = reply.thread
      setTurns([...before, { question, reply }])
    } catch (e) {
      if (controller.current !== ctl) return
      const expired = e instanceof ApiError && e.status === 409
      if (expired) thread.current = null
      setTurns([...before, { question, expired, error: e instanceof ApiError ? e.message :
        "Нет ответа. Проверьте подключение и повторите вопрос." }])
    } finally {
      clearTimeout(timeout)
      if (controller.current === ctl) controller.current = null
    }
  }
  return <Dialog.Root open={open} onOpenChange={setOpen}>
    <Dialog.Trigger className="btn chat-trigger" aria-label="Спросить ИИ об объявлении"><MessageCircle size={18}/> Спросить ИИ</Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay chat-shade" />
      <Dialog.Content className="sheet chat-sheet" onOpenAutoFocus={e => { e.preventDefault(); (e.currentTarget as HTMLElement).focus() }}>
        <div className="sheet-head">
          <Dialog.Close className="icon-btn" aria-label="К объявлению"><ChevronLeft /></Dialog.Close>
          <Dialog.Title>Чат по объявлению</Dialog.Title>
          {!!turns.length && <button className="icon-btn" title="Новый чат" aria-label="Новый чат" onClick={reset}><Plus /></button>}
        </div>
        <div className="chat-item">
          {photo && <img src={photo} alt="" referrerPolicy="no-referrer" onError={e => e.currentTarget.hidden = true} />}
          <div><Dialog.Description>{item.listing.title}</Dialog.Description>
            <strong>{isPet ? "В добрые руки" : price(item.listing.price_kzt)}</strong>
          </div>
        </div>
        <div className="sheet-scroll chat-flow" ref={scroll} role="log" aria-label="Переписка">
          {!turns.length && <section className="chat-intro">
            <h3>Что хотите узнать?</h3>
            <p>{isPet ? "Разберу описание и помогу подготовиться к знакомству." :
              "Могу сравнить модели, оценить цену и подсказать, что проверить на встрече."}</p>
            {quick.map(q => <button key={q} onClick={() => ask(q)}>{q}<ArrowUpRight size={17}/></button>)}
            <small>Вопрос и данные карточки получит ИИ. Не отправляйте личные данные.</small>
          </section>}
          {turns.map(({ question, reply, error, expired }, index) => <div key={index} className="chat-turn">
            <p className="chat-question">{question}</p>
            {reply ? <Message reply={reply} /> : error ? <div className="chat-failure"><p role="alert">{error}</p>
              {index === turns.length-1 && <button className="btn btn-ghost" onClick={() => ask(question,true)}>
                <RotateCcw size={16}/>{expired ? "Спросить заново" : "Повторить"}</button>}</div>
              : <p className="chat-working" role="status"><LoaderCircle className="spin" size={17}/>{web ? "Проверяю источники и карточку…" : "Читаю объявление…"}</p>}
          </div>)}
        </div>
        <form className="chat-compose" onSubmit={e => { e.preventDefault(); ask(draft) }}>
          <div className="chat-tools">
            <button type="button" aria-pressed={web} disabled={waiting} onClick={() => setWeb(v => !v)}><Globe2 size={16}/>Интернет {web ? "вкл." : "выкл."}</button>
            {draft.length > 400 && <span>{draft.length}/500</span>}
            {waiting && <button type="button" onClick={() => {
              controller.current?.abort(); controller.current = null
              setDraft(last.question); setTurns(turns.slice(0,-1))
            }}><X size={15}/>Остановить</button>}
          </div>
          <div className="chat-input">
            <textarea ref={input} aria-label="Вопрос об объявлении" placeholder="Ваш вопрос…" rows={2} maxLength={500}
              value={draft} onChange={e => setDraft(e.target.value)} onKeyDown={e => {
                if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && !matchMedia("(pointer: coarse)").matches) {
                  e.preventDefault(); void ask(draft)
                }
              }} />
            <button className="icon-btn" disabled={!draft.trim() || waiting} aria-label="Отправить вопрос"><ArrowUp size={23}/></button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
