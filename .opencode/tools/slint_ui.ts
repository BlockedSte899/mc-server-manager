import { tool } from "@opencode-ai/plugin"
import { pngFromMcp, saveScreenshot, screenshotMessage, screenshotName } from "../lib/screenshots"

// Клиент встроенного MCP-сервера Slint (testing backend, streamable HTTP, endpoint /mcp).
// Приложение запускается так:
//   SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=9223 cargo run -p <pkg> --features slint/mcp
// (--features slint/mcp — только в командной строке, НЕ в [features] Cargo.toml).
// Имя файла = имя тула: slint_ui
// Документация тулов сервера: действие list_tools. Скриншот: действие screenshot.

type JsonRpc = { jsonrpc: "2.0"; id?: number; method: string; params?: unknown }

let nextId = 1
// id mcp-сессии по порту — переживает между вызовами тула в рамках сессии opencode
const sessions = new Map<string, string | undefined>()

function safeParse(s?: string): Record<string, unknown> {
  if (!s) return {}
  const v = JSON.parse(s)
  if (typeof v !== "object" || v === null || Array.isArray(v))
    throw new Error("args должен быть JSON-объектом")
  return v as Record<string, unknown>
}

async function post(port: string, body: JsonRpc, sessionId?: string) {
  const headers: Record<string, string> = {
    "content-type": "application/json",
    accept: "application/json, text/event-stream",
  }
  if (sessionId) headers["mcp-session-id"] = sessionId
  const res = await fetch(`http://127.0.0.1:${port}/mcp`, {
    method: "POST",
    headers,
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(30_000),
  })
  return {
    status: res.status,
    sessionId: res.headers.get("mcp-session-id") ?? undefined,
    text: await res.text(),
  }
}

async function initialize(port: string) {
  const init = await post(port, {
    jsonrpc: "2.0",
    id: nextId++,
    method: "initialize",
    params: {
      protocolVersion: "2024-11-05",
      capabilities: {},
      clientInfo: { name: "opencode-slint-ui", version: "1.0" },
    },
  })
  if (init.status !== 200)
    throw new Error(`initialize HTTP ${init.status}: ${init.text.slice(0, 500)}`)
  const response = JSON.parse(init.text)
  if (response?.error || !response?.result || typeof response.result !== "object")
    throw new Error("initialize: нет успешного JSON-RPC result")
  const ready = await post(port, {
    jsonrpc: "2.0",
    method: "notifications/initialized",
  }, init.sessionId)
  if (ready.status !== 200 && ready.status !== 202 && ready.status !== 204)
    throw new Error(`initialized HTTP ${ready.status}`)
  sessions.set(port, init.sessionId)
}

async function callTool(port: string, name: string, args: Record<string, unknown>) {
  if (!sessions.has(port)) await initialize(port)
  const body: JsonRpc = {
    jsonrpc: "2.0",
    id: nextId++,
    method: "tools/call",
    params: { name, arguments: args },
  }
  let res = await post(port, body, sessions.get(port))
  // Только явная потеря сессии (MCP HTTP 404), не произвольная ошибка/слово session.
  // Не повторяем изменяющие состояние действия после неясной сетевой ошибки.
  if (res.status === 404 && sessions.get(port)) {
    sessions.delete(port)
    await initialize(port)
    res = await post(port, body, sessions.get(port))
  }
  if (res.status !== 200)
    throw new Error(`tools/call HTTP ${res.status}: ${res.text.slice(0, 500)}`)
  return res.text
}

export default tool({
  description:
    "Взаимодействовать со Slint-приложением через его встроенный MCP-сервер (testing backend): " +
    "структура UI, клики/ввод по элементам (без координат!), чтение @testable-свойств, скриншот. " +
    "Приложение должно быть запущено с SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=<порт> и фичей slint/mcp. " +
    "Сначала вызови action=list_tools, чтобы увидеть доступные тулы сервера.",
  args: {
    action: tool.schema.enum(["list_tools", "windows", "call", "screenshot"]),
    tool: tool.schema.string().optional().describe("Имя MCP-тула для action=call (из list_tools)"),
    args: tool.schema
      .string()
      .optional()
      .describe("JSON-объект аргументов для action=call/screenshot, например '{\"windowHandle\":{\"index\":\"1\",\"generation\":\"1\"}}'"),
    port: tool.schema.string().optional().describe("Порт MCP (по умолчанию 9223 = SLINT_MCP_PORT)"),
    out: tool.schema.string().optional().describe("Имя PNG внутри .opencode/tmp для action=screenshot"),
  },
  async execute(args, context) {
    const port = args.port ?? "9223"
    try {
      if (!/^\d{1,5}$/.test(port) || Number(port) < 1 || Number(port) > 65535)
        throw new Error("Порт должен быть числом от 1 до 65535")
      switch (args.action) {
        case "list_tools": {
          if (!sessions.has(port)) await initialize(port)
          const body: JsonRpc = { jsonrpc: "2.0", id: nextId++, method: "tools/list" }
          let res = await post(port, body, sessions.get(port))
          if (res.status === 404 && sessions.get(port)) {
            sessions.delete(port)
            await initialize(port)
            res = await post(port, body, sessions.get(port))
          }
          if (res.status !== 200)
            throw new Error(`tools/list HTTP ${res.status}: ${res.text.slice(0, 500)}`)
          // Не обрезать JSON посреди schema: иначе точные аргументы неизвестны.
          return res.text
        }
        case "windows":
          return (await callTool(port, "list_windows", {})).slice(0, 4000)
        case "call": {
          if (!args.tool)
            return "Ошибка: для action=call нужен аргумент tool (точные имена — action=list_tools)"
          if (args.tool === "take_screenshot")
            return "Используй action=screenshot: PNG сохраняется в файл без вывода base64 в контекст."
          return (await callTool(port, args.tool, safeParse(args.args))).slice(0, 6000)
        }
        case "screenshot": {
          const name = screenshotName(args.out, "slint-shot")
          const raw = await callTool(port, "take_screenshot", safeParse(args.args))
          const png = pngFromMcp(raw)
          return screenshotMessage(await saveScreenshot(context.directory, png, name))
        }
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      if (/fetch failed|ECONNREFUSED|Connect|refused/i.test(msg))
        return (
          `MCP-сервер недоступен на 127.0.0.1:${port}. Запусти приложение:\n` +
          `SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=${port} cargo run -p <pkg> --features slint/mcp\n` +
          `и повтори вызов.`
        )
      return `Ошибка slint_ui: ${msg}`
    }
  },
})
