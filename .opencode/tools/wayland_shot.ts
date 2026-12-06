import { tool } from "@opencode-ai/plugin"
import { saveScreenshot, screenshotMessage, screenshotName } from "../lib/screenshots"

// grim выводит PNG в stdout; запись в файл — только после проверки и без перезаписи.
export default tool({
  description:
    "Сделать скриншот Wayland-сессии через grim при поддержке захвата композитором и вернуть путь к PNG. " +
    "Без region — весь экран; с region — область. Путь не означает просмотр изображения моделью.",
  args: {
    region: tool.schema
      .string()
      .optional()
      .describe("Область в формате 'X,Y ШxВ' (как выводит slurp), например '0,0 800x600'"),
    name: tool.schema
      .string()
      .optional()
      .describe("Уникальное имя .png внутри .opencode/tmp: буквы, цифры, _ и -, без путей"),
  },
  async execute(args, context) {
    try {
      const name = screenshotName(args.name, "shot")
      const command = args.region
        ? Bun.$`grim -g ${args.region} -`
        : Bun.$`grim -`
      const result = await command.quiet()
      return screenshotMessage(await saveScreenshot(context.directory, result.stdout, name))
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e)
      return `Ошибка wayland_shot: ${msg}. Проверь grim, поддержку захвата композитором, разрешения и уникальное безопасное имя PNG.`
    }
  },
})
