import init, { dither_rgba } from "../pkg/rthid_web.js"
import type { ImageMessage, Reply, Request } from "./messages.js"

let image: ImageMessage | undefined

try {
  await init()
  postMessage({ kind: "ready" } satisfies Reply)
} catch (error) {
  postMessage({ kind: "error", id: 0, message: error instanceof Error ? error.message : String(error) } satisfies Reply)
}

onmessage = ({ data }: MessageEvent<Request>) => {
  if (data.kind === "image") {
    image = data
    return
  }

  const { id, settings } = data
  try {
    if (image?.id !== id) throw new Error("Image unavailable")
    const { width, height, pixels } = image
    const { palette, color, algorithm, strength, serpentine, seed } = settings
    const start = performance.now()
    const bytes = dither_rgba(pixels, width, height, palette, color, algorithm, strength, serpentine, seed)
    const ditherMs = performance.now() - start
    const buffer = bytes.buffer
    if (!(buffer instanceof ArrayBuffer)) throw new Error("Expected a transferable pixel buffer")
    const rgba = new Uint8Array(buffer, bytes.byteOffset, bytes.length)
    postMessage({ kind: "done", id, width, height, rgba, ditherMs } satisfies Reply, [buffer])
  } catch (error) {
    postMessage({ kind: "error", id, message: error instanceof Error ? error.message : String(error) } satisfies Reply)
  }
}
