export type Settings = {
  palette: string
  color: boolean
  algorithm: string
  strength: number
  serpentine: boolean
  seed: bigint
}

export type ImageMessage = {
  kind: "image"
  id: number
  width: number
  height: number
  pixels: Uint8Array<ArrayBuffer>
}

export type Request = ImageMessage | { kind: "dither", id: number, settings: Settings }

export type Reply =
  | { kind: "ready" }
  | { kind: "done", id: number, width: number, height: number, rgba: Uint8Array<ArrayBuffer>, ditherMs: number }
  | { kind: "error", id: number, message: string }
