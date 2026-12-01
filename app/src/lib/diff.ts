export interface PatchLine {
  sign: ' ' | '+' | '-'
  noNewline?: boolean
  text: string
  before?: number
  after?: number
}

export interface Hunk {
  header: string
  lines: PatchLine[]
}

export function parsePatch(text: string) {
  const hunks: Hunk[] = []
  const metadata: string[] = []
  let hunk: Hunk | undefined
  let before = 0
  let after = 0
  let sections = 0
  for (const line of text.split(/\r?\n/)) {
    if (/^diff --(?:git|cc|combined) /.test(line)) {
      sections++
      hunk = undefined
    }
    const header = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line)
    if (header) {
      before = Number(header[1])
      after = Number(header[2])
      hunk = { header: line, lines: [] }
      hunks.push(hunk)
      continue
    }
    if (!line) continue
    const sign = line[0]
    if (hunk && line === '\\ No newline at end of file') {
      const previous = hunk.lines.at(-1)
      if (previous) previous.noNewline = true
      continue
    }
    if (hunk && (sign === ' ' || sign === '+' || sign === '-')) {
      hunk.lines.push({ sign, text: line.slice(1), before: ' -'.includes(sign) ? before++ : undefined,
        after: ' +'.includes(sign) ? after++ : undefined })
    } else if (!/^(diff --git |index |--- |\+\+\+ )/.test(line)) {
      metadata.push(line)
    }
  }
  // Combined conflict patches and multi-pair type changes have different column semantics.
  if (sections > 1 || /^@@@/m.test(text)) return { hunks: [], metadata: text.trimEnd() }
  if (metadata.some((line) => line.startsWith('Binary files '))) return { hunks, metadata: '二进制文件内容有变化。' }
  return { hunks, metadata: metadata.join('\n') }
}

export interface LinePair { left?: PatchLine; right?: PatchLine }

export function pairLines(lines: PatchLine[]): LinePair[] {
  const pairs: LinePair[] = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    if (line.sign === ' ') {
      pairs.push({ left: line, right: line })
      i++
      continue
    }
    const start = i
    while (lines[i]?.sign === '-') i++
    const middle = i
    while (lines[i]?.sign === '+') i++
    const count = Math.max(middle - start, i - middle)
    for (let n = 0; n < count; n++) {
      pairs.push({ left: start + n < middle ? lines[start + n] : undefined,
        right: middle + n < i ? lines[middle + n] : undefined })
    }
  }
  return pairs
}

// Mark the changed span between the common prefix and suffix of a replacement.
export function changedSpan(value: string, other: string) {
  let start = 0
  let tail = 0
  const length = Math.min(value.length, other.length)
  while (start < length && value[start] === other[start]) start++
  while (tail < length - start && value[value.length - 1 - tail] === other[other.length - 1 - tail]) tail++
  if (start + tail < 2 || start + tail === value.length) return null
  return [start, value.length - tail] as const
}
