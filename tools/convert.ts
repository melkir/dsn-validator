// Turn a synthetic declaration for the norm of 2026 into one for 2027.

/** Fields that the norm of 2027 no longer has. */
const REMOVED = /^S21\.G00\.(06\.003|11\.002),[^\n]*\n?/gm

/** Nothing if the file does not follow the norm of 2026. */
export function convert(input: Uint8Array): Uint8Array | undefined {
  const text = Buffer.from(input).toString("latin1")
  if (!text.includes("P26V01")) return undefined
  const removed = text.match(REMOVED)?.length ?? 0
  const kept = text.replaceAll("P26V01", "P27V01").replace(REMOVED, "")
  // A wrong total stays wrong by as much.
  const total = kept.replace(/^(S90\.G00\.90\.001,')(\d+)(?=')/gm, (line, start: string, count: string) =>
    Number(count) > removed ? `${start}${Number(count) - removed}` : line,
  )
  return Buffer.from(total, "latin1")
}
