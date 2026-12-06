import { tool } from "@opencode-ai/plugin"

// Условный ввод в Wayland: wtype требует разрешённый протокол virtual-keyboard,
// ydotool — работающий демон и доступ к устройствам. Фокусировка выполняется отдельно.
// Имя файла = имя тула: wayland_input
export default tool({
  description:
    "Симулировать ввод в Wayland через wtype/ydotool, если они доступны и разрешены. " +
    "Инструмент не фокусирует окно: перед вводом установи и проверь фокус своего окна. " +
    "Абсолютные координаты зависят от композитора, мониторов и масштаба.",
  args: {
    action: tool.schema.enum(["type", "key", "click", "move"]),
    text: tool.schema.string().optional().describe("Текст для action=type"),
    key: tool.schema
      .string()
      .optional()
      .describe("Имя клавиши (xkb keysym) для action=key: Return, Tab, Escape, space, Up…"),
    button: tool.schema
      .enum(["left", "right", "middle"])
      .optional()
      .describe("Кнопка мыши для action=click (по умолчанию left)"),
    x: tool.schema.number().optional().describe("Абсолютный X для action=move"),
    y: tool.schema.number().optional().describe("Абсолютный Y для action=move"),
  },
  async execute(args) {
    try {
      switch (args.action) {
        case "type": {
          if (!args.text) return "Ошибка: для action=type нужен аргумент text"
          await Bun.$`wtype -s 20 ${args.text}`
          return "Текст напечатан в сфокусированное окно"
        }
        case "key": {
          if (!args.key) return "Ошибка: для action=key нужен аргумент key"
          await Bun.$`wtype -k ${args.key}`
          return `Клавиша ${args.key} нажата`
        }
        case "click": {
          const code = args.button === "right" ? "0xC1" : args.button === "middle" ? "0xC2" : "0xC0"
          await Bun.$`ydotool click ${code}`
          return `Клик (${args.button ?? "left"}) выполнен`
        }
        case "move": {
          if (args.x === undefined || args.y === undefined)
            return "Ошибка: для action=move нужны x и y"
          await Bun.$`ydotool mousemove --absolute -x ${String(args.x)} -y ${String(args.y)}`
          return `Мышь перемещена в (${args.x}, ${args.y})`
        }
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      const hint = /ydotool/.test(msg)
        ? "Проверь доступность ydotool, демона ydotoold и разрешения текущей сессии"
        : /wtype/.test(msg)
          ? "wtype требует доступный и разрешённый протокол virtual-keyboard; проверь фокус своего окна"
          : ""
      return `Ошибка ввода: ${msg}${hint ? `\nПодсказка: ${hint}` : ""}`
    }
  },
})
