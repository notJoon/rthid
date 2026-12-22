import type { Reply, Request } from "./messages.js"

const controls = document.querySelector<HTMLFieldSetElement>("#controls")!
const status = document.querySelector("#status")!
const result = document.querySelector<HTMLCanvasElement>("#result")!
const output = result.getContext("2d")!
const input = (id: string) => document.querySelector<HTMLInputElement>(id)!
const select = (id: string) => document.querySelector<HTMLSelectElement>(id)!

let worker: Worker
let file: File | undefined
let id = 0
let decodeMs: number | undefined
let postedAt: number | undefined
let pending = false

function showError(error: unknown) {
  status.textContent = error instanceof Error ? error.message : String(error)
}

function draw() {
  if (decodeMs === undefined) return
  if (postedAt !== undefined) {
    // Read the latest controls when the worker becomes available.
    pending = true
    return
  }
  try {
    const seedText = input("#seed").value
    if (!/^\d+$/.test(seedText) || BigInt(seedText) > 0xffffffffffffffffn) {
      throw new Error("Seed must be an unsigned 64-bit integer in decimal.")
    }
    const settings = {
      seed: BigInt(seedText),
      palette: input("#palette").value,
      color: select("#mode").value === "Color",
      algorithm: select("#algorithm").value,
      strength: input("#strength").valueAsNumber,
      serpentine: input("#serpentine").checked,
    }
    postedAt = performance.now()
    worker.postMessage({ kind: "dither", id, settings } satisfies Request)
    status.textContent = "Dithering…"
  } catch (error) {
    postedAt = undefined
    showError(error)
  }
}

function receive({ data }: MessageEvent<Reply>) {
  if (data.kind === "ready") {
    controls.disabled = false
    status.textContent = "Ready"
    return
  }

  const start = postedAt
  postedAt = undefined
  try {
    if (data.id === id && !pending) {
      if (data.kind === "error") showError(data.message)
      else if (decodeMs !== undefined && start !== undefined) {
        const { width, height, rgba, ditherMs } = data
        const image = new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length), width, height)
        if (result.width !== width) result.width = width
        if (result.height !== height) result.height = height
        const paintStart = performance.now()
        output.putImageData(image, 0, 0)
        const end = performance.now()
        status.textContent = `${width} × ${height} | decode + resize ${decodeMs.toFixed(2)} ms | dither ${ditherMs.toFixed(2)} ms | round trip ${(end - start).toFixed(2)} ms | putImageData ${(end - paintStart).toFixed(2)} ms`
      }
    }
  } catch (error) {
    showError(error)
  }
  if (pending) {
    pending = false
    draw()
  }
}

async function decode(selected?: File) {
  if (!selected) return
  file = selected
  const current = ++id
  decodeMs = undefined
  pending = false
  status.textContent = "Decoding…"
  try {
    const start = performance.now()
    const bitmap = await createImageBitmap(selected)
    try {
      // A newer file or size takes precedence when decoding finishes out of order.
      if (current !== id) return
      const ratio = Math.min(1, Number(select("#limit").value) / Math.max(bitmap.width, bitmap.height))
      const canvas = document.createElement("canvas")
      canvas.width = Math.max(1, Math.round(bitmap.width * ratio))
      canvas.height = Math.max(1, Math.round(bitmap.height * ratio))
      const context = canvas.getContext("2d")!
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
      const { width, height, data } = context.getImageData(0, 0, canvas.width, canvas.height)
      decodeMs = performance.now() - start
      const pixels = new Uint8Array(data.buffer, data.byteOffset, data.length)
      worker.postMessage({ kind: "image", id, width, height, pixels } satisfies Request, [pixels.buffer])
    } finally {
      bitmap.close()
    }
    draw()
  } catch (error) {
    if (current === id) {
      decodeMs = undefined
      showError(error)
    }
  }
}

document.addEventListener("dragover", event => event.preventDefault())
document.addEventListener("drop", event => {
  event.preventDefault()
  if (!controls.disabled) void decode(event.dataTransfer?.files[0])
})
controls.addEventListener("input", ({ target }) => {
  if (target instanceof HTMLInputElement && target.id === "file") void decode(target.files?.[0])
  else if (target instanceof HTMLSelectElement && target.id === "limit") void decode(file)
  else draw()
})

try {
  worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" })
  worker.onmessage = receive
  worker.onerror = event => {
    controls.disabled = true
    showError(event.message || "Worker failed to load")
  }
} catch (error) {
  showError(error)
}
