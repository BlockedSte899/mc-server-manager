import { tool } from "@opencode-ai/plugin"

// Скриншот через grim (работает на niri и любом Wayland-композиторе с
// поддержкой протоколов скриншота). Имя файла = имя тула: wayland_shot
export default tool({
  description:
    "Сделать скриншот Wayland-сессии (niri) через grim и вернуть путь к PNG. " +
    "Без region — весь экран; с region — область.",
  args: {
    region: tool.schema
      .string()
      .optional()
      .describe("Область в формате 'X,Y ШxВ' (как выводит slurp), например '0,0 800x600'"),
    name: tool.schema
      .string()
      .optional()
      .describe("Имя файла внутри .opencode/tmp (по умолчанию shot-<timestamp>.png)"),
  },
  async execute(args, context) {
    const dir = `${context.directory}/.opencode/tmp`
    const file = args.name ? `${dir}/${args.name}` : `${dir}/shot-${Date.now()}.png`
    await Bun.$`mkdir -p ${dir}`.quiet()
    try {
      if (args.region) {
        await Bun.$`grim -g ${args.region} ${file}`
      } else {
        await Bun.$`grim ${file}`
      }
      return `Скриншот сохранён: ${file}`
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      return `Ошибка grim: ${msg}. Проверь, что grim установлен и сессия — Wayland.`
    }
  },
})
