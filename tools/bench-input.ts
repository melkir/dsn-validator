const three = (value: number) => String(value + 1).padStart(3, "0")

/** One employee, copied with other social security numbers, and the right total. */
export function declaration(sample: string, employees: number): string {
  const [start, end] = [sample.indexOf("S21.G00.30."), sample.indexOf("S90.")]
  const copies = Array.from({ length: employees }, (_, index) => {
    const id = three(Math.floor(index / 999)) + three(index % 999)
    return sample.slice(start, end).replace(/^(S21\.G00\.30\.001,'\d{7})\d{6}/, `$1${id}`)
  })
  const text = sample.slice(0, start) + copies.join("") + sample.slice(end)
  return text.replace(/(S90\.G00\.90\.001,')\d+/, `$1${text.trimEnd().split("\n").length}`)
}
