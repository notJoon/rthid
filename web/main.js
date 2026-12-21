import init, { dither_rgba } from "./pkg/rthid_web.js";

const byId = (id) => document.getElementById(id);
const controls = byId("controls");
const status = byId("status");
const result = byId("result");
const output = result.getContext("2d");
let file;
let pixels;
let decodeMs;
let request = 0;

function draw() {
  if (!pixels) return;
  try {
    const seedText = byId("seed").value;
    if (!/^\d+$/.test(seedText) || BigInt(seedText) > 0xffffffffffffffffn) {
      throw new Error("Seed must be an unsigned 64-bit integer in decimal.");
    }
    const seed = BigInt(seedText);
    const palette = byId("palette").value;
    const color = byId("mode").value === "Color";
    const algorithm = byId("algorithm").value;
    const strength = byId("strength").valueAsNumber;
    const serpentine = byId("serpentine").checked;
    const { data, width, height } = pixels;

    // TODO: Use a Web Worker to keep the page responsive if dither timings show long frames.
    const start = performance.now();
    const rgba = dither_rgba(data, width, height, palette, color, algorithm, strength, serpentine, seed);
    const ditherMs = performance.now() - start;

    const image = new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length), width, height);
    if (result.width !== width) result.width = width;
    if (result.height !== height) result.height = height;
    const paintStart = performance.now();
    output.putImageData(image, 0, 0);
    const paintMs = performance.now() - paintStart;
    status.textContent = `${width} × ${height} | decode + resize ${decodeMs.toFixed(2)} ms | dither ${ditherMs.toFixed(2)} ms | putImageData ${paintMs.toFixed(2)} ms`;
  } catch (error) {
    status.textContent = error.message;
  }
}

async function decode(selected) {
  if (!selected) return;
  file = selected;
  const current = ++request;
  pixels = undefined;
  status.textContent = "Decoding…";
  try {
    const start = performance.now();
    const bitmap = await createImageBitmap(selected);
    try {
      // A newer file or size takes precedence if decoding finishes out of order.
      if (current !== request) return;
      const ratio = Math.min(1, Number(byId("limit").value) / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(bitmap.width * ratio));
      canvas.height = Math.max(1, Math.round(bitmap.height * ratio));
      const context = canvas.getContext("2d");
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      pixels = context.getImageData(0, 0, canvas.width, canvas.height);
      decodeMs = performance.now() - start;
    } finally {
      bitmap.close();
    }
    draw();
  } catch (error) {
    if (current === request) status.textContent = error.message;
  }
}

document.addEventListener("dragover", (event) => event.preventDefault());
document.addEventListener("drop", (event) => {
  event.preventDefault();
  if (!controls.disabled) decode(event.dataTransfer.files[0]);
});
controls.addEventListener("input", ({ target }) => {
  if (target.id === "file") decode(target.files[0]);
  else if (target.id === "limit") decode(file);
  else draw();
});

try {
  await init();
  controls.disabled = false;
  status.textContent = "Ready";
} catch (error) {
  status.textContent = error.message;
}
