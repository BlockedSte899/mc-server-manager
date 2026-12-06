import { constants } from "node:fs"
import { mkdir, open, realpath, unlink } from "node:fs/promises"
import { join } from "node:path"
import { randomUUID } from "node:crypto"

// Общий код вне tools/: OpenCode не должен регистрировать helper как отдельный тул.
const MAX_PNG_BYTES = 32 * 1024 * 1024
const SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff
  for (const byte of bytes) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit++)
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0)
  }
  return (crc ^ 0xffffffff) >>> 0
}

// Проверка контейнера, CRC и размеров; не полноценное декодирование пикселей.
export function validatePng(bytes: Uint8Array): { width: number; height: number } {
  const png = Buffer.from(bytes)
  if (png.length > MAX_PNG_BYTES || !png.subarray(0, 8).equals(SIGNATURE))
    throw new Error("Ожидался PNG размером не более 32 MiB")
  let offset = 8
  let width = 0
  let height = 0
  let imageData = false
  while (offset + 12 <= png.length) {
    const length = png.readUInt32BE(offset)
    const end = offset + 12 + length
    if (end > png.length) throw new Error("Обрезанный PNG chunk")
    const type = png.toString("ascii", offset + 4, offset + 8)
    if (crc32(png.subarray(offset + 4, end - 4)) !== png.readUInt32BE(end - 4))
      throw new Error("Неверная CRC PNG")
    if (offset === 8) {
      if (type !== "IHDR" || length !== 13) throw new Error("Нет PNG IHDR")
      width = png.readUInt32BE(offset + 8)
      height = png.readUInt32BE(offset + 12)
      if (!width || !height || width > 32768 || height > 32768 || width * height > 100_000_000)
        throw new Error("Недопустимые размеры PNG")
    } else if (type === "IHDR") {
      throw new Error("Повторный PNG IHDR")
    }
    if (type === "IDAT" && length > 0) imageData = true
    if (type === "IEND") {
      if (length !== 0 || end !== png.length || !imageData) throw new Error("Некорректный конец PNG")
      return { width, height }
    }
    offset = end
  }
  throw new Error("Нет полного PNG IEND")
}

export function pngFromMcp(raw: string): Buffer {
  let response: unknown
  try {
    response = JSON.parse(raw)
  } catch {
    throw new Error("MCP screenshot: ожидался JSON; SSE этим клиентом не поддерживается")
  }
  if (!object(response)) throw new Error("Некорректный JSON-RPC ответ screenshot")
  if (response.error) throw new Error("JSON-RPC error при screenshot")
  const result = response.result
  if (!object(result) || result.isError === true) throw new Error("MCP screenshot завершился ошибкой")
  if (!Array.isArray(result.content)) throw new Error("Нет MCP content для screenshot")
  const images = result.content.filter(item => object(item) && item.type === "image")
  if (images.length !== 1) throw new Error("Ожидался ровно один MCP image-content")
  const image = images[0] as Record<string, unknown>
  if (image.mimeType !== "image/png" || typeof image.data !== "string")
    throw new Error("Ожидался MCP image/png с base64 data")
  const encoded = image.data
  if (!encoded || encoded.length > Math.ceil(MAX_PNG_BYTES / 3) * 4 ||
      encoded.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(encoded))
    throw new Error("Некорректный base64 PNG")
  const png = Buffer.from(encoded, "base64")
  if (png.toString("base64") !== encoded) throw new Error("Неканонический base64 PNG")
  validatePng(png)
  return png
}

export function screenshotName(name: string | undefined, prefix: string): string {
  const value = name ?? `${prefix}-${Date.now()}-${randomUUID()}.png`
  if (!/^[A-Za-z0-9][A-Za-z0-9_-]{0,119}\.png$/.test(value))
    throw new Error("Имя PNG: только латинские буквы, цифры, _ и -, без путей; расширение .png")
  return value
}

export async function saveScreenshot(directory: string, bytes: Uint8Array, name?: string, prefix = "shot") {
  const dimensions = validatePng(bytes)
  const filename = screenshotName(name, prefix)
  const root = await realpath(directory)
  const config = join(root, ".opencode")
  await mkdir(config, { recursive: true })
  if (await realpath(config) !== config) throw new Error(".opencode не должен быть внешней символьной ссылкой")
  const tmp = join(config, "tmp")
  await mkdir(tmp, { recursive: true })
  if (await realpath(tmp) !== tmp) throw new Error("tmp не должен быть символьной ссылкой")
  const path = join(tmp, filename)
  // O_EXCL запрещает перезапись существующего файла, включая symlink.
  const file = await open(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL, 0o600)
  try {
    await file.writeFile(bytes)
  } catch (error) {
    await file.close()
    await unlink(path)
    throw error
  }
  await file.close()
  return { path, ...dimensions }
}

export function screenshotMessage(shot: { path: string; width: number; height: number }): string {
  return `Скриншот сохранён: ${shot.path}\n` +
    `PNG: ${shot.width}×${shot.height} физических пикселей. Изображение НЕ просмотрено. ` +
    "Открой PNG штатным image-capable read-инструментом; без фактического просмотра visual = NOT VERIFIED."
}
