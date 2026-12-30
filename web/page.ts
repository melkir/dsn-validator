// The race of the measures, then the links between the lines of the example.
import measures from "./bench.json"

const find = <T extends Element>(selector: string, inside: ParentNode = document): T => {
  const found = inside.querySelector<T>(selector)
  if (found === null) throw new Error(`${selector} is not in the page`)
  return found
}

/** Run once, when the element has come well into view. */
function whenSeen(element: Element, run: () => void): void {
  new IntersectionObserver(
    ([entry], observer) => {
      if (entry?.isIntersecting !== true) return
      observer.disconnect()
      run()
    },
    { rootMargin: "0px 0px -25% 0px" },
  ).observe(element)
}

const sheet: HTMLElement = find("#sheet")
const links: SVGElement = find(".links", sheet)
const buttons: HTMLButtonElement[] = [...sheet.querySelectorAll("button")]
const verdict: HTMLElement = find("strong", sheet)
const others: Element[] = [...sheet.querySelectorAll("[data-to]")]

// They are made once, so that a new size of the page does not draw them again.
const paths = others.map((_, index) => {
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path")
  path.setAttribute("pathLength", "1")
  path.style.setProperty("--turn", String(index))
  return path
})
links.append(...paths)

function draw(): void {
  const { top } = sheet.getBoundingClientRect()
  const middle = (line: Element) => {
    const number = find(".number", line).getBoundingClientRect()
    return number.top + number.height / 2 - top
  }
  const margin = -Number.parseFloat(getComputedStyle(links).left)
  const [x, from] = [margin - 4, middle(find("[data-from]", sheet))]
  for (const [index, line] of others.entries()) {
    const y = middle(line)
    const far = x - (margin - 14) * (0.42 + (0.58 * (index + 1)) / others.length)
    paths[index]?.setAttribute(
      "d",
      `M${x} ${from}C${far} ${from + 8} ${far} ${y - 8} ${x} ${y}M${x - 7} ${y - 6}L${x} ${y}L${x - 8} ${y + 4}`,
    )
  }
}

/** What the engine finds once one side is corrected, or neither. */
const results: Record<string, string> = {
  from: "1 ligne corrigée, aucune erreur trouvée",
  to: "5 lignes corrigées, aucune erreur trouvée",
}

function choose(side: string): void {
  sheet.dataset["fixed"] = side
  verdict.textContent = results[side] ?? "4 erreurs"
  for (const button of buttons) button.ariaPressed = String(button.value === side)
}

// Pressing the same button again brings the errors back.
for (const button of buttons) {
  button.addEventListener("click", () => {
    choose(button.ariaPressed === "true" ? "" : button.value)
  })
}
// It also runs once at the start, and when the fonts change the height of the lines.
new ResizeObserver(draw).observe(sheet)

const slider: HTMLInputElement = find(".size input")
const french: Intl.NumberFormat = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 1 })
const seconds: Intl.NumberFormat = new Intl.NumberFormat("fr-FR", { minimumFractionDigits: 1, maximumFractionDigits: 1 })
const still = matchMedia("(prefers-reduced-motion: reduce)").matches
const rows = [...document.querySelectorAll(".race p")].map(row => ({
  bar: find<HTMLElement>("i i", row),
  time: find("b", row),
}))
const rerun: HTMLButtonElement = find("#rerun")
let frame = 0

/** The time spent, and until the end, how long it will take. */
function clock(spent: number, total: number): string {
  if (total < 1000) return `${Math.round(spent)} ms`
  const running = spent < total ? `${seconds.format(spent / 1000)} / ` : ""
  return `${running}${seconds.format(total / 1000)} s`
}

/** Both bars share one scale and grow in real time, so that the end compares their lengths. */
function race(times: number[], done: boolean): void {
  const start = performance.now()
  const longest = Math.max(...times)
  const step = () => {
    const elapsed = done ? Infinity : performance.now() - start
    for (const [index, { bar, time }] of rows.entries()) {
      const total = times[index] ?? 0
      const spent = Math.min(elapsed, total)
      bar.style.width = `${(100 * spent) / longest}%`
      time.textContent = clock(spent, total)
    }
    if (elapsed < longest) frame = requestAnimationFrame(step)
  }
  cancelAnimationFrame(frame)
  step()
}

function measure(done = still): void {
  const chosen = measures[slider.valueAsNumber]
  if (chosen === undefined) return
  const employees = french.format(chosen.employees)
  find(".size output").textContent = employees
  slider.ariaValueText = `${employees} salariés`
  const [ours, official] = chosen.memory
  find(".memory b").textContent = `${ours} Mio`
  find(".memory span").textContent = `${official} Mio`
  race(chosen.time, done)
}

slider.max = String(measures.length - 1)
slider.addEventListener("input", () => measure())
rerun.hidden = still
rerun.addEventListener("click", () => measure())
measure(true)
whenSeen(find(".race"), () => measure())

// The conversation, one step after the other. Its first message is always there.
const talk: HTMLElement = find(".talk")
const replay: HTMLButtonElement = find("#replay")
for (const [turn, step] of talk.querySelectorAll<HTMLElement>(".me, .ai, .trace > *").entries()) {
  step.style.setProperty("--turn", String(turn))
}
talk.dataset["play"] = "wait"
whenSeen(talk, () => {
  talk.dataset["play"] = "run"
})
replay.hidden = still
replay.addEventListener("click", () => {
  for (const animation of talk.getAnimations({ subtree: true })) {
    if (animation instanceof CSSAnimation) {
      animation.currentTime = 0
      animation.play()
    }
  }
})
